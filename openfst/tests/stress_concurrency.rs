//! Stress tests for the `Send`/`Sync` claims under heavier and more varied
//! concurrent use than `tests/concurrency.rs`.
//!
//! Every expected value is computed on the main thread *before* the workers
//! are spawned, and the shared objects are kept alive on the main thread
//! until every worker has been joined, so that the only happens-before
//! edges the test relies on are thread spawn and join (which a C++-side
//! ThreadSanitizer run can see; Rust-side atomics it cannot).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use openfst::{
    compose, n_best, shortest_path, Far, Fst, FstView, LinearFst, NBestConfig, SortOrder,
    SortedFst, Weight,
};

mod common;

const THREADS: usize = 16;

type Analysis = (Vec<i32>, BTreeSet<(Vec<i32>, Vec<i32>, String)>);

/// One-best output labels and the n-best set of (input labels, output
/// labels, weight). Equal-weight tie *order* is not portable, so the n-best
/// is compared as a set.
fn analyze(grammar: &SortedFst, sentence: &[u8], config: &NBestConfig) -> Analysis {
    let input = LinearFst::from_bytes(sentence).unwrap().to_fst();
    let mut lattice = compose(&input, grammar).unwrap();
    lattice.rm_epsilon().unwrap();
    let best = shortest_path(&lattice).unwrap();
    let paths = n_best(&lattice, config).unwrap();
    (
        best.output_labels().collect(),
        paths
            .iter()
            .map(|path| {
                (
                    path.input_labels().collect(),
                    path.output_labels().collect(),
                    path.weight().to_string(),
                )
            })
            .collect(),
    )
}

/// Reads of the shared FST that are not compositions: property queries
/// (which may write cached bits), arc iteration, symbol-table snapshots,
/// copies, and re-freezing into a new `SortedFst`.
fn read_everything(grammar: &SortedFst) -> (u64, usize, usize, bool) {
    let properties = grammar.properties();
    let arcs_from_start = grammar.arcs(grammar.start()).unwrap().count();
    let total = grammar.num_arcs_total();
    let has_symbols = grammar.output_symbols().unwrap().is_some();
    let copy: Fst = grammar.to_fst().unwrap();
    assert_eq!(copy.num_states(), grammar.num_states());
    let refrozen = grammar.to_sorted(SortOrder::InputLabel).unwrap();
    assert_eq!(refrozen.num_states(), grammar.num_states());
    (properties.bits(), arcs_from_start, total, has_symbols)
}

fn stress(grammar: Arc<SortedFst>, sentences: Vec<Vec<u8>>, config: NBestConfig, rounds: usize) {
    let expected: Vec<Analysis> = sentences
        .iter()
        .map(|sentence| analyze(&grammar, sentence, &config))
        .collect();
    let expected_reads = read_everything(&grammar);

    let workers: Vec<_> = (0..THREADS)
        .map(|thread_index| {
            let grammar = Arc::clone(&grammar);
            let sentences = sentences.clone();
            let expected = expected.clone();
            thread::spawn(move || {
                for round in 0..rounds {
                    let index = (thread_index * 7 + round) % sentences.len();
                    // Half the threads interleave non-composition reads.
                    if thread_index % 2 == 1 {
                        assert_eq!(read_everything(&grammar), expected_reads);
                    }
                    let actual = analyze(&grammar, &sentences[index], &config);
                    assert_eq!(
                        actual, expected[index],
                        "thread {thread_index} round {round} sentence {index}"
                    );
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    // `grammar` (the main thread's clone) is dropped here, after every join.
    drop(grammar);
}

#[test]
fn toy_grammar_sixteen_threads_mixed_reads() {
    let far = Far::open(common::testdata("toy_classify.far")).unwrap();
    let grammar = Arc::new(
        far.get("TOKENIZE_AND_CLASSIFY")
            .unwrap()
            .into_sorted(SortOrder::InputLabel)
            .unwrap(),
    );
    let sentences: Vec<Vec<u8>> = [
        &b"I have 42 apples"[..],
        b"7 apples",
        b"apples and 100 pears and 3 plums and 99 kiwis",
        b"1 2 3 4 5 6 7 8 9",
        b"x",
    ]
    .iter()
    .map(|sentence| sentence.to_vec())
    .collect();
    stress(grammar, sentences, NBestConfig::new(8), 200);
}

fn english_far_directory() -> Option<PathBuf> {
    std::env::var_os("OPENFST_RS_TEST_FAR_DIR").map(PathBuf::from)
}

#[test]
#[ignore = "requires OPENFST_RS_TEST_FAR_DIR"]
fn english_grammar_sixteen_threads_mixed_reads() {
    let Some(directory) = english_far_directory() else {
        eprintln!("OPENFST_RS_TEST_FAR_DIR not set; skipping");
        return;
    };
    let far = Far::open(directory.join("tokenize_and_classify.far")).unwrap();
    let grammar = Arc::new(
        far.get("TOKENIZE_AND_CLASSIFY")
            .unwrap()
            .into_sorted(SortOrder::InputLabel)
            .unwrap(),
    );
    let sentences: Vec<Vec<u8>> = [
        &b"The meeting is at 4:30 on May 12, 2024 and costs $4.20."[..],
        b"Call 555-0147 now.",
        b"Flight 482 is delayed.",
        b"Brunch on 4/20.",
    ]
    .iter()
    .map(|sentence| sentence.to_vec())
    .collect();
    let config = NBestConfig::new(8).with_prune_threshold(Weight::new(210.0));
    stress(grammar, sentences, config, 12);
}

#[test]
fn far_shared_across_threads() {
    let far = Arc::new(Far::open(common::testdata("toy_classify.far")).unwrap());
    let expected_names = far.entry_names().unwrap();
    let expected_states = far.get("TOKENIZE_AND_CLASSIFY").unwrap().num_states();
    let workers: Vec<_> = (0..THREADS)
        .map(|thread_index| {
            let far = Arc::clone(&far);
            let expected_names = expected_names.clone();
            thread::spawn(move || {
                for round in 0..100 {
                    match (thread_index + round) % 5 {
                        0 => assert_eq!(far.entry_names().unwrap(), expected_names),
                        1 => assert!(far.contains("TOKENIZE_AND_CLASSIFY")),
                        2 => assert!(!far.contains("MISSING")),
                        3 => assert_eq!(far.far_type().unwrap(), "sttable"),
                        _ => assert_eq!(
                            far.get("TOKENIZE_AND_CLASSIFY").unwrap().num_states(),
                            expected_states
                        ),
                    }
                    assert!(matches!(
                        far.get("MISSING"),
                        Err(openfst::Error::EntryNotFound { .. })
                    ));
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    drop(far);
}

#[test]
fn mutable_fst_moves_between_threads() {
    // `Fst: Send`: build on one thread, mutate on another, read on a third.
    let mut fst = Fst::new();
    let start = fst.add_state();
    fst.set_start(start).unwrap();
    let fst = thread::spawn(move || {
        let mut fst = fst;
        let end = fst.add_state();
        fst.set_final(end, Weight::ONE).unwrap();
        fst.add_arc(0, openfst::Arc::new(1, 2, Weight::new(0.5), end))
            .unwrap();
        fst
    })
    .join()
    .unwrap();
    let count = thread::spawn(move || fst.num_arcs_total()).join().unwrap();
    assert_eq!(count, 1);
}
