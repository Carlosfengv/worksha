//! Pinned multilingual E5 encoder. Only the model worker may initialize
//! Core ML or read weights. Query handling never downloads or compiles a model.

#[cfg(target_os = "macos")]
mod native {
    use super::super::models::Native;
    use tokenizers::Tokenizer;

    pub(in crate::task_memory) static MODEL: Native = Native::new(worksha_e5_close);

    unsafe extern "C" {
        fn worksha_e5_close();
        fn worksha_e5_open(path: *const std::ffi::c_char) -> bool;
        fn worksha_e5_encode(tokens: *const i32, mask: *const i32, out: *mut f32) -> bool;
    }

    pub(super) fn load(tokenizer: Tokenizer, path: std::ffi::CString) -> bool {
        MODEL.load(tokenizer, |t| {
            // SAFETY: the path is owned until open returns. The guard also
            // serializes warm-up with inference and release.
            unsafe { worksha_e5_open(path.as_ptr()) && predict(t, "example", true).is_some() }
        })
    }

    pub(super) fn embed(text: &str, query: bool) -> Option<Vec<f32>> {
        MODEL.predict(query, |tokenizer| predict(tokenizer, text, query))
    }

    fn predict(tokenizer: &Tokenizer, text: &str, query: bool) -> Option<Vec<f32>> {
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
        // SAFETY: the native bridge reads exactly 128 int32s from each input
        // and checks the output dimension before filling these 384 floats.
        if !unsafe { worksha_e5_encode(tokens.as_ptr(), mask.as_ptr(), vector.as_mut_ptr()) } {
            return None;
        }
        super::super::hybrid::normalize(vector)
    }
}

#[cfg(target_os = "macos")]
pub(super) use native::MODEL;

#[cfg(target_os = "macos")]
pub(super) fn load(tokenizer: tokenizers::Tokenizer, path: std::ffi::CString) -> bool {
    native::load(tokenizer, path)
}

pub(super) fn ready() -> bool {
    #[cfg(target_os = "macos")]
    {
        native::MODEL.ready()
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
