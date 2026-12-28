//! Safe Rust bindings to [OpenFST](https://github.com/google-research/openfst) 1.8.5, the C++
//! weighted finite-state transducer library: reading and writing FST
//! archives (FARs) and `.fst` files, symbol tables, linear acceptors,
//! composition, shortest paths, an encoded n-best search with a
//! determinization state cap, and the Tier-1 algorithms (rational and set
//! operations, determinization, minimization, pushing, equivalence tests,
//! encoding, arc mapping, pruning, epsilon removal, shortest distances and
//! random path generation) with their option structs.
//!
//! The C++ side lives in the `openfst-sys` crate, which compiles the OpenFST
//! 1.8.5 sources vendored under its `vendor/openfst` directory by default
//! (feature `vendored`, on by default) or links an installed OpenFST 1.8.5
//! found through `pkg-config` or `OPENFST_DIR`.
//! Only `fst::StdArc` (tropical weights) is instantiated.
//!
//! # Overview
//!
//! A grammar is built once, arc-sorted, and frozen into a [`SortedFst`];
//! input is a [`LinearFst`]; composition yields an owned [`Fst`] to search.
//! Labels and states are the newtypes [`Label`] and [`StateId`], which
//! only hold values OpenFST accepts; a transition is a [`Tr`].
//!
//! ```
//! use openfst::{compose, shortest_path, Fst, FstView, Label, LinearFst, SortOrder, Tr, Weight};
//!
//! // A transducer reading "ab" as "xz" (weight 1) or "yz" (weight 2).
//! let mut rule = Fst::new();
//! let start = rule.add_state();
//! let middle = rule.add_state();
//! let end = rule.add_state();
//! rule.set_start(start)?;
//! rule.set_final(end, Weight::ONE)?;
//! rule.add_arc(start, Tr::new(b'a'.into(), b'x'.into(), Weight::new(1.0), middle))?;
//! rule.add_arc(start, Tr::new(b'a'.into(), b'y'.into(), Weight::new(2.0), middle))?;
//! rule.add_arc(middle, Tr::new(b'b'.into(), b'z'.into(), Weight::ONE, end))?;
//! let grammar = rule.into_sorted(SortOrder::InputLabel)?;
//!
//! let input = LinearFst::from_bytes(b"ab")?.to_fst()?;
//! let mut lattice = compose(&input, &grammar)?;
//! lattice.rm_epsilon()?;
//! let best = shortest_path(&lattice)?.expect("the lattice accepts \"ab\"");
//! let output: Vec<u8> = best.output_labels().filter_map(Label::as_byte).collect();
//! assert_eq!(output, b"xz");
//! assert_eq!(best.weight(), Weight::new(1.0));
//! assert!(!lattice.is_empty());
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
//! let grammar = far.get_sorted("TOKENIZE_AND_CLASSIFY", SortOrder::InputLabel)?;
//! let names = grammar.output_symbols()?;          // labels > 255 have names
//! let input = LinearFst::from_bytes(b"I have 42 apples")?.to_fst()?;
//! let mut lattice = compose(&input, &grammar)?;
//! lattice.rm_epsilon()?;
//! if let Some(best) = shortest_path(&lattice)? {
//!     for (ilabel, olabel, weight) in best.triples() {
//!         println!("{ilabel} {olabel} {weight}");
//!     }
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
//! * [`Far`] is `Send + Sync`: its index is immutable once opened, and a
//!   file-backed archive reads entries under a mutex. Each [`FarIter`]
//!   keeps its own cursor, so any number can stream one archive at once.
//! * [`FarWriter`] is `Send` but not `Sync`: one thread at a time writes.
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
//! [`Error`] whose message includes OpenFST's own diagnostic: the bridge
//! installs a stream buffer on `std::cerr` that captures, per thread, what
//! OpenFST writes during a call. Outside a call, and on threads not inside
//! one, `std::cerr` behaves as before. Any other user of OpenFST in the
//! same process sees the flag cleared too, and anything that sets it back
//! to `true` makes every OpenFST error fatal again.
//!
//! Two things stay outside this crate's control:
//!
//! * `CHECK` and `LOG(FATAL)` always exit. OpenFST's `CHECK` macros and
//!   `LOG(FATAL)` call `exit(1)` unconditionally, in release builds as well
//!   as debug builds; `NDEBUG` only disables `DCHECK` and `assert`. They
//!   guard internal invariants rather than input, and the bridge validates
//!   state ids, labels, weights, and every archive entry before calling
//!   into OpenFST so that ordinary misuse and corrupt input are an
//!   [`Error`], not an exit. A fatal message is still written to stderr.
//! * `FST_FLAGS_fst_read_mode` is ignored: archive entries are always read
//!   through a stream, never `mmap`ed.
//!
//! # C++ interop
//!
//! [`FstView::as_raw_expanded_fst`], [`Fst::as_raw_vector_fst_mut`], and
//! [`Fst::from_raw_vector_fst`] expose the underlying OpenFST objects as raw
//! pointers for code that links the same OpenFST and needs operations this
//! crate does not bind.

#![warn(missing_docs)]
#![warn(clippy::pedantic)]
#![deny(unsafe_op_in_unsafe_fn)]

mod algorithms;
mod error;
mod far;
mod fst;
mod io;
mod ops;
mod path;
mod symbol_table;
mod types;
mod weight;

pub use algorithms::{
    compose, enumerate_paths, n_best, shortest_path, shortest_paths, NBestOptions, NBestSearch,
};
pub use error::{Error, Operation, Result};
pub use far::{ArcType, Far, FarIter, FarType, FarWriter};
pub use fst::{
    Arcs, Fst, FstView, LinearFst, Piece, ProjectType, Properties, SortOrder, SortedFst,
};
pub use ops::{
    arc_map, compose_with_options, decode, determinize, difference, difference_with_options,
    encode, equal, equivalent, intersect, intersect_with_options, isomorphic, prune, push,
    rand_gen, reverse, shortest_distance, shortest_path_fst, ArcMapKind, ClosureType,
    ComposeFilter, ComposeOptions, DeterminizeOptions, DeterminizeType, EncodeFlags, EncodeTable,
    MinimizeOptions, PruneOptions, PushOptions, RandArcSelector, RandGenOptions, ReweightType,
    RmEpsilonOptions, ShortestDistanceOptions, ShortestPathOptions,
};
pub use path::Path;
pub use symbol_table::{SymbolTable, SymbolTableIntoIter, SymbolTableIter};
pub use types::{Label, StateId, Tr};
pub use weight::Weight;

/// Clears `FST_FLAGS_fst_error_fatal` so that OpenFST errors become
/// [`Error`]s instead of `exit(1)`, and installs the per-thread capture of
/// OpenFST's diagnostics. The bridge already does both from a static
/// initializer when the crate is linked in; this repeats it in case of
/// static-initialization order surprises. Called by every constructor;
/// calling it again is harmless. The flag is process-global and also affects
/// any other user of OpenFST in the same process.
pub fn initialize() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(openfst_sys::initialize);
}
