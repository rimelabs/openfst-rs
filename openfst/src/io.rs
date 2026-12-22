//! Paths as the bridge takes them: bytes.

use std::path::Path;

use crate::error::{Error, Operation, Result};

/// The OS bytes of `path`. On Unix any path has them, so a name that is
/// not UTF-8 still names its file; elsewhere only a UTF-8 path can cross
/// the bridge, and `None` reports the rest.
// The `Option` is only ever `None` on non-Unix targets; on Unix clippy sees
// a wrapper that never fails.
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn path_bytes(path: &Path) -> Option<&[u8]> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        path.to_str().map(str::as_bytes)
    }
}

/// `path` as bytes for `operation`: an [`Error::Operation`] for an empty
/// path (which OpenFST would read as standard input or write as standard
/// output) or one that cannot cross the bridge.
pub(crate) fn path_for(path: &Path, operation: Operation) -> Result<&[u8]> {
    if path.as_os_str().is_empty() {
        return Err(Error::Operation {
            operation,
            message: "path must not be empty".to_owned(),
        });
    }
    path_bytes(path).ok_or_else(|| Error::Operation {
        operation,
        message: format!("path {} is not valid UTF-8", path.display()),
    })
}
