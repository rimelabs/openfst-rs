//! FST archives (FARs): the container grammars ship in.

use std::path::Path;

use cxx::UniquePtr;

use crate::error::{Error, Result};
use crate::fst::Fst;

/// An open FAR. Entries are copied out as owned [`Fst`]s by name.
///
/// Opened from a file with [`Far::open`] or from bytes already in memory
/// with [`Far::from_bytes`] (for archives that are decrypted in memory and
/// must never be written to disk). The underlying OpenFST reader keeps a
/// cursor, so all access is serialized by a mutex inside the C++ holder;
/// that is what makes `&self` methods and the `Send + Sync` declaration
/// below sound.
pub struct Far {
    inner: UniquePtr<openfst_sys::FarReader>,
    path: String,
}

// SAFETY: every bridge function on `FarReader` takes the holder's mutex
// before touching the OpenFST reader, and the holder is only reached through
// this struct.
unsafe impl Send for Far {}
unsafe impl Sync for Far {}

impl Far {
    /// Opens a FAR file (`sttable` or `stlist` format, `standard` arcs). On
    /// Unix the path crosses the bridge as its OS bytes, so a name that is
    /// not UTF-8 opens the file it names and is rendered lossily only in
    /// error messages; elsewhere a path that is not UTF-8 is an
    /// [`Error::Open`].
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when the file cannot be read as a FAR or its arcs are
    /// not `standard`.
    pub fn open(path: impl AsRef<Path>) -> Result<Far> {
        crate::initialize();
        let os_path = path.as_ref().as_os_str();
        let path = os_path.to_string_lossy().into_owned();
        #[cfg(unix)]
        let bytes = {
            use std::os::unix::ffi::OsStrExt;
            os_path.as_bytes()
        };
        #[cfg(not(unix))]
        let bytes = os_path
            .to_str()
            .ok_or_else(|| Error::Open {
                path: path.clone(),
                message: "path is not valid UTF-8".to_owned(),
            })?
            .as_bytes();
        let inner = openfst_sys::far_open(bytes).map_err(|exception| Error::Open {
            path: path.clone(),
            message: exception.what().to_owned(),
        })?;
        Far { inner, path }.checked()
    }

    /// Opens an `sttable` FAR held in memory. The bytes are copied once into
    /// the archive; entries are read from that copy on [`Far::get`] through
    /// OpenFST's stream reader, so nothing touches the file system.
    /// OpenFST's own archive reader opens files only, which is why this
    /// exists. `stlist` archives (written with `--far_type=stlist`) are not
    /// supported in memory and are reported as an [`Error::Open`].
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when the bytes are not an `sttable` of `standard`
    /// arcs.
    pub fn from_bytes(bytes: &[u8]) -> Result<Far> {
        crate::initialize();
        let path = "<bytes>".to_owned();
        let inner = openfst_sys::far_open_bytes(bytes).map_err(|exception| Error::Open {
            path: path.clone(),
            message: exception.what().to_owned(),
        })?;
        Far { inner, path }.checked()
    }

    /// The archive once its arc type is confirmed to be `standard`.
    fn checked(self) -> Result<Far> {
        let arc_type = self.arc_type()?;
        if arc_type != "standard" {
            return Err(Error::Open {
                path: self.path,
                message: format!("arc type {arc_type:?} is not supported (only standard)"),
            });
        }
        Ok(self)
    }

    /// The path this archive was opened from (`"<bytes>"` for
    /// [`Far::from_bytes`]).
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The archive format (`"sttable"`, `"stlist"`, or `"fst"`).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the reader cannot report its type.
    pub fn far_type(&self) -> Result<String> {
        openfst_sys::far_type_name(&self.inner)
            .map_err(|exception| Error::operation("FAR type", exception))
    }

    /// The arc type of the stored FSTs (always `"standard"` once opened).
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the reader cannot report its arc type.
    pub fn arc_type(&self) -> Result<String> {
        openfst_sys::far_arc_type(&self.inner)
            .map_err(|exception| Error::operation("FAR arc type", exception))
    }

    /// Every entry name, in archive order.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidUtf8`] for a key that is not valid UTF-8, and
    /// [`Error::Operation`] when the archive cannot be listed.
    pub fn entry_names(&self) -> Result<Vec<String>> {
        let keys = openfst_sys::far_entry_names(&self.inner)
            .map_err(|exception| Error::operation("FAR entry names", exception))?;
        keys.into_iter()
            .map(|key| {
                String::from_utf8(key.data)
                    .map_err(|error| Error::utf8("FAR entry name", error.into_bytes()))
            })
            .collect()
    }

    /// True when the archive has an entry named `key`.
    pub fn contains(&self, key: &str) -> bool {
        openfst_sys::far_contains(&self.inner, key)
    }

    /// Copies the entry named `key` out of the archive as an owned FST,
    /// whatever its on-disk type (`vector`, `const`, ...).
    ///
    /// # Errors
    ///
    /// [`Error::EntryNotFound`] when there is no such entry, and
    /// [`Error::Operation`] when the entry cannot be read.
    pub fn get(&self, key: &str) -> Result<Fst> {
        let handle = openfst_sys::far_get(&self.inner, key)
            .map_err(|exception| Error::operation("FAR read", exception))?;
        if handle.is_null() {
            return Err(Error::EntryNotFound {
                key: key.to_owned(),
            });
        }
        Ok(Fst::from_handle(handle))
    }
}

impl std::fmt::Debug for Far {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Far")
            .field("path", &self.path)
            .field("far_type", &self.far_type().ok())
            .finish()
    }
}
