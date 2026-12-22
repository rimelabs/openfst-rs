//! Safe Rust bindings to [OpenFST](https://www.openfst.org) 1.8.4, the C++
//! weighted finite-state transducer library: reading FST archives (FARs),
//! symbol tables, linear acceptors, composition, shortest paths, and an
//! encoded n-best search with a determinization state cap.
//!
//! The C++ side lives in the `openfst-sys` crate, which compiles the
//! vendored OpenFST sources by default (feature `vendored`, on by default)
//! or links an installation found through `pkg-config` or `OPENFST_DIR`.
//! Only `fst::StdArc` (tropical weights) is instantiated.
//!
//! # Overview
//!
//! A grammar is built once, arc-sorted, and frozen into a [`SortedFst`];
//! input is a [`LinearFst`]; composition yields an owned [`Fst`] to search.
//!
//! ```
//! use openfst::{compose, shortest_path, Arc, Fst, FstView, LinearFst, SortOrder, Weight};
//!
//! // A transducer reading "ab" as "xz" (weight 1) or "yz" (weight 2).
//! let mut rule = Fst::new();
//! let start = rule.add_state();
//! let middle = rule.add_state();
//! let end = rule.add_state();
//! rule.set_start(start)?;
//! rule.set_final(end, Weight::ONE)?;
//! rule.add_arc(start, Arc::new(b'a'.into(), b'x'.into(), Weight::new(1.0), middle))?;
//! rule.add_arc(start, Arc::new(b'a'.into(), b'y'.into(), Weight::new(2.0), middle))?;
//! rule.add_arc(middle, Arc::new(b'b'.into(), b'z'.into(), Weight::ONE, end))?;
//! let grammar = rule.into_sorted(SortOrder::InputLabel)?;
//!
//! let input = LinearFst::from_bytes(b"ab")?.to_fst();
//! let mut lattice = compose(&input, &grammar)?;
//! lattice.rm_epsilon()?;
//! let best = shortest_path(&lattice)?;
//! let output: Vec<u8> = best.output_labels().map(|label| label as u8).collect();
//! assert_eq!(output, b"xz");
//! assert_eq!(best.weight(), Weight::new(1.0));
//! assert_eq!(lattice.num_states(), 3);
//! # Ok::<(), openfst::Error>(())
//! ```
//!
//! Grammars usually ship in a FAR, whose entries carry symbol tables naming
//! the labels above 255:
//!
//! ```no_run
//! use openfst::{compose, shortest_path, Far, FstView, LinearFst, SortOrder};
//!
//! let far = Far::open("tokenize_and_classify.far")?;
//! let grammar = far.get("TOKENIZE_AND_CLASSIFY")?.into_sorted(SortOrder::InputLabel)?;
//! let names = grammar.output_symbols()?;          // labels > 255 have names
//! let input = LinearFst::from_bytes(b"I have 42 apples")?.to_fst();
//! let mut lattice = compose(&input, &grammar)?;
//! lattice.rm_epsilon()?;
//! let best = shortest_path(&lattice)?;
//! for (ilabel, olabel, weight) in best.triples() {
//!     println!("{ilabel} {olabel} {weight}");
//! }
//! # Ok::<(), openfst::Error>(())
//! ```
//!
//! # Thread safety
//!
//! * [`SortedFst`] (an arc-sorted `ConstFst`) is `Send + Sync`: load a
//!   grammar once, wrap it in `std::sync::Arc`, and compose against it from
//!   any number of threads. The justification is on the type.
//! * [`Fst`] (a `VectorFst`) is `Send` but not `Sync`: one thread at a time.
//! * [`Far`] is `Send + Sync` (its reader is behind a mutex).
//! * Lazy OpenFST objects (`ComposeFst`, `DeterminizeFst`) and iterators
//!   never cross the bridge: every operation expands its result into an
//!   owned FST before returning.
//!
//! # Errors
//!
//! OpenFST does not throw; it logs to stderr, sets an error property on the
//! affected FST, and by default then calls `exit(1)`. This crate clears
//! that default, the process-global flag `FST_FLAGS_fst_error_fatal`, from
//! a static initializer in the bridge as soon as the crate is linked in,
//! and again in [`initialize`], which every constructor calls. Every
//! operation then checks the error property and turns a failure into an
//! [`Error`]; OpenFST's own message still goes to stderr. Any other user of
//! OpenFST in the same process sees the flag cleared too, and anything that
//! sets it back to `true` makes every OpenFST error fatal again.
//!
//! Two things stay outside this crate's control:
//!
//! * `CHECK` and `LOG(FATAL)` always exit. OpenFST's `CHECK` macros and
//!   `LOG(FATAL)` call `exit(1)` unconditionally, in release builds as well
//!   as debug builds; `NDEBUG` only disables `DCHECK` and `assert`. They
//!   guard internal invariants rather than input, and the bridge validates
//!   state ids, arc indices, and mutability before calling into OpenFST so
//!   that ordinary misuse is an [`Error`], not an exit.
//! * `FST_FLAGS_fst_read_mode` must stay at its default `"read"`.
//!   [`Far::from_bytes`] deserializes entries through a `std::istream` over
//!   an in-memory buffer; the `"map"` mode asks OpenFST to `mmap` the source
//!   and cannot work on a stream.
//!
//! # C++ interop
//!
//! [`FstView::as_raw_expanded_fst`], [`Fst::as_raw_vector_fst_mut`], and
//! [`Fst::from_raw_vector_fst`] expose the underlying OpenFST objects as raw
//! pointers for code that links the same OpenFST and needs operations this
//! crate does not bind.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

mod algorithms;
mod error;
mod far;
mod fst;
mod path;
mod symbol_table;
mod weight;

pub use algorithms::{
    compose, enumerate_paths, n_best, shortest_path, shortest_paths, NBestConfig, NBestSearch,
};
pub use error::{Error, Result};
pub use far::Far;
pub use fst::{
    Arcs, Fst, FstView, LinearFst, Piece, ProjectType, Properties, SortOrder, SortedFst,
};
pub use path::Path;
pub use symbol_table::SymbolTable;
pub use weight::Weight;

/// An arc label. OpenFST's `StdArc::Label` is a 32-bit integer; bytes are
/// `1..=255`, structural symbols are larger, `0` is epsilon.
pub type Label = i32;

/// A state id. OpenFST's `StdArc::StateId` is a 32-bit integer.
pub type StateId = i32;

/// The epsilon label.
pub const EPSILON: Label = 0;

/// OpenFST's `kNoStateId`: the start state of an empty FST.
pub const NO_STATE_ID: StateId = -1;

/// One transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    /// Input label.
    pub ilabel: Label,
    /// Output label.
    pub olabel: Label,
    /// Arc weight.
    pub weight: Weight,
    /// Destination state.
    pub nextstate: StateId,
}

/// Clears `FST_FLAGS_fst_error_fatal` so that OpenFST errors become
/// [`Error`]s instead of `exit(1)`. The bridge already clears the flag from a
/// static initializer when the crate is linked in; this repeats it in case
/// of static-initialization order surprises. Called by every constructor;
/// calling it again is harmless. The flag is process-global and also affects
/// any other user of OpenFST in the same process.
pub fn initialize() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(openfst_sys::initialize);
}
