//! FST archives (FARs): the container grammars ship in. [`Far`] reads one,
//! [`FarWriter`] writes one.

use std::fmt;
use std::path::{Path, PathBuf};

use cxx::UniquePtr;

use crate::error::{Error, Operation, Result};
use crate::fst::{Fst, FstView, SortOrder, SortedFst};
use crate::io::{path_bytes, path_for};

/// The format of a FAR.
///
/// [`FarType::StTable`] and [`FarType::StList`] can be opened and written;
/// [`FarType::Fst`] exists so that a bare FST file handed to [`Far::open`]
/// is reported by name (read it with [`Fst::read_file`] instead).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FarType {
    /// `sttable`: a sorted table of keyed entries with an offset index
    /// (`farcreate` and `pynini.Far` default). Entries can be read by key
    /// or streamed in order.
    StTable,
    /// `stlist`: a plain list of keyed entries, in order, with no index.
    /// Entries can only be streamed in order with [`Far::iter`].
    StList,
    /// A bare FST file; not an archive.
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

/// An open `sttable` or `stlist` FAR. Entries are read out as owned
/// [`Fst`]s or [`SortedFst`]s, by name for an `sttable` ([`Far::get`],
/// [`Far::get_sorted`]) or in archive order for either format
/// ([`Far::iter`]).
///
/// Opened from a file with [`Far::open`] or from bytes already in memory
/// with [`Far::from_bytes`] (for archives that are decrypted in memory and
/// must never be written to disk). An `sttable`'s key index is parsed and
/// validated once on open; every entry read, of either format, is
/// bounds-checked against the archive before OpenFST deserializes it, and
/// the result is validated afterwards, so a corrupt archive is an
/// [`Error`] rather than an out-of-bounds read.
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
// mutex, and the holder is only reached through this struct (an iterator
// keeps its own cursor and reads through the same mutex).
unsafe impl Send for Far {}
unsafe impl Sync for Far {}

impl Far {
    /// Opens an `sttable` or `stlist` FAR file of `standard` arcs. On Unix
    /// the path crosses the bridge as its OS bytes, so a name that is not
    /// UTF-8 opens the file it names; elsewhere a path that is not UTF-8 is
    /// an [`Error::Open`].
    ///
    /// # Errors
    ///
    /// [`Error::Open`] for an empty path, a file that cannot be opened or
    /// is not seekable, a bare FST file (read those with
    /// [`Fst::read_file`]), anything else that is not a well-formed
    /// `sttable` or `stlist`, or arcs that are not `standard`.
    pub fn open(path: impl AsRef<Path>) -> Result<Far> {
        crate::initialize();
        let path = path.as_ref().to_path_buf();
        let bytes = path_bytes(&path).ok_or_else(|| Error::Open {
            path: Some(path.clone()),
            message: "path is not valid UTF-8".to_owned(),
        })?;
        let inner = openfst_sys::far_open(bytes).map_err(|exception| Error::Open {
            path: Some(path.clone()),
            message: exception.what().to_owned(),
        })?;
        Far::from_inner(inner, Some(path))
    }

    /// Opens an `sttable` or `stlist` FAR held in memory. The bytes are
    /// copied once into the archive and entries are read from that copy, so
    /// nothing touches the file system.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when the bytes are not a well-formed `sttable` or
    /// `stlist` of `standard` arcs (a bare FST included: use
    /// [`Fst::read_bytes`] for those).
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
        if format == FarType::Fst {
            // The bridge refuses a bare FST before this; kept so that the
            // type code can never slip through.
            return Err(open_error(
                "single-FST FAR archives cannot be opened as a FAR; use Fst::read_file or \
                 Fst::read_bytes instead"
                    .to_owned(),
            ));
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

    /// The archive format: [`FarType::StTable`] or [`FarType::StList`].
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

    /// `Ok` for an `sttable`; the error random access gets on an `stlist`.
    fn require_sttable(&self, operation: Operation) -> Result<()> {
        if self.format == FarType::StTable {
            return Ok(());
        }
        Err(Error::Operation {
            operation,
            message: "random access by key and index listing require an sttable FAR; this is \
                      an stlist, whose entries can only be streamed in order with Far::iter()"
                .to_owned(),
        })
    }

    /// Every entry name, in archive (key) order.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an `stlist`, which has no index (stream it
    /// with [`Far::iter`]), or when the archive cannot be listed; and
    /// [`Error::InvalidUtf8`] for a key that is not valid UTF-8.
    pub fn entry_names(&self) -> Result<Vec<String>> {
        self.require_sttable(Operation::FarList)?;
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
    /// [`Error::Operation`] for an `stlist`, which has no index (stream it
    /// with [`Far::iter`]), or when the bridge fails.
    pub fn contains(&self, key: &str) -> Result<bool> {
        self.require_sttable(Operation::FarContains)?;
        openfst_sys::far_contains(&self.inner, key)
            .map_err(|exception| Error::operation(Operation::FarContains, &exception))
    }

    /// Reads the entry named `key` out of the archive as an owned, mutable
    /// FST, whatever its stored type (`vector` or `const`).
    ///
    /// # Errors
    ///
    /// [`Error::EntryNotFound`] when there is no such entry, and
    /// [`Error::Operation`] for an `stlist`, which has no index (stream it
    /// with [`Far::iter`]), or when the entry is corrupt, truncated, of an
    /// unsupported type, or fails validation after reading.
    pub fn get(&self, key: &str) -> Result<Fst> {
        self.require_sttable(Operation::FarRead)?;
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
    /// [`Error::Operation`] for an `stlist` (stream it with [`Far::iter`])
    /// or when the entry cannot be read or converted.
    pub fn get_sorted(&self, key: &str, order: SortOrder) -> Result<SortedFst> {
        self.require_sttable(Operation::FarRead)?;
        let handle = openfst_sys::far_get_sorted(&self.inner, key, order == SortOrder::InputLabel)
            .map_err(|exception| Error::operation(Operation::FarRead, &exception))?;
        if handle.is_null() {
            return Err(Error::EntryNotFound {
                key: key.to_owned(),
            });
        }
        Ok(SortedFst::from_handle(handle, order))
    }

    /// Streams every entry in archive order as `(key, FST)` pairs, for
    /// either format. Each entry is read, bounds-checked and validated
    /// when the iterator reaches it; an `sttable` entry is read at its
    /// indexed offset, an `stlist` entry from wherever the previous one
    /// ended. The iterator keeps its own cursor, so any number of them can
    /// walk one archive at once, from any threads.
    ///
    /// A corrupt or truncated entry yields an [`Error::Operation`] and ends
    /// the iteration: nothing after it can be trusted.
    #[must_use]
    pub fn iter(&self) -> FarIter<'_> {
        FarIter {
            far: self,
            state: openfst_sys::far_iter_new(&self.inner)
                .map_err(|exception| Error::operation(Operation::FarIter, &exception)),
        }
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

impl<'a> IntoIterator for &'a Far {
    type Item = Result<(String, Fst)>;
    type IntoIter = FarIter<'a>;

    fn into_iter(self) -> FarIter<'a> {
        self.iter()
    }
}

/// Iterator over the entries of a [`Far`] in archive order, from
/// [`Far::iter`]: each item is the entry's key and its FST as an owned,
/// mutable [`Fst`], or the error that ended the iteration.
///
/// The cursor lives in the C++ holder; `Send` but not `Sync`, like the
/// [`Fst`]s it yields.
pub struct FarIter<'a> {
    far: &'a Far,
    /// The cursor, or the error creating it, reported by the first `next`.
    state: Result<UniquePtr<openfst_sys::FarIterState>>,
}

// SAFETY: the cursor only refers to the archive, which is `Sync`, and is
// only driven through `&mut self`.
unsafe impl Send for FarIter<'_> {}

impl FarIter<'_> {
    /// The archive being walked.
    #[must_use]
    pub fn far(&self) -> &Far {
        self.far
    }
}

impl Iterator for FarIter<'_> {
    type Item = Result<(String, Fst)>;

    fn next(&mut self) -> Option<Self::Item> {
        let state = match &mut self.state {
            Ok(state) => state,
            Err(error) => {
                let error = error.clone();
                // The creation error is reported once; the iterator is
                // fused afterwards.
                self.state = Ok(UniquePtr::null());
                return Some(Err(error));
            }
        };
        if state.is_null() {
            return None;
        }
        match openfst_sys::far_iter_next(state.pin_mut()) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(exception) => return Some(Err(Error::operation(Operation::FarIter, &exception))),
        }
        let key = match openfst_sys::far_iter_key(state) {
            Ok(key) => key,
            Err(exception) => return Some(Err(Error::operation(Operation::FarIter, &exception))),
        };
        let key = match String::from_utf8(key) {
            Ok(key) => key,
            Err(error) => {
                let source = error.utf8_error();
                return Some(Err(Error::utf8(
                    "FAR entry name",
                    error.into_bytes(),
                    source,
                )));
            }
        };
        match openfst_sys::far_iter_take_fst(state.pin_mut()) {
            Ok(handle) => Some(Ok((key, Fst::from_handle(handle)))),
            Err(exception) => Some(Err(Error::operation(Operation::FarIter, &exception))),
        }
    }
}

impl std::iter::FusedIterator for FarIter<'_> {}

impl fmt::Debug for FarIter<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FarIter")
            .field("far", self.far)
            .finish_non_exhaustive()
    }
}

/// Writes an `sttable` or `stlist` FAR, entry by entry, in the layout
/// OpenFST's `farcreate` produces: the archive opens with
/// [`FarWriter::create`], takes entries with [`FarWriter::add`] in key
/// order, and is completed by [`FarWriter::finish`] (or by being dropped).
/// Each entry is stored as its FST's type (`vector` for an [`Fst`], `const`
/// for a [`SortedFst`]) with its symbol tables, and reads back with [`Far`]
/// or OpenFST's own tools.
///
/// ```
/// use openfst::{Far, FarType, FarWriter, FstView, LinearFst};
///
/// let path = std::env::temp_dir().join(format!("openfst-doc-{}.far", std::process::id()));
/// let mut writer = FarWriter::create(&path, FarType::StTable)?;
/// writer.add("hello", &LinearFst::from_bytes(b"hello")?.to_fst()?)?;
/// writer.add("world", &LinearFst::from_bytes(b"world")?.to_fst()?)?;
/// assert_eq!(writer.len(), 2);
/// writer.finish()?;
///
/// let far = Far::open(&path)?;
/// assert_eq!(far.entry_names()?, ["hello", "world"]);
/// for entry in far.iter() {
///     let (key, fst) = entry?;
///     assert_eq!(fst.num_states(), key.len() + 1);
/// }
/// # std::fs::remove_file(&path).ok();
/// # Ok::<(), openfst::Error>(())
/// ```
///
/// `Send` but not `Sync`: one thread at a time writes.
///
/// ```compile_fail
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<openfst::FarWriter>();
/// ```
pub struct FarWriter {
    inner: UniquePtr<openfst_sys::FarWriter>,
    path: PathBuf,
    format: FarType,
    entries: usize,
    finished: bool,
}

// SAFETY: the writer owns its file stream and nothing else refers to it;
// moving it between threads is fine as long as one thread at a time uses
// it, which `!Sync` ensures.
unsafe impl Send for FarWriter {}

impl FarWriter {
    /// Creates (or truncates) the archive file and writes its header.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for [`FarType::Fst`] (not an archive), an empty
    /// path, or a file that cannot be created.
    pub fn create(path: impl AsRef<Path>, far_type: FarType) -> Result<FarWriter> {
        crate::initialize();
        let path = path.as_ref().to_path_buf();
        let stlist = match far_type {
            FarType::StTable => false,
            FarType::StList => true,
            FarType::Fst => {
                return Err(Error::Operation {
                    operation: Operation::FarWrite,
                    message: "a single FST is not an archive; write it with FstView::write_file"
                        .to_owned(),
                })
            }
        };
        let bytes = path_for(&path, Operation::FarWrite)?;
        let inner = openfst_sys::far_writer_create(bytes, stlist)
            .map_err(|exception| Error::operation(Operation::FarWrite, &exception))?;
        Ok(FarWriter {
            inner,
            path,
            format: far_type,
            entries: 0,
            finished: false,
        })
    }

    /// The path being written.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The archive format.
    #[must_use]
    pub const fn far_type(&self) -> FarType {
        self.format
    }

    /// Number of entries added so far.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries
    }

    /// True when no entry has been added yet.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries == 0
    }

    /// Appends `fst` under `key`. Keys must be non-empty and in byte
    /// order: strictly ascending for an `sttable` (its index is searched
    /// by key), non-decreasing for an `stlist`.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] for an empty or out-of-order key, an FST in
    /// the error state, a write failure, or an archive already finished.
    pub fn add(&mut self, key: &str, fst: &(impl FstView + ?Sized)) -> Result<()> {
        if self.finished {
            return Err(Error::Operation {
                operation: Operation::FarWrite,
                message: "the archive is already finished".to_owned(),
            });
        }
        if key.is_empty() {
            return Err(Error::Operation {
                operation: Operation::FarWrite,
                message: "key must not be empty".to_owned(),
            });
        }
        openfst_sys::far_writer_add(self.inner.pin_mut(), key, fst.handle())
            .map_err(|exception| Error::operation(Operation::FarWrite, &exception))?;
        self.entries += 1;
        Ok(())
    }

    /// Writes the archive trailer (an `sttable`'s offset index, an
    /// `stlist`'s end marker) and flushes the file. Dropping the writer
    /// does the same, but silently; call this to learn whether it worked.
    ///
    /// # Errors
    ///
    /// [`Error::Operation`] when the trailer cannot be written.
    pub fn finish(mut self) -> Result<()> {
        self.finished = true;
        openfst_sys::far_writer_finish(self.inner.pin_mut())
            .map_err(|exception| Error::operation(Operation::FarWrite, &exception))
    }
}

impl Drop for FarWriter {
    /// Finishes the archive if [`FarWriter::finish`] was not called; a
    /// failure to write the trailer is lost (and the C++ holder's own
    /// destructor would finish it anyway, equally silently).
    fn drop(&mut self) {
        if !self.finished {
            self.finished = true;
            let _ = openfst_sys::far_writer_finish(self.inner.pin_mut());
        }
    }
}

impl fmt::Debug for FarWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FarWriter")
            .field("path", &self.path)
            .field("far_type", &self.format)
            .field("entries", &self.entries)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}
