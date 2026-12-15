//! Speech backends. No dependency on the desktop host.
pub mod cloud;
pub mod opus;
pub mod prompt;
mod sense;
pub mod whisper;
pub mod worker;
use anyhow::{Context, Result, ensure};
use std::path::Path;

/// Never search the working directory or PATH for speech libraries.
/// The caller supplies a trusted, app-owned runtime directory.
pub(crate) fn load(path: &Path) -> Result<libloading::Library> {
    ensure!(path.is_absolute(), "Expected an absolute runtime path");
    #[cfg(windows)]
    unsafe {
        use libloading::os::windows::{
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
        };
        Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .map(Into::into)
        .with_context(|| format!("Cannot load {}", path.display()))
    }
    #[cfg(not(windows))]
    unsafe {
        libloading::Library::new(path).context("Cannot load speech runtime")
    }
}
