//! Build script: generates the cxx bridge and obtains OpenFST.
//!
//! Four modes, checked in this order:
//!
//! * `DOCS_RS` set: emit the metadata keys and compile nothing. Rustdoc
//!   never links, so the C++ side is not needed.
//! * `OPENFST_DIR=<prefix>`: link an installed OpenFST 1.8.5 (`<prefix>/include`
//!   and `<prefix>/lib` or `<prefix>/lib64`, the autotools layout).
//!   `OPENFST_STATIC=1` links `libfst.a` / `libfstfar.a`; the default links
//!   the shared libraries.
//! * `pkg-config`: when `OPENFST_USE_PKG_CONFIG=1`, `OPENFST_NO_VENDOR=1`,
//!   the `vendored` feature is off, or the vendored sources are missing.
//!   Probes the `openfst` package at version 1.8.5.
//! * Vendored (default): compile the trimmed OpenFST 1.8.5 sources under
//!   `vendor/openfst` with the `cc` crate.
//!
//! In every compiling mode the bridge translation unit (`bridge/bridge.cc`
//! plus the cxx-generated code for `src/ffi.rs`) is built with the same
//! flags as OpenFST itself.
//!
//! Metadata for dependents (`links = "openfst"`): `cargo:include` (the
//! OpenFST include directory, or multiple directories joined with
//! `std::env::join_paths` when `pkg-config` reports more than one),
//! `cargo:bridge_include` (the `bridge/` directory holding `bridge.h`), and
//! `cargo:root` (this crate's root, which contains `bridge/bridge.h`).

use std::env;
use std::path::{Path, PathBuf};

/// The OpenFST core library and the FAR extension's archive readers,
/// relative to `vendor/openfst`.
const OPENFST_CORE_SOURCES: &[&str] = &[
    "src/lib/compat.cc",
    "src/lib/encode.cc",
    "src/lib/flags.cc",
    "src/lib/fst.cc",
    "src/lib/mapped-file.cc",
    "src/lib/properties.cc",
    "src/lib/symbol-table-ops.cc",
    "src/lib/symbol-table.cc",
    "src/lib/util.cc",
    "src/lib/weight.cc",
    "src/extensions/far/stlist.cc",
    "src/extensions/far/sttable.cc",
];

/// `fst-types.cc` only contains static registrations of the on-disk FST
/// types (`vector`, `const`, `compact*`, `edit`); nothing references its
/// symbols, so it has to be force-linked (`+whole-archive`) or the FAR reader
/// cannot deserialize anything.
const OPENFST_REGISTRATION_SOURCE: &str = "src/lib/fst-types.cc";

fn main() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let vendored = manifest_dir.join("vendor/openfst");
    let vendored_include = vendored.join("src/include");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/ffi.rs");
    println!("cargo:rerun-if-changed=bridge/bridge.h");
    println!("cargo:rerun-if-changed=bridge/bridge.cc");
    for variable in [
        "OPENFST_DIR",
        "OPENFST_STATIC",
        "OPENFST_NO_VENDOR",
        "OPENFST_USE_PKG_CONFIG",
        "OPENFST_OPT_LEVEL",
        "OPT_LEVEL",
        "CXXSTDLIB",
        "DOCS_RS",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
    }

    // Metadata that does not depend on the mode.
    println!(
        "cargo:bridge_include={}",
        manifest_dir.join("bridge").display()
    );
    println!("cargo:root={}", manifest_dir.display());

    if env::var_os("DOCS_RS").is_some() {
        println!("cargo:include={}", vendored_include.display());
        return;
    }

    if let Some(prefix) = env::var_os("OPENFST_DIR").map(PathBuf::from) {
        build_with_prefix(&manifest_dir, &prefix);
        return;
    }

    let use_pkg_config = env_flag("OPENFST_USE_PKG_CONFIG")
        || env_flag("OPENFST_NO_VENDOR")
        || cfg!(not(feature = "vendored"))
        // A checkout without the vendored sources (for example a trimmed
        // tarball) falls back to pkg-config rather than failing on the first
        // header.
        || !vendored_include.join("fst/fst.h").exists();
    if use_pkg_config {
        build_with_pkg_config(&manifest_dir);
        return;
    }

    build_vendored(&manifest_dir, &vendored, &vendored_include);
}

/// Whether an environment variable is set to `1`.
fn env_flag(name: &str) -> bool {
    env::var(name).map(|value| value == "1").unwrap_or(false)
}

/// The bridge translation unit: cxx-generated code plus `bridge/bridge.cc`.
/// `include_prefix = ""` makes `include!("bridge/bridge.h")` and the
/// generated `src/ffi.rs.h` resolve relative to the crate root.
fn bridge_build(manifest_dir: &Path, include_dirs: &[PathBuf]) -> cc::Build {
    cxx_build::CFG.include_prefix = "";
    let mut bridge = cxx_build::bridge("src/ffi.rs");
    configure(&mut bridge, include_dirs);
    bridge.include(manifest_dir);
    bridge.file("bridge/bridge.cc");
    bridge
}

/// Link an installed OpenFST at `prefix`.
fn build_with_prefix(manifest_dir: &Path, prefix: &Path) {
    let include_dir = prefix.join("include");
    let lib_dir = {
        let lib = prefix.join("lib");
        if lib.exists() {
            lib
        } else {
            prefix.join("lib64")
        }
    };
    println!("cargo:include={}", include_dir.display());

    bridge_build(manifest_dir, &[include_dir]).compile("openfst_bridge");

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    if env_flag("OPENFST_STATIC") {
        // Static archives: force-link libfst so the FST type registrations
        // (fst-types.cc) are kept.
        println!("cargo:rustc-link-lib=static=fstfar");
        println!("cargo:rustc-link-lib=static:+whole-archive=fst");
    } else {
        println!("cargo:rustc-link-lib=dylib=fstfar");
        println!("cargo:rustc-link-lib=dylib=fst");
    }
}

/// Resolve OpenFST through `pkg-config`.
fn build_with_pkg_config(manifest_dir: &Path) {
    // Probe without emitting link flags: `openfst_bridge` must precede
    // `fstfar` and `fst` on the linker command line, because single-pass
    // linkers only resolve a static archive's symbols for references seen
    // before it. The link metadata is emitted after the bridge is compiled.
    let library = pkg_config::Config::new()
        .atleast_version("1.8.5")
        .cargo_metadata(false)
        .probe("openfst")
        .unwrap_or_else(|error| {
            panic!(
                "openfst-sys: cannot find OpenFST 1.8.5 through pkg-config \
                 ({error}). Enable the `vendored` feature, set OPENFST_DIR to an \
                 installation prefix, or install OpenFST 1.8.5's pkg-config file."
            )
        });
    match library.include_paths.as_slice() {
        [] => {}
        [single] => println!("cargo:include={}", single.display()),
        paths => match env::join_paths(paths) {
            Ok(joined) => match joined.to_str() {
                Some(text) => println!("cargo:include={text}"),
                None => {
                    println!(
                        "cargo:warning=openfst-sys: pkg-config include paths {paths:?} \
                         are not valid UTF-8; exporting only the first path in DEP_OPENFST_INCLUDE"
                    );
                    println!("cargo:include={}", paths[0].display());
                }
            },
            Err(error) => {
                println!(
                    "cargo:warning=openfst-sys: cannot join pkg-config include paths \
                     {paths:?} ({error}); exporting only the first path in DEP_OPENFST_INCLUDE"
                );
                println!("cargo:include={}", paths[0].display());
            }
        },
    }

    bridge_build(manifest_dir, &library.include_paths).compile("openfst_bridge");

    // The FAR reader lives in its own library, which some packages list
    // separately and some not at all.
    let has_far = library.libs.iter().any(|lib| lib == "fstfar");
    if !has_far
        && pkg_config::Config::new()
            .atleast_version("1.8.5")
            .probe("openfstfar")
            .is_err()
    {
        println!("cargo:rustc-link-lib=fstfar");
    }

    // Now emit openfst's own link metadata, so the final order is
    // `openfst_bridge -> fstfar -> fst`.
    pkg_config::Config::new()
        .atleast_version("1.8.5")
        .cargo_metadata(true)
        .probe("openfst")
        .expect("openfst-sys: openfst pkg-config probe succeeded above");
}

/// Compile the trimmed OpenFST 1.8.5 sources under `vendor/openfst`.
fn build_vendored(manifest_dir: &Path, vendored: &Path, include_dir: &Path) {
    // Cargo walks directories: the template library lives in the headers.
    println!("cargo:rerun-if-changed={}", include_dir.display());
    println!("cargo:include={}", include_dir.display());

    // The registration objects, force-linked (see the constant's doc).
    // `fst-types.cc` references symbols defined in `openfst_bridge`, so with
    // single-pass static archive resolution `openfst_registration` must come
    // before `openfst_bridge` on the linker command line: emit its link
    // metadata first.
    let mut registration = cc::Build::new();
    configure(&mut registration, &[include_dir.to_path_buf()]);
    registration.cargo_metadata(false);
    let path = vendored.join(OPENFST_REGISTRATION_SOURCE);
    println!("cargo:rerun-if-changed={}", path.display());
    registration.file(path);
    registration.compile("openfst_registration");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static:+whole-archive=openfst_registration");

    let mut bridge = bridge_build(manifest_dir, &[include_dir.to_path_buf()]);
    for source in OPENFST_CORE_SOURCES {
        let path = vendored.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        bridge.file(path);
    }
    bridge.compile("openfst_bridge");
}

/// Compiler settings shared by every C++ object.
fn configure(build: &mut cc::Build, include_dirs: &[PathBuf]) {
    build
        .cpp(true)
        .std("c++17")
        .opt_level(opt_level())
        .warnings(false)
        .flag_if_supported("-Wno-sign-compare")
        .flag_if_supported("-Wno-unused-parameter");
    for include in include_dirs {
        build.include(include);
    }
    // OpenFST's internal `assert`/`DCHECK`s abort the process and no flag
    // turns them into an error; they are only live when Cargo's debug
    // assertions are on.
    if env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_none() {
        build.define("NDEBUG", None);
    }
}

/// The C++ optimization level: `OPENFST_OPT_LEVEL` when set; otherwise `3`
/// when Cargo's own `OPT_LEVEL` is `3` (release and bench profiles), so the
/// library is as fast as a plain `-O3` OpenFST build, and `2` for every other
/// profile. OpenFST at -O0 is roughly 8x slower, so even debug profiles keep
/// the library optimized, at the level that compiles fastest.
fn opt_level() -> u32 {
    if let Some(level) = env::var("OPENFST_OPT_LEVEL")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return level;
    }
    match env::var("OPT_LEVEL").as_deref() {
        Ok("3") => 3,
        _ => 2,
    }
}
