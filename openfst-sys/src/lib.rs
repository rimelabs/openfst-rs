//! Low-level cxx bindings to OpenFST 1.8.5, instantiated for `fst::StdArc`.
//!
//! The bridge module is re-exported at the crate root: opaque C++ types
//! ([`FarReader`], [`FarIterState`], [`FarWriter`], [`FstHandle`],
//! [`NBestSearch`], [`EncodeTable`], [`StdExpandedFst`], [`StdVectorFst`]),
//! shared structs ([`Arc`], [`Symbol`], [`SymbolTableData`], [`Bytes`],
//! [`PathSet`], [`NBestOutcome`], [`LabelPair`]), and the bridge
//! functions. The `openfst` crate is the
//! intended entry point; nothing here validates the invariants it
//! maintains.
//!
//! Every fallible function returns `Result`: the bridge throws
//! `std::runtime_error` and never lets an exception reach a `noexcept`
//! boundary. OpenFST's own diagnostics (written to `std::cerr`) are
//! captured per thread around each call and included in the error message.
//!
//! The build script compiles the trimmed OpenFST 1.8.5 sources vendored at
//! `vendor/openfst` by default, or links an installed OpenFST 1.8.5 named
//! by `OPENFST_DIR` or found through `pkg-config`; see the crate's README.

#![deny(unsafe_op_in_unsafe_fn)]

mod ffi;

pub use ffi::bridge::*;
