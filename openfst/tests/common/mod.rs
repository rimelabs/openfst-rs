//! Locates the checked-in test FARs next to the crate manifest.

use std::path::{Path, PathBuf};

/// `testdata/<name>` under the crate directory.
pub fn testdata(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(name)
}
