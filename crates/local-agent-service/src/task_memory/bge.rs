//! Independent cross-encoder. Inputs are query / passage pairs, never E5
//! vectors. The model is optional and a busy ranker never queues a request.
pub(super) const BATCH: usize = 20;

#[cfg(target_os = "macos")]
mod native {
    use super::BATCH;
    use std::sync::{Mutex, OnceLock};
    use tokenizers::Tokenizer;

    static MODEL: OnceLock<Option<Tokenizer>> = OnceLock::new();
    static PREDICT: Mutex<()> = Mutex::new(());
    const WIDTH: usize = 128;

    unsafe extern "C" {
        fn worksha_bge_open(path: *const std::ffi::c_char) -> bool;
        fn worksha_bge_rank(tokens: *const i32, mask: *const i32, out: *mut f32) -> bool;
    }

    pub(super) fn load() {
        MODEL.get_or_init(|| {
            let (tokenizer, path) =
                super::super::assets::load("bge", include_str!("bge.json"), "model.mlpackage")?;
            // SAFETY: the CString is alive until this synchronous call returns.
            if !unsafe { worksha_bge_open(path.as_ptr()) } {
                return None;
            }
            predict(&tokenizer, "example", &["example".to_owned()])?;
            Some(tokenizer)
        });
    }

    fn predict(tokenizer: &Tokenizer, query: &str, docs: &[String]) -> Option<Vec<f32>> {
        if docs.is_empty() || docs.len() > BATCH {
            return None;
        }
        let mut tokens = [1i32; BATCH * WIDTH];
        let mut mask = [0i32; BATCH * WIDTH];
        let mut logits = [0f32; BATCH];
        for (i, passage) in docs.iter().enumerate() {
            let pair = tokenizer.encode((query, passage.as_str()), true).ok()?;
            let ids = pair.get_ids();
            // The XLM-R tokenizer inserts <s> q </s></s> d </s>. Require
            // document tokens even when the query almost fills the row.
            let len = WIDTH.min(ids.len());
            if len < 6 || !pair.get_sequence_ids()[..len - 1].contains(&Some(1)) {
                return None;
            }
            for (j, &id) in ids[..len].iter().enumerate() {
                tokens[i * WIDTH + j] = i32::try_from(id).ok()?;
                mask[i * WIDTH + j] = 1;
            }
            tokens[i * WIDTH + len - 1] = 2;
        }
        // SAFETY: the native bridge reads BATCH x WIDTH ints and writes
        // exactly BATCH floats. Calls after initialization hold PREDICT.
        if !unsafe { worksha_bge_rank(tokens.as_ptr(), mask.as_ptr(), logits.as_mut_ptr()) } {
            return None;
        }
        let scores = &logits[..docs.len()];
        scores
            .iter()
            .all(|x| x.is_finite())
            .then(|| scores.to_vec())
    }

    pub(super) fn score(query: &str, docs: &[String]) -> Option<Vec<f32>> {
        let tokenizer = MODEL.get()?.as_ref()?;
        let _lock = PREDICT.try_lock().ok()?;
        predict(tokenizer, query, docs)
    }
}

pub(super) fn warm() {
    #[cfg(target_os = "macos")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tokio::task::spawn_blocking(native::load);
        });
    }
}

pub(super) fn score(query: &str, docs: &[String]) -> Option<Vec<f32>> {
    #[cfg(target_os = "macos")]
    {
        native::score(query, docs)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (query, docs);
        None
    }
}
