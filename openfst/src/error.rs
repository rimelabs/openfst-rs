//! Error type. OpenFST reports failures by logging to stderr and setting the
//! `kError` property on the affected FST (and, by default, by calling
//! `exit(1)`); this crate clears that default at load time and turns every
//! such failure into an [`Error`].

use std::fmt;

use crate::{Label, StateId};

/// Every failure the crate reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// A FAR could not be opened (missing file, bad magic, truncated table).
    Open {
        /// The path that was opened.
        path: String,
        /// OpenFST's reason, as far as the bridge can tell; the detailed
        /// message went to stderr.
        message: String,
    },
    /// `Far::get` was asked for a key the archive does not contain.
    EntryNotFound {
        /// The requested key.
        key: String,
    },
    /// An OpenFST operation left its result in the error state, or the
    /// bridge rejected its arguments.
    Operation {
        /// The operation that failed (`"compose"`, `"shortest path"`, ...).
        operation: &'static str,
        /// What went wrong.
        message: String,
    },
    /// A label outside the range this crate accepts: `0` (epsilon) or a
    /// negative value in linear input, or a symbol-table key that does not
    /// fit in OpenFST's 32-bit arc label.
    InvalidLabel {
        /// The offending label.
        label: i64,
    },
    /// A symbol-table name or FAR key that is not valid UTF-8. OpenFST
    /// stores these as arbitrary bytes; a grammar that ships one is
    /// defective and the bytes are reported rather than rendered lossily.
    InvalidUtf8 {
        /// What was being read (`"symbol table name for label 97"`,
        /// `"FAR entry name"`).
        what: String,
        /// The offending bytes.
        bytes: Vec<u8>,
    },
    /// A state id that does not exist in the FST.
    InvalidState {
        /// The offending state.
        state: StateId,
    },
    /// The FST has no successful path (empty composition, empty shortest
    /// path).
    NoPath,
    /// Lazy determinization in `n_best` exceeded the configured state cap
    /// and the sentence was refused rather than pruned.
    StateCapExceeded {
        /// The configured cap.
        cap: usize,
        /// The number of determinized states when the cap was exceeded.
        reached: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Open { path, message } => {
                write!(formatter, "cannot open FAR {path}: {message}")
            }
            Error::EntryNotFound { key } => {
                write!(formatter, "FAR has no entry named {key:?}")
            }
            Error::Operation { operation, message } => {
                write!(formatter, "{operation} failed: {message}")
            }
            Error::InvalidLabel { label } => {
                write!(formatter, "invalid label {label}")
            }
            Error::InvalidUtf8 { what, bytes } => {
                write!(formatter, "{what} is not valid UTF-8: {bytes:02x?}")
            }
            Error::InvalidState { state } => {
                write!(formatter, "invalid state {state}")
            }
            Error::NoPath => write!(formatter, "no path"),
            Error::StateCapExceeded { cap, reached } => write!(
                formatter,
                "determinization exceeded the state cap of {cap} states (reached {reached})"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// `Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn operation(operation: &'static str, exception: cxx::Exception) -> Error {
        Error::Operation {
            operation,
            message: exception.what().to_owned(),
        }
    }

    pub(crate) fn utf8(what: impl Into<String>, bytes: Vec<u8>) -> Error {
        Error::InvalidUtf8 {
            what: what.into(),
            bytes,
        }
    }

    pub(crate) fn invalid_label(label: Label) -> Error {
        Error::InvalidLabel {
            label: i64::from(label),
        }
    }
}
