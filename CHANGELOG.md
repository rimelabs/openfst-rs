# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.1] - 2026-12-28

### Changed

- `Fst::rm_epsilon`, `Fst::rm_epsilon_with`, and `n_best` / `NBestSearch` take
  an epsilon-free fast path when an FST has no `(0, 0)` arcs, no duplicate
  `(ilabel, olabel, nextstate)` arcs at any state, at most 32 arcs per state,
  and member weights, matching OpenFST 1.8.5 `fst::RmEpsilon` bit-for-bit on
  states, arcs, weights, and cached properties while avoiding epsilon-closure
  setup.
- `openfst-sys`'s `pkg-config` build mode now exports all reported include
  directories in `DEP_OPENFST_INCLUDE` joined with `std::env::join_paths`
  instead of only the first directory (single-path outputs are unchanged;
  downstream build scripts that support multi-directory `pkg-config` setups
  should split with `std::env::split_paths`).

### Fixed

- `FstView::properties` and `FstView::properties_with` no longer trigger an
  out-of-bounds read in OpenFST 1.8.5's `ComputeProperties` when called on a
  non-empty FST with no start state and weighted arcs.

## [0.1.0] - 2026-12-22

### Added

- Standalone two-crate Cargo workspace (MSRV 1.88, Cargo resolver 3):
  `openfst-sys` (cxx FFI bindings and the OpenFST build) and `openfst`
  (the safe Rust API).
- A trimmed copy of OpenFST 1.8.5 (tag `1.8.5` of `google-research/openfst`,
  without the command-line tools, tests, and unused extensions) vendored
  directly at `openfst-sys/vendor/openfst`, so a plain `git clone` builds
  with no submodules and no system dependency beyond a C++17 compiler. This
  is the default (`vendored` feature).
- The C++ optimization level follows Cargo's: `-O3` for the `release` and
  `bench` profiles, `-O2` otherwise, unless `OPENFST_OPT_LEVEL` is set.
- Alternative build modes targeting OpenFST 1.8.5, selected by environment
  variables: `OPENFST_DIR` (an installed OpenFST 1.8.5 prefix, with
  `OPENFST_STATIC=1` for static linking), `OPENFST_NO_VENDOR=1` /
  `OPENFST_USE_PKG_CONFIG=1` or `--no-default-features` (resolve OpenFST
  1.8.5 through `pkg-config`), and `DOCS_RS` (skip the C++ build entirely
  so documentation can be generated without a compiler).
- `openfst-sys` exports `DEP_OPENFST_INCLUDE`, `DEP_OPENFST_BRIDGE_INCLUDE`,
  and `DEP_OPENFST_ROOT` to dependents' build scripts.
- Raw C++ pointer interop: `FstView::as_raw_expanded_fst`,
  `Fst::as_raw_vector_fst_mut`, and `Fst::from_raw_vector_fst` expose and
  adopt `fst::ExpandedFst<fst::StdArc>` / `fst::VectorFst<fst::StdArc>`
  pointers for use with other C++ code linked into the same binary.
- Strongly typed core API: non-negative `Label` and `StateId` newtypes
  (with `Option<StateId>` for absent states), `Tr` transitions (leaving
  `Arc` free for `std::sync::Arc`), tropical `Weight` semiring, fallible
  `LinearFst::to_fst`, and an object-safe `FstView` trait (`&dyn FstView`
  works with every algorithm) exposing `start` (`Option<StateId>`),
  `is_empty`, `is_final`, `num_arcs_total`, and `Arcs` (`Clone`, `Debug`,
  `ExactSizeIterator`, `DoubleEndedIterator`, `FusedIterator`).
- Structured `Error` type (`Eq`): `Error::Operation` carries a typed
  `Operation` enum, and `Error::InvalidUtf8` carries the offending bytes
  and its `Utf8Error` source.
- FAR archive reading (`sttable` and `stlist` archives of `standard` arcs)
  from a path and from an in-memory byte buffer: `Far::path` returns
  `Option<&Path>`, `Far::far_type` and `Far::arc_type` return the `FarType`
  and `ArcType` enums, `Far::contains` returns `Result<bool>`,
  `Far::get_sorted` returns a shareable `SortedFst` without a copy when the
  entry is already a sorted `const` FST, and `Far::iter` (and
  `IntoIterator for &Far`) streams any archive in key order through a
  `FarIter` (the only way through an `stlist`).
- `FarWriter` writes `sttable` and `stlist` archives entry by entry in the
  layout `farcreate` produces, checking key order as it goes; `finish` (or
  dropping the writer) completes the archive.
- Standalone binary `.fst` I/O: `Fst::read_file` / `Fst::read_bytes` read
  a `vector` or `const` file into a mutable FST, `SortedFst::read_file` /
  `SortedFst::read_bytes` read straight into an arc-sorted `SortedFst`
  (using an already-sorted `const` file as stored), and
  `FstView::write_file` / `FstView::write_bytes` write any FST back with
  its symbol tables, all through the same bounded readers as archive
  entries.
- A mutable `SymbolTable` (`Eq`, `FromIterator<(Label, S)>`,
  `IntoIterator`, `with_name`, `add_symbol`, `add_symbol_with_key`,
  `remove_symbol`, `available_key`, `contains_label`, `contains_name`,
  `table_name`, `set_table_name`) with OpenFST's binary and text I/O
  (`read_file`, `read_bytes`, `read_text_file`, `read_text`, `write_file`,
  `write_bytes`, `write_text_file`, `write_text`),
  `SymbolTable::labeled_checksum` (lowercase hex encoding of OpenFST's
  32-byte `LabeledCheckSum` digest), and `Fst::set_input_symbols` /
  `Fst::set_output_symbols` to attach or remove a table on an FST.
- FST mutation and inspection: `Fst::add_states`, `delete_states`,
  `delete_all_states`, `delete_arcs`, `delete_arcs_count`, `set_arc`,
  `reserve_states`, `reserve_arcs`; `FstView::num_input_epsilons`,
  `num_output_epsilons`, `verify`, `type_name`, `known_properties` and
  `properties_with`; and all 35 of OpenFST's property bits as named
  `Properties` constants (`Hash`, named-flag `Debug`, `EMPTY`, `ALL`, and
  `EXPANDED` through `UNWEIGHTED_CYCLES`) with `contains`, `intersects`,
  `union`, `intersection`, `difference`, the bit operators, and `from_bits`
  / `from_bits_truncate`.
- Composition, arc sorting, epsilon removal, pruning, projection, connection,
  shortest-path (`shortest_path` returning `Result<Option<Path>>`,
  `shortest_paths` and `enumerate_paths` returning an empty `Vec` when an
  FST accepts nothing), `Path` (`trs`, `into_trs`, `iter`, `AsRef<[Tr]>`,
  `IntoIterator`), and resumable n-best search
  (`n_best(lattice, n, &NBestOptions)` and
  `NBestSearch::try_new(lattice, &NBestOptions)`) over tropical-weight
  (`StdArc`) FSTs, bit-exact with OpenFST 1.8.5.
- The Tier-1 OpenFST algorithms with their option structs: `Fst::union`,
  `Fst::concat`, `Fst::closure`, `reverse`; `compose_with_options`,
  `intersect`, `difference` (`ComposeOptions`, `ComposeFilter`);
  `determinize` (`DeterminizeOptions`, `DeterminizeType`), `Fst::minimize`
  (`MinimizeOptions`), `push` (`PushOptions`, `ReweightType`), `equivalent`,
  `isomorphic`, `equal`; `Fst::invert`, `Fst::top_sort`, `Fst::state_sort`,
  `Fst::relabel`, `Fst::relabel_with_tables`, `encode` / `decode`
  (`EncodeFlags`, `EncodeTable`), `arc_map` (`ArcMapKind`);
  `shortest_path_fst` (`ShortestPathOptions`), `shortest_distance`
  (`ShortestDistanceOptions`), `prune` / `Fst::prune_with` (`PruneOptions`),
  `Fst::rm_epsilon_with` (`RmEpsilonOptions`) and `rand_gen`
  (`RandGenOptions`, `RandArcSelector`). Every prune, including the one
  epsilon removal asks for, checks its shortest distances first.
- The unpublished `bench-compare` crate: a three-way Criterion comparison
  of `openfst`, `rustfst` and raw OpenFST C++ (through an `extern "C"` shim
  compiled against the same headers) on identical fixtures, with unit tests
  that check the engines agree on every fixture.
- A `cargo-fuzz` target (`fuzz/far_from_bytes`) for `Far::from_bytes` that
  also streams every archive through `Far::iter`, property-based tests
  (`proptest`) of the `Weight` semiring, `SymbolTable` invariants, and
  `n_best` against exhaustive enumeration, and compile-time `Send`/`Sync`
  assertions (`static_assertions`, `compile_fail` doctests) on every
  public type, the Tier-1 option structs included.

### Security

- Archive entries and standalone `.fst` files are bounds-checked before
  OpenFST deserializes them: FST headers (only `vector` and `const` types
  are accepted, so a file can no longer make OpenFST `dlopen` a shared
  object by type name, and a type name with high-bit bytes no longer
  reaches `isalnum`), symbol tables (standalone ones too), and serialized
  bodies have every count and length checked against the bytes that
  remain, with divisions instead of multiplications so that huge counts
  cannot wrap the comparison. Headers claiming billions of states or arcs,
  or symbol tables claiming `0x1555_5555_5555_5556` entries, are rejected
  without allocating. The property bits a header carries are discarded, so
  a forged `kAcyclic` or `kILabelSorted` cannot make an algorithm skip a
  cycle check or an arc sort.
- After every read, every start state, arc destination, label and weight
  is range-checked; `const` state tables are checked for `pos + narcs`
  within the arc table, for member final weights, and for `niepsilons` /
  `noepsilons` counts that match the arcs actually stored.
- `Far::open("")`, `Fst::read_file("")` and `SymbolTable::read_file("")`
  are errors instead of reads of standard input, and the `write_file`
  counterparts refuse the empty path instead of writing to standard
  output. A single-`fst` file handed to `Far::open` is rejected by name
  (read it with `Fst::read_file`); an `stlist` opens, streams through
  `Far::iter` with every entry validated as it is read, and refuses
  random access by name. Both `Far::open` and `Far::from_bytes` go through
  the same index validation and behave identically, including on a
  zero-entry archive. `FarWriter` refuses an empty key and a key out of
  order (equal keys are allowed in an `stlist`), so it never writes an
  archive its reader would refuse.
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
