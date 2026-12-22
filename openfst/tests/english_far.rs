//! Integration test on a real text-normalization grammar pair
//! (`tokenize_and_classify.far` with entry `TOKENIZE_AND_CLASSIFY`,
//! `verbalize.far` with entry `ALL`). Ignored by default; run it with
//! `cargo test -- --ignored` and the environment variable
//! `OPENFST_RS_TEST_FAR_DIR` pointing at the directory holding both files.
//! Also prints timings.

use std::path::PathBuf;
use std::time::Instant;

use openfst::{
    compose, n_best, shortest_path, Far, FstView, Label, LinearFst, NBestOptions, SortOrder,
    SymbolTable, Weight,
};

const SENTENCE: &[u8] = b"The meeting is at 4:30 on May 12, 2024 and costs $4.20.";

fn far_directory() -> Option<PathBuf> {
    let directory = PathBuf::from(std::env::var_os("OPENFST_RS_TEST_FAR_DIR")?);
    let classify = directory.join("tokenize_and_classify.far");
    if classify.is_file() {
        Some(directory)
    } else {
        eprintln!("skipping: {} does not exist", classify.display());
        None
    }
}

/// Renders labels as text: a label in `1..=255` is that byte, any other is
/// its name in `table` (or its number) in square brackets.
fn render(labels: impl IntoIterator<Item = Label>, table: &SymbolTable) -> String {
    let mut out = Vec::new();
    for label in labels {
        match label.as_byte() {
            Some(byte) if byte != 0 => out.push(byte),
            _ => {
                out.push(b'[');
                match table.name(label) {
                    Some(name) => out.extend_from_slice(name.as_bytes()),
                    None => out.extend_from_slice(label.to_string().as_bytes()),
                }
                out.push(b']');
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
#[ignore = "requires OPENFST_RS_TEST_FAR_DIR"]
fn classify_and_verbalize_english() {
    let Some(directory) = far_directory() else {
        eprintln!(
            "skipping english_far: set OPENFST_RS_TEST_FAR_DIR to a directory with \
             tokenize_and_classify.far and verbalize.far"
        );
        return;
    };

    let started = Instant::now();
    let far = Far::open(directory.join("tokenize_and_classify.far")).unwrap();
    let grammar = far.get("TOKENIZE_AND_CLASSIFY").unwrap();
    let opened = started.elapsed();
    let states = grammar.num_states();
    let grammar = grammar.into_sorted(SortOrder::InputLabel).unwrap();
    let loaded = started.elapsed();
    eprintln!(
        "classifier: {} {} states; open+get {:.1} ms, sort+const {:.1} ms, load total {:.1} ms",
        far.far_type(),
        states,
        opened.as_secs_f64() * 1e3,
        (loaded - opened).as_secs_f64() * 1e3,
        loaded.as_secs_f64() * 1e3
    );
    let table = grammar.output_symbols().unwrap();
    eprintln!(
        "classifier output symbols: {}",
        table
            .as_ref()
            .map(|table| table.len().to_string())
            .unwrap_or_else(|| "none".to_owned())
    );

    let input = LinearFst::from_bytes(SENTENCE).unwrap().to_fst().unwrap();
    let mut compose_times = Vec::new();
    let mut lattice = None;
    for _ in 0..5 {
        let started = Instant::now();
        let mut composed = compose(&input, &grammar).unwrap();
        composed.rm_epsilon().unwrap();
        compose_times.push(started.elapsed().as_secs_f64() * 1e3);
        lattice = Some(composed);
    }
    let lattice = lattice.unwrap();
    eprintln!(
        "compose + rmepsilon ({} bytes): {:?} ms; lattice {} states",
        SENTENCE.len(),
        compose_times
            .iter()
            .map(|ms| format!("{ms:.1}"))
            .collect::<Vec<_>>(),
        lattice.num_states()
    );

    let started = Instant::now();
    let best = shortest_path(&lattice)
        .unwrap()
        .expect("the classifier accepts the sentence");
    let best_time = started.elapsed();
    eprintln!(
        "one-best: {:.2} ms, {} arcs, weight {}",
        best_time.as_secs_f64() * 1e3,
        best.len(),
        best.weight()
    );
    assert_eq!(
        best.input_labels()
            .filter_map(Label::as_byte)
            .collect::<Vec<_>>(),
        SENTENCE,
        "the best path consumes exactly the sentence"
    );
    assert!(best.weight().is_finite());

    let options = NBestOptions::new().with_prune_threshold(Weight::new(210.0));
    let mut n_best_times = Vec::new();
    let mut paths = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        paths = n_best(&lattice, 8, &options).unwrap();
        n_best_times.push(started.elapsed().as_secs_f64() * 1e3);
    }
    eprintln!(
        "encoded 8-best: {:?} ms; {} paths, {} arcs total",
        n_best_times
            .iter()
            .map(|ms| format!("{ms:.2}"))
            .collect::<Vec<_>>(),
        paths.len(),
        paths.iter().map(openfst::Path::len).sum::<usize>()
    );
    assert!(!paths.is_empty());
    assert!(paths.len() <= 8);
    // The first n-best path has the one-best's weight. It need not be the
    // same path: grammars often have equal-weight alternatives (here,
    // inter-token spacing), and ShortestPath(1) and the determinized n-best
    // break such ties differently.
    assert!(
        paths[0].weight().approx_eq(best.weight(), 1e-3),
        "first n-best weight {} vs one-best {}",
        paths[0].weight(),
        best.weight()
    );
    eprintln!(
        "first n-best path {} the one-best path",
        if paths[0].output_labels().eq(best.output_labels()) {
            "equals"
        } else {
            "differs from (equal weight)"
        }
    );
    // Nothing below depends on the order among equal-weight paths or on arc
    // counts, which differ between C++ standard libraries.
    let mut previous = Weight::ONE;
    let mut sequences = std::collections::HashSet::new();
    for path in &paths {
        assert_eq!(
            path.input_labels()
                .filter_map(Label::as_byte)
                .collect::<Vec<_>>(),
            SENTENCE,
            "every n-best path consumes exactly the sentence"
        );
        assert!(
            path.weight().value() >= previous.value() - 1e-3,
            "paths come best first"
        );
        previous = path.weight();
        let sequence: Vec<(Label, Label)> = path.iter().map(|tr| (tr.ilabel, tr.olabel)).collect();
        assert!(sequences.insert(sequence), "n-best paths are distinct");
    }
    if let Some(table) = &table {
        eprintln!("best output: {}", render(best.output_labels(), table));
    }

    // The same archive from memory, as a decrypted-in-memory package would
    // hand it over.
    let started = Instant::now();
    let bytes = std::fs::read(directory.join("tokenize_and_classify.far")).unwrap();
    let from_bytes = Far::from_bytes(&bytes).unwrap();
    let in_memory = from_bytes.get("TOKENIZE_AND_CLASSIFY").unwrap();
    eprintln!(
        "classifier from {} bytes in memory: {} states, open+get {:.1} ms",
        bytes.len(),
        in_memory.num_states(),
        started.elapsed().as_secs_f64() * 1e3
    );
    assert_eq!(in_memory.num_states(), grammar.num_states());
    assert_eq!(
        from_bytes.entry_names().unwrap(),
        far.entry_names().unwrap()
    );

    let verbalize_path = directory.join("verbalize.far");
    if verbalize_path.is_file() {
        let started = Instant::now();
        let far = Far::open(&verbalize_path).unwrap();
        let verbalizer = far.get("ALL").unwrap();
        let states = verbalizer.num_states();
        let verbalizer = verbalizer.into_sorted(SortOrder::InputLabel).unwrap();
        eprintln!(
            "verbalizer: entries {:?}, ALL {} states, load {:.1} ms, input symbols {}",
            far.entry_names().unwrap(),
            states,
            started.elapsed().as_secs_f64() * 1e3,
            verbalizer
                .input_symbols()
                .unwrap()
                .map(|table| table.len().to_string())
                .unwrap_or_else(|| "none".to_owned())
        );
    }
}
