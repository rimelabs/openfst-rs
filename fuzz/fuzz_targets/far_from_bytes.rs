//! Feeds arbitrary bytes to `Far::from_bytes` and, when they index as an
//! archive, reads everything the archive offers. Any panic, abort, hang or
//! sanitizer report is a bug: the bridge bounds-checks every count in the
//! serialized layouts before OpenFST sizes anything, so corrupt input must
//! come back as an `Error`.
//!
//! Run with `cargo +nightly fuzz run far_from_bytes` from the repository
//! root; seed `fuzz/corpus/far_from_bytes/` with `openfst/testdata/*.far`.

#![no_main]

use libfuzzer_sys::fuzz_target;
use openfst::{Far, FstView, SortOrder};

fuzz_target!(|data: &[u8]| {
    let Ok(far) = Far::from_bytes(data) else {
        return;
    };
    let _ = far.far_type();
    let _ = far.arc_type();
    let _ = far.contains("TOKENIZE_AND_CLASSIFY");
    // Streaming is the only way through an `stlist`, and a second path
    // through an `sttable`; an error ends it, so this always terminates.
    for entry in far.iter() {
        let Ok((_, fst)) = entry else {
            break;
        };
        let _ = fst.properties();
        let _ = fst.num_arcs_total();
        let _ = fst.input_symbols();
        let _ = fst.output_symbols();
        if let Some(start) = fst.start() {
            let _ = fst.arcs(start);
        }
    }
    let Ok(names) = far.entry_names() else {
        return;
    };
    for name in &names {
        let _ = far.contains(name);
        if let Ok(fst) = far.get(name) {
            let _ = fst.properties();
            let _ = fst.num_arcs_total();
            let _ = fst.input_symbols();
            let _ = fst.output_symbols();
            if let Some(start) = fst.start() {
                let _ = fst.arcs(start);
            }
        }
        let _ = far.get_sorted(name, SortOrder::InputLabel);
    }
});
