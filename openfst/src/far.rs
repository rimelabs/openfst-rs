//! FST archives (FARs): the container grammars ship in.

use std::fmt;
use std::path::{Path, PathBuf};

use cxx::UniquePtr;

use crate::error::{Error, Operation, Result};
use crate::fst::{Fst, SortOrder, SortedFst};

/// The format of a FAR.
///
/// Only [`FarType::StTable`] can be opened; the others exist so that a
/// file in one of them is reported by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FarType {
    /// `sttable`: a sorted table of keyed entries with an offset index
    /// (`farcompilestrings` and `pynini.Far` default).
    StTable,
    /// `stlist`: a plain list of keyed entries, not supported.
    StList,
    /// A bare FST file, not supported.
    Fst,
}

impl fmt::Display for FarType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            FarType::StTable => "sttable",
            FarType::StList => "stlist",
            FarType::Fst => "fst",
        })
    }
}

/// The arc type of the FSTs in a FAR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ArcType {
    /// `standard`: `fst::StdArc`, tropical weights; the only one this crate
    /// instantiates.
    Standard,
}

impl fmt::Display for ArcType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            ArcType::Standard => "standard",
        })
    }
}

/// An open `sttable` FAR. Entries are read out as owned [`Fst`]s or
/// [`SortedFst`]s by name.
///
/// Opened from a file with [`Far::open`] or from bytes already in memory
/// with [`Far::from_bytes`] (for archives that are decrypted in memory and
/// must never be written to disk). The key index is parsed and validated
/// once on open; every entry read is bounds-checked against the archive
/// before OpenFST deserializes it, and the result is validated afterwards,
/// so a corrupt archive is an [`Error`] rather than an out-of-bounds read.
///
/// A file-backed archive keeps its file open and reads entries under a
/// mutex inside the C++ holder; a bytes-backed one reads without locking.
/// Either way every method takes `&self` and the type is `Send + Sync`.
pub struct Far {
    inner: UniquePtr<openfst_sys::FarReader>,
    path: Option<PathBuf>,
    format: FarType,
    arc_type: ArcType,
}

// SAFETY: the holder's index and metadata are immutable after construction;
// the one mutable part, the file stream, is only touched under the holder's
// mutex, and the holder is only reached through this struct.
unsafe impl Send for Far {}
unsafe impl Sync for Far {}

impl Far {
    /// Opens an `sttable` FAR file of `standard` arcs. On Unix the path
    /// crosses the bridge as its OS bytes, so a name that is not UTF-8
    /// opens the file it names; elsewhere a path that is not UTF-8 is an
    /// [`Error::Open`].
    ///
    /// # Errors
    ///
    /// [`Error::Open`] for an empty path, a file that cannot be opened or
    /// is not seekable, an `stlist` or single-FST archive, anything else
    /// that is not a well-formed `sttable`, or arcs that are not
    /// `standard`.
    pub fn open(path: impl AsRef<Path>) -> Result<Far> {
        crate::initialize();
        let path = path.as_ref().to_path_buf();
        let os_path = path.as_os_str();
        #[cfg(unix)]
        let bytes = {
            use std::os::unix::ffi::OsStrExt;
            os_path.as_bytes()
        };
        #[cfg(not(unix))]
        let bytes = os_path
            .to_str()
            .ok_or_else(|| Error::Open {
                path: Some(path.clone()),
                message: "path is not valid UTF-8".to_owned(),
            })?
            .as_bytes();
        let inner = openfst_sys::far_open(bytes).map_err(|exception| Error::Open {
            path: Some(path.clone()),
            message: exception.what().to_owned(),
        })?;
        Far::from_inner(inner, Some(path))
    }

    /// Opens an `sttable` FAR held in memory. The bytes are copied once into
    /// the archive and entries are read from that copy, so nothing touches
    /// the file system.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when the bytes are not a well-formed `sttable` of
    /// `standard` arcs.
    pub fn from_bytes(bytes: &[u8]) -> Result<Far> {
        crate::initialize();
        let inner = openfst_sys::far_open_bytes(bytes).map_err(|exception| Error::Open {
            path: None,
            message: exception.what().to_owned(),
        })?;
        Far::from_inner(inner, None)
    }

    /// The archive once its format and arc type are confirmed.
    fn from_inner(inner: UniquePtr<openfst_sys::FarReader>, path: Option<PathBuf>) -> Result<Far> {
        let open_error = |message: String| Error::Open {
            path: path.clone(),
            message,
        };
        let format = match openfst_sys::far_type(&inner) {
            0 => FarType::StTable,
            1 => FarType::StList,
            2 => FarType::Fst,
            other => return Err(open_error(format!("unknown FAR type code {other}"))),
        };
        if format != FarType::StTable {
            return Err(open_error(format!(
                "{format} FAR archives are not supported; only sttable archives are supported"
            )));
        }
        let arc_type = openfst_sys::far_arc_type(&inner)
            .map_err(|exception| open_error(exception.what().to_owned()))?;
        let arc_type = match arc_type.as_str() {
            "standard" => ArcType::Standard,
            other => {
                return Err(open_error(format!(
                    "arc type {other:?} is not supported (only standard)"
                )))
            }
        };
        Ok(Far {
            inner,
            path,
            format,
            arc_type,
        })
    }

    /// The path this archive was opened from; `None` for
    /// [`Far::from_bytes`].
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The archive format (always [`FarType::StTable`] once opened).
    #[must_use]
    pub const fn far_type(&self) -> FarType {
        self.format
    }

    /// The arc type of the stored FSTs (always [`ArcType::Standard`] once
    /// opened).
    #[must_use]
    pub const fn arc_type(&self) -> ArcType {
        self.arc_type
    }

    /// Every entry name, in archive (key) order.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidUtf8`] for a key that is not valid UTF-8, and
    /// [`Error::Operation`] when the archive cannot be listed.
    pub fn entry_names(&self) -> Result<Vec<String>> {
        let keys = openfst_sys::far_entry_names(&self.inner)
            .map_err(|exception| Error::operation(Operation::FarList, &exception))?;
        keys.into_iter()
            .map(|key| {
                String::from_utf8(key.data).map_err(|error| {
                    let source = error.utf8_error();
                    Error::utf8("FAR entry name", error.into_bytes(), source)
                })
            })
            .collect()
    }

    /// True when the archive has an entry named `key`.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the bridge fails.
    pub fn contains(&self, key: &str) -> Result<bool> {
        openfst_sys::far_contains(&self.inner, key)
            .map_err(|exception| Error::operation(Operation::FarContains, &exception))
    }

    /// Reads the entry named `key` out of the archive as an owned, mutable
    /// FST, whatever its stored type (`vector` or `const`).
    ///
    /// # Errors
    ///
    /// [`Error::EntryNotFound`] when there is no such entry, and
    /// [`Error::Operation`] when the entry is corrupt, truncated, of an
    /// unsupported type, or fails validation after reading.
    pub fn get(&self, key: &str) -> Result<Fst> {
        let handle = openfst_sys::far_get(&self.inner, key)
            .map_err(|exception| Error::operation(Operation::FarRead, &exception))?;
        if handle.is_null() {
            return Err(Error::EntryNotFound {
                key: key.to_owned(),
            });
        }
        Ok(Fst::from_handle(handle))
    }

    /// Reads the entry named `key` as an immutable [`SortedFst`] arc-sorted
    /// by `order`. An entry stored as a `const` FST already sorted that way
    /// is used as read, without a copy or a sort; anything else is sorted
    /// (if needed) and frozen once.
    ///
    /// # Errors
    ///
    /// [`Error::EntryNotFound`] when there is no such entry, and
    /// [`Error::Operation`] when the entry cannot be read or converted.
    pub fn get_sorted(&self, key: &str, order: SortOrder) -> Result<SortedFst> {
        let handle = openfst_sys::far_get_sorted(&self.inner, key, order == SortOrder::InputLabel)
            .map_err(|exception| Error::operation(Operation::FarRead, &exception))?;
        if handle.is_null() {
            return Err(Error::EntryNotFound {
                key: key.to_owned(),
            });
        }
        Ok(SortedFst::from_handle(handle, order))
    }
}

impl fmt::Debug for Far {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Far")
            .field("path", &self.path)
            .field("far_type", &self.format)
            .field("arc_type", &self.arc_type)
            .finish_non_exhaustive()
    }
}
