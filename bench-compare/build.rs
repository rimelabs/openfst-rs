//! Compiles `cpp/raw_bench.cc`, the direct OpenFST C++ counterparts of the
//! benchmarked operations, against the same OpenFST headers `openfst-sys`
//! built (or linked) through `DEP_OPENFST_INCLUDE`. The OpenFST library
//! itself is already linked by `openfst-sys`; this object only adds the
//! `extern "C"` entry points `src/cpp.rs` declares.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=cpp/raw_bench.cc");
    for variable in ["OPENFST_OPT_LEVEL", "OPT_LEVEL", "DOCS_RS", "CXXSTDLIB"] {
        println!("cargo:rerun-if-env-changed={variable}");
    }

    // Rustdoc never links, and `openfst-sys` compiles nothing under docs.rs.
    if env::var_os("DOCS_RS").is_some() {
        return;
    }

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .opt_level(opt_level())
        .define("NDEBUG", None)
        .warnings(false)
        .flag_if_supported("-Wno-sign-compare")
        .flag_if_supported("-Wno-unused-parameter")
        .file("cpp/raw_bench.cc");
    // Absent only when pkg-config reported no include path, in which case
    // the headers are on the compiler's default search path.
    if let Some(includes) = env::var_os("DEP_OPENFST_INCLUDE") {
        for include in env::split_paths(&includes) {
            if !include.as_os_str().is_empty() {
                build.include(include);
            }
        }
    }
    build.compile("openfst_raw_bench");
}

/// The same choice `openfst-sys` makes: `OPENFST_OPT_LEVEL` when set,
/// otherwise `3` when Cargo's `OPT_LEVEL` is `3` (release and bench
/// profiles) and `2` otherwise, so the raw C++ and the library behind the
/// bindings are always compiled alike.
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
