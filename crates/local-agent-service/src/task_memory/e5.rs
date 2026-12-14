//! Pinned multilingual E5 encoder. Only the background indexer may initialize
//! Core ML or read weights. Query handling never downloads or compiles a model.

#[cfg(target_os = "macos")]
mod native {
    use std::sync::{Mutex, OnceLock};
    use tokenizers::Tokenizer;

    static MODEL: OnceLock<Option<Tokenizer>> = OnceLock::new();
    static INFERENCE: Mutex<()> = Mutex::new(());

    unsafe extern "C" {
        fn worksha_e5_open(path: *const std::ffi::c_char) -> bool;
        fn worksha_e5_encode(tokens: *const i32, mask: *const i32, out: *mut f32) -> bool;
    }

    fn load() -> Option<Tokenizer> {
        let (tokenizer, path) =
            super::super::assets::load("e5", include_str!("e5.json"), "e5-small.mlpackage")?;
        // SAFETY: an owned NUL-terminated path lives through the synchronous
        // call. OnceLock publishes the initialized immutable model exactly once.
        if !unsafe { worksha_e5_open(path.as_ptr()) } {
            return None;
        }
        Some(tokenizer)
    }

    pub(super) fn start() -> bool {
        MODEL.get_or_init(load).is_some()
    }

    pub(super) fn embed(text: &str, query: bool) -> Option<Vec<f32>> {
        let tokenizer = MODEL.get()?.as_ref()?;
        let prefix = if query { "query: " } else { "passage: " };
        let encoding = tokenizer.encode(format!("{prefix}{text}"), true).ok()?;
        let ids = encoding.get_ids();
        let mut tokens = [1_i32; 128];
        let mut mask = [0_i32; 128];
        let n = tokens.len().min(ids.len());
        if n < 2 {
            return None;
        }
        for (i, &id) in ids[..n].iter().enumerate() {
            tokens[i] = i32::try_from(id).ok()?;
            mask[i] = 1;
        }
        // Retain the tokenizer's closing special token after truncation.
        tokens[n - 1] = *ids.last()? as i32;
        let mut vector = vec![0.0; 384];
        let _guard = if query {
            INFERENCE.try_lock().ok()?
        } else {
            INFERENCE.lock().ok()?
        };
        // SAFETY: the native bridge reads exactly 128 int32s from each input
        // and checks the output dimension before filling these 384 floats.
        if !unsafe { worksha_e5_encode(tokens.as_ptr(), mask.as_ptr(), vector.as_mut_ptr()) } {
            return None;
        }
        super::super::hybrid::normalize(vector)
    }
}

pub(super) fn start() -> bool {
    #[cfg(target_os = "macos")]
    {
        native::start()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub(super) fn embed(text: &str, query: bool) -> Option<Vec<f32>> {
    #[cfg(target_os = "macos")]
    {
        native::embed(text, query)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (text, query);
        None
    }
}
