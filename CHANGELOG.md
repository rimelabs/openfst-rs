# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Standalone two-crate Cargo workspace: `openfst-sys` (cxx FFI bindings and
  the OpenFST build) and `openfst` (the safe Rust API).
- Vendored OpenFST 1.8.4 sources in `openfst-sys/vendor/openfst`, compiled
  by `openfst-sys`'s build script with no system dependency beyond a C++17
  compiler. This is the default (`vendored` feature).
- Alternative build modes selected by environment variables:
  `OPENFST_DIR` (an installed OpenFST prefix, with `OPENFST_STATIC=1` for
  static linking), `OPENFST_NO_VENDOR=1` / `OPENFST_USE_PKG_CONFIG=1` or
  `--no-default-features` (resolve OpenFST through `pkg-config`), and
  `DOCS_RS` (skip the C++ build entirely so documentation can be generated
  without a compiler).
- `openfst-sys` exports `DEP_OPENFST_INCLUDE`, `DEP_OPENFST_BRIDGE_INCLUDE`,
  and `DEP_OPENFST_ROOT` to dependents' build scripts.
- Raw C++ pointer interop: `FstView::as_raw_expanded_fst`,
  `Fst::as_raw_vector_fst_mut`, and `Fst::from_raw_vector_fst` expose and
  adopt `fst::ExpandedFst<fst::StdArc>` / `fst::VectorFst<fst::StdArc>`
  pointers for use with other C++ code linked into the same binary.
- FAR archive reading (`sttable` archives of `standard` arcs) from a path
  and from an in-memory byte buffer, with `Far::get_sorted` returning a
  shareable `SortedFst` without a copy when the entry is already a sorted
  `const` FST.
- Composition, arc sorting, epsilon removal, pruning, projection, connection,
  shortest-path, path enumeration, and resumable n-best search over
  tropical-weight (`StdArc`) FSTs, bit-exact with OpenFST 1.8.4.
- A `cargo-fuzz` target (`fuzz/far_from_bytes`) for `Far::from_bytes`,
  property-based tests (`proptest`) of the `Weight` semiring, `SymbolTable`
  invariants, and `n_best` against exhaustive enumeration, and compile-time
  `Send`/`Sync` assertions (`static_assertions`, `compile_fail` doctests).

### Security

- Archive entries are bounds-checked before OpenFST deserializes them:
  FST headers (only `vector` and `const` types are accepted, so an archive
  can no longer make OpenFST `dlopen` a shared object by type name, and a
  type name with high-bit bytes no longer reaches `isalnum`), symbol
  tables, and serialized bodies have every count and length checked
  against the bytes that remain, with divisions instead of
  multiplications so that huge counts cannot wrap the comparison. Headers
  claiming billions of states or arcs, or symbol tables claiming
  `0x1555_5555_5555_5556` entries, are rejected without allocating.
- After every archive read, every start state, arc destination, label and
  weight is range-checked; `const` state tables are checked for
  `pos + narcs` within the arc table and for member final weights.
- `Far::open("")` is an error instead of reading standard input; `stlist`
  and single-`fst` archives are rejected by name; both `Far::open` and
  `Far::from_bytes` go through the same index validation and behave
  identically, including on a zero-entry archive.
- Non-member weights (`NaN`, `-inf`) are rejected with
  `Error::InvalidWeight` in `set_final`, `add_arc`, `prune` and the n-best
  prune threshold, so a `NaN` threshold no longer bypasses pruning; a
  non-positive or non-finite determinization delta is rejected.
- Shortest distances are computed and checked before `Prune`, so a lattice
  whose distances diverge (a negative cycle) is `Error::Operation` rather
  than undefined pruning; the n-best one-best path is validated after
  decoding.
- Path counts, limits and state caps beyond `i32::MAX` are rejected before
  crossing the bridge instead of being truncated.
- OpenFST's diagnostics are captured through a thread-local `std::cerr`
  router and included in `Error::Operation` messages; concurrent failures
  on different threads never mix. `FST_FLAGS_fst_error_fatal` is cleared
  from a static initializer as well as from `openfst::initialize`.

### Changed

- Labels and state ids are the newtypes `Label` and `StateId` (never
  negative; `kNoStateId` is `Option<StateId>`), and a transition is `Tr`
  instead of `Arc`, leaving `Arc` free for `std::sync::Arc`.
- `FstView::start` returns `Option<StateId>`; `FstView::is_empty`,
  `FstView::is_final` and `FstView::num_arcs_total` were added; `FstView`
  is object-safe (`&dyn FstView` works with every algorithm).
- `shortest_path` returns `Result<Option<Path>>` and `shortest_paths`,
  `n_best` and `enumerate_paths` return an empty `Vec` for an FST that
  accepts nothing; `Error::NoPath` is gone.
- `n_best(lattice, n, &NBestOptions)` and `NBestSearch::try_new(lattice,
  &NBestOptions)` take the path count separately from the options
  (`NBestConfig` was renamed to `NBestOptions`).
- `LinearFst::to_fst` returns `Result<Fst>`.
- `Far::path` returns `Option<&Path>`, `Far::far_type` and
  `Far::arc_type` return the enums `FarType` and `ArcType`, and
  `Far::contains` returns `Result<bool>`.
- `Error::Operation` carries an `Operation` enum instead of a string;
  `Error::InvalidUtf8` carries the offending bytes and its `Utf8Error`
  source; `Error` is `Eq`.
- `Path` exposes `trs`, `into_trs`, `iter`, `AsRef<[Tr]>` and
  `IntoIterator`; `Arcs` is `Clone`, `Debug`, `ExactSizeIterator`,
  `DoubleEndedIterator` and `FusedIterator`; `Properties` is `Hash` with a
  named-flag `Debug`; `SymbolTable` is `Eq`, `FromIterator<(Label, S)>` and
  `IntoIterator`.
- Minimum supported Rust version raised to 1.82.
