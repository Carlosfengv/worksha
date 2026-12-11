//! Native resources for the signed Grok Build history adapter.
pub(crate) mod history;
use crate::plugin_host::external::{Checked, Result, fail};
use std::path::{Path, PathBuf};

pub(crate) const PRODUCT: &str = "dev.grok-build.cli:cli";
pub(crate) fn supported(id: &str, digest: &str) -> bool {
    id == "dev.grok-build.cli"
        && digest == "53307b2d7172a2594f6f8556b160391f86f5eb7330cbb563e1d37ac22695bcb9"
}

pub(crate) fn root(home: &Path) -> Result<PathBuf> {
    let path = std::env::var_os("GROK_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".grok"));
    local_agent_core::providers::files::checked_path(&path).checked("permission_denied")?;
    if !path.is_dir() {
        return Err(fail("grok_not_found"));
    }
    path.canonicalize().checked("permission_denied")
}
