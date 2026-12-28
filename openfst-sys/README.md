# openfst-sys

Low-level [cxx](https://cxx.rs) bindings to [OpenFST](https://github.com/google-research/openfst)
1.8.5 and the build of the library itself. This crate is the FFI layer under
the [`openfst`](https://crates.io/crates/openfst) crate; use that one unless
you are writing C++ that must share FSTs with Rust.

Everything exported lives in the `openfst_rs` C++ namespace and is
instantiated for `fst::StdArc` (tropical weights). The Rust side re-exports
the cxx bridge module at the crate root: opaque handles (`FarReader`,
`FstHandle`, `NBestSearch`, `StdExpandedFst`, `StdVectorFst`), shared
structs (`Arc`, `Symbol`, `Bytes`, `PathSet`, `NBestOutcome`), and the
bridge functions. No function here is safe to call without the invariants
the `openfst` crate maintains; see `bridge/bridge.h` for each one's contract.

## Build modes

The build script chooses one of four modes, in this order:

| Mode | Selected by | What happens |
| --- | --- | --- |
| docs.rs | `DOCS_RS` is set | No C++ is compiled. The crate still type-checks and documents. |
| Installed prefix | `OPENFST_DIR=<prefix>` | Headers from `<prefix>/include`, libraries from `<prefix>/lib` (or `lib64`) of an installed OpenFST 1.8.5. Shared `fst` / `fstfar` unless `OPENFST_STATIC=1`, which links the static archives with `libfst.a` force-linked. |
| pkg-config | `OPENFST_USE_PKG_CONFIG=1`, `OPENFST_NO_VENDOR=1`, the `vendored` feature off, or the vendored sources missing | Probes the `openfst` package at 1.8.5 and links what it reports, adding `fstfar` if the package omits it. |
| Bundled (default) | The `vendored` feature (on by default) | Compiles the trimmed OpenFST 1.8.5 sources vendored under `vendor/openfst` with the `cc` crate: the core library, the FAR extension's `sttable` / `stlist` readers, and the FST type registrations (force-linked). |

In every mode the bridge targets OpenFST 1.8.5 and its translation unit
(`bridge/bridge.cc` plus the cxx-generated code for `src/ffi.rs`) is
compiled with C++17.

## Environment variables

| Variable | Effect |
| --- | --- |
| `DOCS_RS` | Skip the C++ build. |
| `OPENFST_DIR` | Use an installed OpenFST at this prefix. |
| `OPENFST_STATIC` | With `OPENFST_DIR`, `1` links `libfst.a` and `libfstfar.a`. |
| `OPENFST_NO_VENDOR` | `1` ignores the bundled sources and uses `pkg-config`. |
| `OPENFST_USE_PKG_CONFIG` | `1` uses `pkg-config`. |
| `OPENFST_OPT_LEVEL` | C++ optimization level for the bundled build and the bridge. Default: `3` when Cargo's opt-level is 3 (release and bench profiles), `2` otherwise. |
| `CXXSTDLIB` | C++ standard library to link, as understood by the `cc` crate. |

## Metadata for dependents

Because the manifest declares `links = "openfst"`, the build script's
`cargo:` keys reach the build scripts of crates that depend on `openfst-sys`
directly:

| Variable | Contents |
| --- | --- |
| `DEP_OPENFST_INCLUDE` | The OpenFST include directory (`<fst/fst.h>` resolves against it), or multiple directories joined with `std::env::join_paths` when `pkg-config` reports more than one (parse with `std::env::split_paths`; absent when `pkg-config` reports none). |
| `DEP_OPENFST_BRIDGE_INCLUDE` | The `bridge/` directory holding `bridge.h` (include it as `<bridge.h>`). |
| `DEP_OPENFST_ROOT` | The `openfst-sys` crate root, which contains `bridge/bridge.h`. |

Use them to compile C++ that calls `openfst_rs::fst_as_expanded_ptr`,
`openfst_rs::fst_as_vector_mut_ptr`, or `openfst_rs::fst_from_raw_vector`
against the same headers and the same OpenFST.

## License

Apache License 2.0. The bundled OpenFST sources are Copyright 2005-2026
Google LLC, under the same license; see `NOTICE`.
