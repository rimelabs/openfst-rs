# openfst-rs

Safe Rust bindings to [OpenFST](https://www.openfst.org) 1.8.4, the C++
weighted finite-state transducer library, with the library's source vendored
so that `cargo build` needs nothing beyond a C++17 compiler.

The workspace has two crates:

| Crate | Purpose |
| --- | --- |
| [`openfst-sys`](openfst-sys) | The cxx FFI bridge and the OpenFST build. |
| [`openfst`](openfst) | The safe API: FSTs, FAR archives, composition, shortest paths, n-best search. |

## When to use this instead of `rustfst`

[`rustfst`](https://crates.io/crates/rustfst) is a pure-Rust FST library
and is the right choice for most Rust projects: no C++ toolchain, no FFI,
and a broader algorithm surface than this crate exposes.

`openfst-rs` exists for two things `rustfst` does not provide:

- **Bit-exact parity with OpenFST 1.8.4.** Every operation runs OpenFST's
  own code, so state numbering, arc order, tie-breaking among equal-weight
  paths, and determinization behave exactly as they do in the C++ tools
  and in Python bindings such as `pynini`. Grammars and expected outputs
  produced with those tools carry over without surprises.
- **Native FAR reading.** `Far` opens OpenFST's `sttable`, `stlist`, and
  single-`fst` archives from a path, and `Far::from_bytes` reads an
  in-memory `sttable` archive without touching the filesystem.

Only `fst::StdArc` (tropical weights) is instantiated.

## Quick start

```toml
[dependencies]
openfst = "0.1"
```

Build two small transducers by hand, compose them, and read the best path:

```rust
use openfst::{compose, shortest_path, Arc, Fst, FstView, SortOrder, Weight};

fn main() -> openfst::Result<()> {
    // "a" -> "b" with cost 0.5.
    let mut left = Fst::new();
    let s0 = left.add_state();
    let s1 = left.add_state();
    left.set_start(s0)?;
    left.set_final(s1, Weight::ONE)?;
    left.add_arc(s0, Arc::new(1, 2, Weight::new(0.5), s1))?;

    // "b" -> "c" with cost 1.0, arc-sorted on its input side for composition.
    let mut right = Fst::new();
    let t0 = right.add_state();
    let t1 = right.add_state();
    right.set_start(t0)?;
    right.set_final(t1, Weight::ONE)?;
    right.add_arc(t0, Arc::new(2, 3, Weight::new(1.0), t1))?;
    let right = right.into_sorted(SortOrder::InputLabel)?;

    let lattice = compose(&left, &right)?;
    let best = shortest_path(&lattice)?;
    for (ilabel, olabel, weight) in best.triples() {
        println!("{ilabel} -> {olabel} ({weight})");
    }
    println!("total cost {}", best.weight());
    assert_eq!(lattice.num_states(), 2);
    Ok(())
}
```

Read a grammar from a FAR archive and run text through it:

```rust,no_run
use openfst::{compose, shortest_path, Far, FstView, LinearFst, SortOrder};

fn main() -> openfst::Result<()> {
    let far = Far::open("grammars.far")?;
    println!("entries: {:?}", far.entry_names()?);

    // `SortedFst` is `Send + Sync`: load once, share across threads.
    let grammar = far.get("TOKENIZE")?.into_sorted(SortOrder::InputLabel)?;
    let names = grammar.output_symbols()?;

    let input = LinearFst::from_bytes(b"I have 42 apples")?.to_fst();
    let mut lattice = compose(&input, &grammar)?;
    lattice.rm_epsilon()?;
    let best = shortest_path(&lattice)?;
    for label in best.output_labels() {
        match names.as_ref().and_then(|table| table.name(label)) {
            Some(name) => print!("{name} "),
            None => print!("{} ", label as u8 as char),
        }
    }
    println!();

    // The same archive, from bytes already in memory (an `sttable` only).
    let bytes = std::fs::read("grammars.far").expect("readable archive");
    let in_memory = Far::from_bytes(&bytes)?;
    assert!(in_memory.contains("TOKENIZE"));
    Ok(())
}
```

## Build modes

`openfst-sys` picks how to obtain OpenFST from its features and a few
environment variables, checked in this order:

1. **`DOCS_RS`** set: no C++ is compiled. Rustdoc builds the crates' API
   documentation without a compiler. Used by docs.rs and by the
   `docs-rs` CI job.
2. **`OPENFST_DIR=<prefix>`**: link an installed OpenFST from
   `<prefix>/include` and `<prefix>/lib` (or `<prefix>/lib64`). Shared
   `libfst` / `libfstfar` by default; set `OPENFST_STATIC=1` to link the
   static archives instead (`libfst.a` is force-linked so the FST type
   registrations survive).
3. **`pkg-config`**: selected by building with `--no-default-features`
   (turning off the `vendored` feature) or by setting `OPENFST_NO_VENDOR=1`
   or `OPENFST_USE_PKG_CONFIG=1`. Probes the `openfst` package at version
   1.8.4 or newer.
4. **Vendored OpenFST 1.8.4** (the default, `vendored` feature): compiles
   the sources in `openfst-sys/vendor/openfst` with the `cc` crate at
   `-O2` (override with `OPENFST_OPT_LEVEL`). The core library and the
   FAR extension's `sttable` / `stlist` readers are built; the command-line
   tools and other extensions are not.

Every mode compiles with C++17. `NDEBUG` is defined unless Cargo's debug
assertions are on. `CXXSTDLIB` is honored by the `cc` crate.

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
  deleted when the `Fst` drops.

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
| `DEP_OPENFST_INCLUDE` | The OpenFST include directory (`<fst/fst.h>`). |
| `DEP_OPENFST_BRIDGE_INCLUDE` | The `bridge/` directory holding `bridge.h` (include it as `<bridge.h>`). |
| `DEP_OPENFST_ROOT` | The `openfst-sys` crate root, which contains `bridge/bridge.h`. |

A dependent must declare `openfst-sys` in its own `[dependencies]` for these
to be set.

## Thread safety

- `SortedFst` (an arc-sorted, immutable `ConstFst`) is `Send + Sync`. Load
  a grammar once, wrap it in `std::sync::Arc`, and compose against it from
  any number of threads.
- `Fst` (a `VectorFst`) is `Send` but not `Sync`: one thread at a time.
- `Far` is `Send + Sync`. Its reader cursor is behind a mutex.
- Lazy OpenFST objects (`ComposeFst`, `DeterminizeFst`) and iterators never
  cross the bridge. Every operation expands its result into an owned FST
  before returning.

The `concurrency` and `stress_concurrency` tests exercise these guarantees
and run under ThreadSanitizer in CI.

## Error handling

OpenFST does not throw. It logs to stderr, sets an error property on the
FST, and by default calls `exit(1)`. The bridge turns that into Rust errors,
with some process-wide caveats:

- **`FST_FLAGS_fst_error_fatal` is process-global.** The bridge clears it
  from a static initializer when the crate is linked and again in
  `openfst::initialize`, so OpenFST sets the error property instead of
  exiting. Every operation then checks the property and returns
  `Error::Operation`. Any other user of OpenFST in the same process sees the
  flag cleared too, and anything that sets it back to `true` makes every
  OpenFST error fatal again.
- **`FST_FLAGS_fst_read_mode` must stay at its default `"read"`.**
  `Far::from_bytes` deserializes entries through `std::istream` over an
  in-memory buffer. The `"map"` mode asks OpenFST to `mmap` the source and
  cannot work on a stream; leave the flag alone.
- **`CHECK` and `LOG(FATAL)` always exit.** OpenFST's `CHECK` macros and
  `LOG(FATAL)` call `exit(1)` unconditionally, in release builds as well as
  debug builds. Defining `NDEBUG` only disables `DCHECK` and `assert`.
  Conditions OpenFST guards with `CHECK` (internal invariants, not input
  validation) terminate the process and cannot be caught from Rust. The
  bridge validates state ids, arc indices, and mutability before calling
  into OpenFST so that ordinary misuse is an `Error`, not an exit.

## Minimum supported Rust version

Rust 1.80. Checked in CI.

## License

Apache License 2.0; see [LICENSE](LICENSE). The vendored OpenFST sources are
Copyright 2005-2024 Google LLC and New York University, also under the
Apache License 2.0; see [NOTICE](NOTICE).
