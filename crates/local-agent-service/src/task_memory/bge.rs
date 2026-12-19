//! Independent cross-encoder. Inputs are query / passage pairs, never E5
//! vectors. The model is optional and a busy ranker never queues a request.
pub(super) const BATCH: usize = 20;

#[cfg(target_os = "macos")]
mod native {
    use super::super::models::Native;
    use super::BATCH;
    use tokenizers::Tokenizer;

    pub(in crate::task_memory) static MODEL: Native = Native::new(worksha_bge_close);
    const WIDTH: usize = 128;

    unsafe extern "C" {
        fn worksha_bge_close();
        fn worksha_bge_open(path: *const std::ffi::c_char) -> bool;
        fn worksha_bge_rank(tokens: *const i32, mask: *const i32, out: *mut f32) -> bool;
    }

    pub(super) fn load(tokenizer: Tokenizer, path: std::ffi::CString) -> bool {
        MODEL.load(tokenizer, |t| {
            // SAFETY: the path is owned until open returns. The guard also
            // serializes warm-up with inference and release.
            unsafe {
                worksha_bge_open(path.as_ptr()) && predict(t, &[("example", "example")]).is_some()
            }
        })
    }

    fn predict(tokenizer: &Tokenizer, docs: &[(&str, &str)]) -> Option<Vec<f32>> {
        if docs.is_empty() || docs.len() > BATCH {
            return None;
        }
        let mut tokens = [1i32; BATCH * WIDTH];
        let mut mask = [0i32; BATCH * WIDTH];
        let mut logits = [0f32; BATCH];
        for (i, &pair) in docs.iter().enumerate() {
            let pair = tokenizer.encode(pair, true).ok()?;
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
        // exactly BATCH floats. The model guard is held throughout.
        if !unsafe { worksha_bge_rank(tokens.as_ptr(), mask.as_ptr(), logits.as_mut_ptr()) } {
            return None;
        }
        let scores = &logits[..docs.len()];
        scores
            .iter()
            .all(|x| x.is_finite())
            .then(|| scores.to_vec())
    }

    pub(super) fn pairs(docs: &[(&str, &str)]) -> Option<Vec<f32>> {
        MODEL.predict(true, |tokenizer| predict(tokenizer, docs))
    }
}

#[cfg(target_os = "macos")]
pub(super) use native::MODEL;

#[cfg(target_os = "macos")]
pub(super) fn load(tokenizer: tokenizers::Tokenizer, path: std::ffi::CString) -> bool {
    native::load(tokenizer, path)
}

pub(super) fn score(query: &str, docs: &[String]) -> Option<Vec<f32>> {
    pairs(&docs.iter().map(|s| (query, s.as_str())).collect::<Vec<_>>())
}

pub(super) fn pairs(docs: &[(&str, &str)]) -> Option<Vec<f32>> {
    #[cfg(target_os = "macos")]
    {
        native::pairs(docs)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = docs;
        None
    }
}
