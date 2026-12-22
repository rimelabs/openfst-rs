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
- FAR archive reading from a path (`sttable`, `stlist`, and single-`fst`
  archives) and from an in-memory `sttable` byte buffer.
- Composition, arc sorting, epsilon removal, pruning, projection, connection,
  shortest-path, path enumeration, and resumable n-best search over
  tropical-weight (`StdArc`) FSTs, bit-exact with OpenFST 1.8.4.
