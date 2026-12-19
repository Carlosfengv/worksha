pub(super) fn search_path(binary: &std::path::Path) -> std::ffi::OsString {
    // npm launchers use /usr/bin/env node. Keep the selected Node toolchain
    // in this child only, without inheriting the user's shell environment.
    let base = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";
    let Some(bin) = binary
        .parent()
        .filter(|p| p.is_absolute() && p.join("node").is_file())
    else {
        return base.into();
    };
    std::env::join_paths(std::iter::once(bin.to_owned()).chain(std::env::split_paths(base)))
        .unwrap_or_else(|_| base.into())
}
