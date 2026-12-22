//! Eight threads composing against one shared grammar must produce the
//! same results as one thread. Run under ThreadSanitizer this test is also
//! the race check for `SortedFst: Sync`; see the README.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::thread;

use openfst::{
    compose, n_best, shortest_path, Far, FstView, LinearFst, NBestConfig, SortOrder, SortedFst,
};

const THREADS: usize = 8;
const ROUNDS: usize = 40;

mod common;

fn grammar() -> SortedFst {
    Far::open(common::testdata("toy_classify.far"))
        .unwrap()
        .get("TOKENIZE_AND_CLASSIFY")
        .unwrap()
        .into_sorted(SortOrder::InputLabel)
        .unwrap()
}

fn analyze(grammar: &SortedFst, sentence: &[u8]) -> (Vec<i32>, BTreeSet<(Vec<i32>, String)>) {
    let input = LinearFst::from_bytes(sentence).unwrap().to_fst();
    let mut lattice = compose(&input, grammar).unwrap();
    lattice.rm_epsilon().unwrap();
    let best = shortest_path(&lattice).unwrap();
    let paths = n_best(&lattice, &NBestConfig::new(8)).unwrap();
    (
        best.output_labels().collect(),
        paths
            .iter()
            .map(|path| (path.output_labels().collect(), path.weight().to_string()))
            .collect(),
    )
}

#[test]
fn shared_grammar_across_threads() {
    let grammar = Arc::new(grammar());
    let sentences: Vec<&[u8]> = vec![
        b"I have 42 apples",
        b"7 apples",
        b"apples and 100 pears",
        b"a b c 1 2 3",
        b"I have 42 apples and 7 pears and 100 plums",
        b"x",
        b"42",
        b"one two three four five six seven",
    ];
    let expected: Vec<_> = sentences
        .iter()
        .map(|sentence| analyze(&grammar, sentence))
        .collect();
    let states = grammar.num_states();

    let workers: Vec<_> = (0..THREADS)
        .map(|thread_index| {
            let grammar = Arc::clone(&grammar);
            let sentences = sentences.clone();
            let expected = expected.clone();
            thread::spawn(move || {
                for round in 0..ROUNDS {
                    let index = (thread_index + round) % sentences.len();
                    let actual = analyze(&grammar, sentences[index]);
                    assert_eq!(
                        actual, expected[index],
                        "thread {thread_index} round {round} sentence {index}"
                    );
                }
                // Reads of the shared FST itself are also fine.
                assert_eq!(grammar.num_states(), states);
                assert!(grammar.output_symbols().unwrap().is_some());
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
}
