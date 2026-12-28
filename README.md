# openfst-rs

Safe Rust bindings to [OpenFST](https://github.com/google-research/openfst) 1.8.5, the C++
weighted finite-state transducer library, with a trimmed copy of the
library's source vendored in the repository so that `cargo build` needs
nothing beyond a C++17 compiler. The bindings can also link against an
installed OpenFST 1.8.5 (see [Build modes](#build-modes)).

The workspace has two published crates and one benchmark crate:

| Crate | Purpose |
| --- | --- |
| [`openfst-sys`](openfst-sys) | The cxx FFI bridge and the OpenFST build. |
| [`openfst`](openfst) | The safe API: `.fst` and FAR I/O, symbol tables, FST mutation and properties, composition, determinization and the other Tier-1 algorithms, shortest paths, n-best search. |
| [`bench-compare`](bench-compare) | Unpublished. A three-way Criterion comparison of `openfst`, `rustfst` and raw OpenFST C++ on identical fixtures (see [Benchmarks](#benchmarks)). |

A plain clone is enough; there are no git submodules to fetch:

```sh
git clone https://github.com/rimelabs/openfst-rs
cd openfst-rs && cargo test --workspace
```

## When to use this instead of `rustfst`

[`rustfst`](https://crates.io/crates/rustfst) is a pure-Rust FST library
and is the right choice for most Rust projects: no C++ toolchain, no FFI,
and a broader algorithm surface than this crate exposes.

`openfst-rs` exists for two things `rustfst` does not provide:

- **Bit-exact parity with OpenFST 1.8.5.** Every operation runs OpenFST's
  own code, so state numbering, arc order, tie-breaking among equal-weight
  paths, and determinization behave exactly as they do in the C++ tools
  and in Python bindings such as `pynini`. Grammars and expected outputs
  produced with those tools carry over without surprises.
- **Native FAR and `.fst` I/O.** `Far::open` reads OpenFST's `sttable`
  and `stlist` archives from a path and `Far::from_bytes` reads one already
  in memory, without touching the filesystem; `FarWriter` writes either
  format, and `Fst::read_file` / `FstView::write_file` handle standalone
  `.fst` files. Every read validates the bytes the same way (see
  [FAR support](#far-support)).

Only `fst::StdArc` (tropical weights) is instantiated.

## Quick start

```toml
[dependencies]
openfst = "0.1"
```

Build two small transducers by hand, compose them, and read the best path:

```rust
use openfst::{compose, shortest_path, Fst, FstView, Label, SortOrder, Tr, Weight};

fn main() -> openfst::Result<()> {
    // "a" -> "b" with cost 0.5.
    let mut left = Fst::new();
    let s0 = left.add_state();
    let s1 = left.add_state();
    left.set_start(s0)?;
    left.set_final(s1, Weight::ONE)?;
    left.add_arc(s0, Tr::new(b'a'.into(), b'b'.into(), Weight::new(0.5), s1))?;

    // "b" -> "c" with cost 1.0, arc-sorted on its input side for composition.
    let mut right = Fst::new();
    let t0 = right.add_state();
    let t1 = right.add_state();
    right.set_start(t0)?;
    right.set_final(t1, Weight::ONE)?;
    right.add_arc(t0, Tr::new(b'b'.into(), b'c'.into(), Weight::new(1.0), t1))?;
    let right = right.into_sorted(SortOrder::InputLabel)?;

    let lattice = compose(&left, &right)?;
    assert!(!lattice.is_empty());
    let best = shortest_path(&lattice)?.expect("the lattice accepts \"a\"");
    for (ilabel, olabel, weight) in best.triples() {
        println!("{ilabel} -> {olabel} ({weight})");
    }
    println!("total cost {}", best.weight());
    let output: Vec<u8> = best.output_labels().filter_map(Label::as_byte).collect();
    assert_eq!(output, b"c");
    Ok(())
}
```

Read a grammar from a FAR archive and run text through it:

```rust,no_run
use openfst::{compose, n_best, shortest_path, Far, FstView, LinearFst, NBestOptions, SortOrder};

fn main() -> openfst::Result<()> {
    let far = Far::open("grammars.far")?;
    println!("entries: {:?}", far.entry_names()?);

    // `SortedFst` is `Send + Sync`: load once, share across threads. An
    // entry stored as an already-sorted `const` FST is used as read.
    let grammar = far.get_sorted("TOKENIZE", SortOrder::InputLabel)?;
    let names = grammar.output_symbols()?;

    let input = LinearFst::from_bytes(b"I have 42 apples")?.to_fst()?;
    let mut lattice = compose(&input, &grammar)?;
    lattice.rm_epsilon()?;
    if let Some(best) = shortest_path(&lattice)? {
        for label in best.output_labels() {
            match names.as_ref().and_then(|table| table.name(label)) {
                Some(name) => print!("{name} "),
                None => print!("{} ", label.as_byte().map_or('?', char::from)),
            }
        }
        println!();
    }

    // The eight best distinct analyses, pruned to a band around the best.
    let options = NBestOptions::new().with_prune_threshold(openfst::Weight::new(210.0));
    for path in n_best(&lattice, 8, &options)? {
        println!("{}: {} labels", path.weight(), path.len());
    }

    // The same archive, from bytes already in memory.
    let bytes = std::fs::read("grammars.far").expect("readable archive");
    let in_memory = Far::from_bytes(&bytes)?;
    let tokenizer = in_memory
        .contains("TOKENIZE")?
        .then(|| in_memory.get("TOKENIZE"))
        .transpose()?;
    assert!(tokenizer.is_some());
    Ok(())
}
```

Labels and state ids are the newtypes `Label` and `StateId`, which only
hold values OpenFST accepts (never negative); a transition is a `Tr`. A
search that finds nothing returns `Ok(None)` (`shortest_path`) or an empty
`Vec` (`shortest_paths`, `n_best`, `enumerate_paths`), never an error.

## API overview

Everything below runs OpenFST 1.8.5's own code over `StdArc`; the API
reference on docs.rs has a runnable example on each entry point.

- **Standalone `.fst` I/O.** `Fst::read_file` / `Fst::read_bytes` read a
  `vector` or `const` FST (`fstcompile`'s output) into a mutable `Fst`;
  `SortedFst::read_file` / `SortedFst::read_bytes` read straight into a
  shareable, arc-sorted `SortedFst`, using a `const` file that is already
  sorted the requested way as stored. `FstView::write_file` and
  `FstView::write_bytes` write either kind back in OpenFST's format, symbol
  tables included. Every read is bounds-checked like an archive entry (see
  [FAR support](#far-support)).
- **FAR writing and streaming.** `FarWriter::create` writes an `sttable` or
  `stlist` archive entry by entry in key order, as `farcreate` would;
  `Far::iter` streams any archive in order, which is the only way through
  an `stlist`, while `Far::get`, `Far::get_sorted`, `Far::contains` and
  `Far::entry_names` address an `sttable` by key.
- **Symbol tables.** `SymbolTable` is a plain Rust value: build one with
  `add_symbol` / `add_symbol_with_key` / `remove_symbol`, look up either
  way, iterate, and read or write it in OpenFST's binary and text formats
  (`read_file`, `read_text`, `write_bytes`, `write_text`, ...);
  `labeled_checksum` is OpenFST's own digest. `Fst::set_input_symbols` and
  `Fst::set_output_symbols` attach a table to an FST, where `.fst` files
  and FAR entries carry it.
- **Mutation and inspection.** Beyond `add_state`, `add_arc`, `set_start`
  and `set_final`: `add_states`, `delete_states`, `delete_all_states`,
  `delete_arcs`, `delete_arcs_count`, `set_arc`, `reserve_states`,
  `reserve_arcs`, `num_input_epsilons`, `num_output_epsilons`, `verify`,
  and `type_name`. `Properties` carries all 35 of OpenFST's property bits
  as named constants with the usual set operators; `FstView::properties`
  computes every pair, `known_properties` reports what is cached, and
  `properties_with` asks for a mask with or without computing it.
- **Tier-1 algorithms.** Rational operations (`Fst::union`, `Fst::concat`,
  `Fst::closure`, `reverse`); composition with explicit options and the set
  operations `intersect` and `difference` (`ComposeOptions`,
  `ComposeFilter`); `determinize` (`DeterminizeOptions`, `DeterminizeType`),
  `Fst::minimize` (`MinimizeOptions`), `push` (`PushOptions`,
  `ReweightType`) and the tests `equivalent`, `isomorphic` and `equal`;
  `Fst::invert`, `Fst::top_sort`, `Fst::state_sort`, `Fst::relabel`,
  `Fst::relabel_with_tables`, `encode` / `decode` (`EncodeFlags`,
  `EncodeTable`) and `arc_map` (`ArcMapKind`); `shortest_path_fst`
  (`ShortestPathOptions`), `shortest_distance` (`ShortestDistanceOptions`),
  `prune` (`PruneOptions`), `Fst::rm_epsilon_with` (`RmEpsilonOptions`) and
  `rand_gen` (`RandGenOptions`, `RandArcSelector`). Each option struct is
  `Copy`, built with `const fn` setters, and checked before OpenFST runs: a
  non-member weight, a delta that is not positive and finite, or a count
  beyond `i32::MAX` is an error, not undefined behaviour inside OpenFST.

## FAR support

`Far::open` and `Far::from_bytes` read `sttable` archives of `standard`
arcs, the format `farcompilestrings` and `pynini.Far` write by default, and
`stlist` archives, which have no index: an `stlist` can only be streamed in
order with `Far::iter`, and `get`, `get_sorted`, `contains` and
`entry_names` report an `Error::Operation` on one. A single-`fst` file is
reported by name as `Error::Open`; read it with `Fst::read_file`.
`FarWriter` writes either archive format in OpenFST's own layout.

Both constructors parse and bounds-check the key index once, and every
entry read is validated before OpenFST deserializes it: the FST header
(only the `vector` and `const` types; OpenFST is never asked to load a type
by name, so no shared object is ever `dlopen`ed), any symbol tables, and
the serialized body, with every count and length checked against the bytes
that remain. After the read, every state id, label and weight is checked
to be in range. A corrupt, truncated or adversarial archive is therefore an
`Error`, not an out-of-bounds read, an allocation of the size a header
claims, or a process exit. The `fuzz/` directory holds a `cargo-fuzz`
target for `Far::from_bytes`.

A file-backed archive keeps its file open and reads entries under a mutex;
a bytes-backed one reads without locking. `Far::get` returns a mutable
`Fst`; `Far::get_sorted` returns a `SortedFst` and skips the copy when the
entry is a `const` FST already sorted the requested way.

## Build modes

`openfst-sys` picks how to obtain OpenFST from its features and a few
environment variables, checked in this order:

1. **`DOCS_RS`** set: no C++ is compiled. Rustdoc builds the crates' API
   documentation without a compiler. Used by docs.rs and by the
   `docs-rs` CI job.
2. **`OPENFST_DIR=<prefix>`**: link an installed OpenFST 1.8.5 from
   `<prefix>/include` and `<prefix>/lib` (or `<prefix>/lib64`). Shared
   `libfst` / `libfstfar` by default; set `OPENFST_STATIC=1` to link the
   static archives instead (`libfst.a` is force-linked so the FST type
   registrations survive).
3. **`pkg-config`**: selected by building with `--no-default-features`
   (turning off the `vendored` feature), by setting `OPENFST_NO_VENDOR=1`
   or `OPENFST_USE_PKG_CONFIG=1`, or when the vendored sources are missing
   from the checkout. Probes the `openfst` package at version 1.8.5.
4. **Bundled OpenFST 1.8.5** (the default, `vendored` feature): compiles
   the trimmed sources vendored at `openfst-sys/vendor/openfst` (tag
   `1.8.5` of [google-research/openfst](https://github.com/google-research/openfst),
   without the command-line tools, tests, and unused extensions) with the
   `cc` crate. The core library and the FAR extension's `sttable` /
   `stlist` readers are built.

Every mode targets OpenFST 1.8.5 and compiles with C++17.
The C++ optimization level is `OPENFST_OPT_LEVEL` when set, otherwise `-O3`
when Cargo's own opt-level is 3 (the `release` and `bench` profiles) and
`-O2` for every other profile, so debug builds stay quick to compile while
release builds get the same code a plain OpenFST build would. `NDEBUG` is
defined unless Cargo's debug assertions are on. `CXXSTDLIB` is honored by
the `cc` crate.

## Raw C++ interop

Other C++ code linked into the same binary can exchange FSTs with this crate
without copying:

- `FstView::as_raw_expanded_fst` returns a `*const c_void` pointing to a
  `const fst::ExpandedFst<fst::StdArc>` for any FST (`Fst` or `SortedFst`).
  It stays valid as long as the Rust value does and the FST is not mutated.
- `Fst::as_raw_vector_fst_mut` returns a `*mut c_void` pointing to a
  `fst::VectorFst<fst::StdArc>` for a mutable `Fst`.
- `Fst::from_raw_vector_fst` takes a `*mut c_void` and takes ownership of
  the heap-allocated `fst::VectorFst<fst::StdArc>` behind it, which must have
  been created with `new`. The pointer must not be used afterwards; it is
  deleted when the `Fst` drops, or at once if the FST is rejected.

The safe crate hands out `c_void` pointers so that it does not need to name
C++ types. The `openfst_sys` crate also exposes the typed opaque pointers
`*const openfst_sys::StdExpandedFst` and `*mut openfst_sys::StdVectorFst`
through `fst_as_expanded_ptr`, `fst_as_vector_mut_ptr`, and
`fst_from_raw_vector`; cast the `c_void` pointers to those types to use them.
Separately, `FstView::as_raw_handle` and `Fst::as_raw_handle_mut` expose the
bridge's own `openfst_sys::FstHandle` for callers that drive the
`openfst-sys` functions directly.

To compile C++ against the same headers, `openfst-sys` exports these
variables to dependents' build scripts:

| Variable | Contents |
| --- | --- |
| `DEP_OPENFST_INCLUDE` | The OpenFST include directory (`<fst/fst.h>`), or multiple directories joined with `std::env::join_paths` when `pkg-config` reports more than one (parse with `std::env::split_paths`; absent when `pkg-config` reports none). |
| `DEP_OPENFST_BRIDGE_INCLUDE` | The `bridge/` directory holding `bridge.h` (include it as `<bridge.h>`). |
| `DEP_OPENFST_ROOT` | The `openfst-sys` crate root, which contains `bridge/bridge.h`. |

A dependent must declare `openfst-sys` in its own `[dependencies]` for these
to be set.

## Thread safety

- `SortedFst` (an arc-sorted, immutable `ConstFst`) is `Send + Sync`. Load
  a grammar once, wrap it in `std::sync::Arc`, and compose against it from
  any number of threads.
- `Fst` (a `VectorFst`) is `Send` but not `Sync`: one thread at a time.
- `NBestSearch` is `Send` but not `Sync`, for the same reason.
- `Far` is `Send + Sync`. Its index is immutable once opened; a file-backed
  archive reads entries under a mutex. Each `FarIter` keeps its own cursor
  and is `Send`, so any number of threads can stream one archive at once.
- `FarWriter` is `Send` but not `Sync`: it owns its file stream, and one
  thread at a time writes.
- `EncodeTable` is `Send` but not `Sync`: OpenFST's `EncodeMapper` is only
  thread-compatible.
- `SymbolTable` is a plain Rust value, `Send + Sync` like any other.
- Lazy OpenFST objects (`ComposeFst`, `DeterminizeFst`) and iterators never
  cross the bridge. Every operation expands its result into an owned FST
  before returning.

These claims are checked at compile time in `openfst/tests/properties.rs`
(`static_assertions`, plus `compile_fail` doctests on `Fst`, `NBestSearch`,
`FarWriter` and `EncodeTable`), and the `concurrency` and
`stress_concurrency` tests exercise them under ThreadSanitizer in CI.

## Error handling

OpenFST does not throw. It logs to `std::cerr`, sets an error property on
the FST, and by default calls `exit(1)`. The bridge turns that into Rust
errors, with some process-wide caveats:

- **`FST_FLAGS_fst_error_fatal` is process-global.** The bridge clears it
  from a static initializer when the crate is linked and again in
  `openfst::initialize`, so OpenFST sets the error property instead of
  exiting. Every operation then checks the property and returns
  `Error::Operation`. Any other user of OpenFST in the same process sees the
  flag cleared too, and anything that sets it back to `true` makes every
  OpenFST error fatal again.
- **Diagnostics are captured, per thread.** The bridge installs a stream
  buffer on `std::cerr` that routes what OpenFST writes during a call on
  one thread into that thread's capture, and includes it in the
  `Error::Operation` message (for example, the `ComposeFst: 1st argument
  cannot match on output labels ...` text of an unsorted composition).
  Outside a call, and on threads not inside one, `std::cerr` behaves as
  before. The capture buffers share nothing, so concurrent failures never
  mix their messages; concurrent OpenFST `LOG(ERROR)` calls do still share
  OpenFST's one global `std::cerr` stream object, whose internal formatting
  state (such as the width libstdc++ resets after every insertion) is
  unsynchronized.
- **`CHECK` and `LOG(FATAL)` always exit.** OpenFST's `CHECK` macros and
  `LOG(FATAL)` call `exit(1)` unconditionally, in release builds as well as
  debug builds. Defining `NDEBUG` only disables `DCHECK` and `assert`.
  Conditions OpenFST guards with `CHECK` (internal invariants, not input
  validation) terminate the process and cannot be caught from Rust. The
  bridge validates state ids, labels, weights, mutability, path counts,
  and every archive entry before calling into OpenFST so that ordinary
  misuse and corrupt input are an `Error`, not an exit. A fatal message is
  still written to stderr before the exit.
- **`FST_FLAGS_fst_read_mode` is ignored.** Archive entries are always
  deserialized through a stream, never `mmap`ed, whatever the flag says.
- **Non-member weights are refused.** `NaN` (OpenFST's `NoWeight`) and
  `-inf` are rejected with `Error::InvalidWeight` wherever a weight is
  taken, including prune thresholds, so a `NaN` threshold cannot silently
  disable pruning. A shortest-distance computation that diverges (a
  negative cycle) is `Error::Operation`, not undefined pruning.

## Benchmarks

`bench-compare` times `openfst`, [`rustfst`](https://crates.io/crates/rustfst)
and OpenFST's C++ library called directly (through a small `extern "C"`
shim compiled in the same build) on identical, deterministically generated
fixtures: construction plus arc sorting of a 1,000-state / 4,000-arc
transducer, binary `.fst` read and write of that transducer, composition of
a 64-label linear acceptor with it and of `"123 abc"` with the
`TOKENIZE_AND_CLASSIFY` grammar from `openfst/testdata/toy_classify.far`,
epsilon removal of a 400-state transducer, determinization plus
minimization of a nondeterministic acyclic acceptor, and 1-best and 8-best
shortest paths over a 501-state lattice. The crate's unit tests check that
the three engines agree on the state and arc counts, or path weights, of
every fixture.

```sh
cargo test -p bench-compare     # the engines agree on every fixture
cargo bench -p bench-compare    # the comparison
```

### Measured results

Environment: Intel Xeon 6975P-C (`x86_64`, Linux), `rustc 1.94.1`,
`g++ (Debian 14.2.0-19) 14.2.0`, all three engines compiled at `-O3`
(`cargo bench -p bench-compare --bench comparison -- --warm-up-time 1
--measurement-time 3`), OpenFST 1.8.5 vs `rustfst 1.3.1`. Each figure is
the Criterion median of 100 samples. The nine cross-engine unit tests in
`bench-compare` verify identical state/arc counts and weights on every
fixture before the timings are taken.

| Benchmark | Fixture | `openfst` | `cpp_openfst` | `rustfst` |
|---|---|---:|---:|---:|
| `construct_and_arc_sort` | 1,000 states / 4,000 arcs | 307.6 µs | 211.3 µs | 110.3 µs |
| `fst_read_bytes` | 1,000 states / 4,000 arcs | 261.9 µs | 184.4 µs | 80.6 µs |
| `fst_write_bytes` | 1,000 states / 4,000 arcs | 287.9 µs | 149.0 µs | 22.7 µs |
| `compose_synthetic` | 64-symbol linear × 1,000/4,000 sorted transducer | 27.1 µs | 28.2 µs | 58.4 µs |
| `compose_toy_grammar` | `"123 abc"` × `TOKENIZE_AND_CLASSIFY` from `toy_classify.far` | 5.89 µs | 6.28 µs | 9.28 µs |
| `rm_epsilon` | 400 states, 213/612 epsilon arcs | 111.5 µs | 98.2 µs | 116.2 µs |
| `determinize_and_minimize` | 184 states / 602 arcs acyclic nondeterministic acceptor | 303.4 µs | 290.2 µs | 415.1 µs |
| `shortest_path_1best` | 501 states / 1,970 arcs DAG | 47.0 µs | 25.4 µs | 14.9 µs |
| `shortest_path_8best` | 501 states / 1,970 arcs DAG | 272.6 µs | 246.9 µs | 278.8 µs |

Takeaways:

- **Algorithmic hot paths match raw C++.** `compose_synthetic`,
  `compose_toy_grammar`, `determinize_and_minimize`, `rm_epsilon` and
  `shortest_path_8best` run within roughly 0–15% of the C++ library called
  directly (both `compose` rows are marginally faster than the C++ shim),
  because the FFI boundary is crossed once and OpenFST does all the work.
  On these five the crate beats `rustfst 1.3.1`: 2.15× on
  `compose_synthetic`, 1.58× on `compose_toy_grammar`, 1.37× on
  `determinize_and_minimize`, 1.04× on `rm_epsilon` and 1.02× on
  `shortest_path_8best`.
- **Fine-grained and I/O paths pay for validation and copying.**
  `construct_and_arc_sort` crosses the FFI boundary with per-arc
  validation on each of the 4,000 `add_arc` calls. `fst_read_bytes` pays
  the bounded pre-validation of the byte stream plus the post-read
  `validate_fst` pass. `fst_write_bytes` serialises through
  `std::ostringstream` and then copies into a `Vec<u8>` across FFI.
  `shortest_path_1best` goes through `shortest_path_fst` with `AutoQueue`
  and then runs `validate_fst` over the result FST. `rustfst`, being pure
  Rust, has none of these costs and wins on those four benchmarks.
- **`compose_toy_grammar` fixture note.** `toy_classify.far` carries
  sparse symbol tables (structural labels at 2,031,616), which
  `rustfst 1.3.1`'s binary FST reader rejects. The symbol tables are
  stripped before exporting the `.fst` bytes used by that benchmark; the
  transducer topology, arc labels and weights are identical across all
  three engines.

To reproduce:

```sh
cargo test -p bench-compare                    # cross-engine equivalence
cargo bench -p bench-compare --bench comparison # the numbers above
```

## Minimum supported Rust version

Rust 1.88 for `openfst-sys` and `openfst`, checked in CI. `bench-compare` is
unpublished and follows whatever `rustfst` requires.

## License

Apache License 2.0; see [LICENSE](LICENSE). The bundled OpenFST sources are
Copyright 2005-2026 Google LLC, also under the Apache License 2.0; see
[NOTICE](NOTICE).
