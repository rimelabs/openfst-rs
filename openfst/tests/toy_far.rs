//! Golden tests on the checked-in test FARs (`testdata/make_toy_far.py`):
//! grammars whose labels above 255 are named in a symbol table stored in
//! the archive. Expected values were produced with pynini 2.1.7.

use std::collections::BTreeSet;

use openfst::{
    compose, n_best, shortest_path, ArcType, Error, Far, FarType, FstView, Label, LinearFst,
    NBestOptions, Piece, SortOrder, SymbolTable, Weight,
};

mod common;

use common::testdata;

const OPEN_QUANTITY: i32 = 0x1F_0000;
const OPEN_TEXT: i32 = 0x1F_0001;
const CLOSE: i32 = 0x1F_1000;
const FIELD_INTEGER: i32 = 0x1F_2000;
const FIELD_WORDS: i32 = 0x1F_2001;
const VERSION: i32 = 0x1F_FFFF;

fn label(raw: i32) -> Label {
    Label::from_raw(raw).expect("a non-negative label")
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
    String::from_utf8(out).unwrap()
}

#[test]
#[cfg(unix)]
fn opens_a_path_that_is_not_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let directory = tempfile::TempDir::new().unwrap();
    let name = OsStr::from_bytes(b"toy\xff.far");
    let path = directory.path().join(name);
    if let Err(error) = std::fs::copy(testdata("toy_classify.far"), &path) {
        // Filesystems that enforce UTF-8 names (such as APFS on macOS) reject
        // invalid byte sequences with EILSEQ (92 on macOS).
        if cfg!(target_os = "macos") && error.raw_os_error() == Some(92) {
            return;
        }
        panic!("copying fixture to non-UTF-8 path failed: {error}");
    }
    let far = Far::open(&path).unwrap();
    assert_eq!(
        far.entry_names().unwrap(),
        vec!["TOKENIZE_AND_CLASSIFY".to_owned()]
    );
    // The path is kept as the OS bytes it was given.
    let reported = far.path().expect("opened from a path");
    assert_eq!(reported.file_name(), Some(name));
    assert!(reported.to_string_lossy().ends_with("toy\u{fffd}.far"));
}

#[test]
#[cfg(unix)]
fn non_utf8_path_preserves_os_bytes_in_open_error() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let directory = tempfile::TempDir::new().unwrap();
    let name = OsStr::from_bytes(b"missing\xff.far");
    let path = directory.path().join(name);
    match Far::open(&path) {
        Err(Error::Open {
            path: Some(reported),
            ..
        }) => {
            assert_eq!(reported.file_name(), Some(name));
        }
        other => panic!("expected an open error carrying the raw OS path, got {other:?}"),
    }
}

#[test]
fn archive_metadata_and_symbol_table() {
    let far = Far::open(testdata("toy_classify.far")).unwrap();
    assert_eq!(far.far_type(), FarType::StTable);
    assert_eq!(far.arc_type(), ArcType::Standard);
    assert_eq!(far.far_type().to_string(), "sttable");
    assert_eq!(far.arc_type().to_string(), "standard");
    assert_eq!(
        far.entry_names().unwrap(),
        vec!["TOKENIZE_AND_CLASSIFY".to_owned()]
    );
    assert!(far.contains("TOKENIZE_AND_CLASSIFY").unwrap());
    assert!(!far.contains("ALL").unwrap());
    assert!(matches!(
        far.get("ALL"),
        Err(Error::EntryNotFound { key }) if key == "ALL"
    ));
    assert!(far
        .path()
        .expect("opened from a path")
        .ends_with("toy_classify.far"));

    let grammar = far.get("TOKENIZE_AND_CLASSIFY").unwrap();
    assert_eq!(grammar.type_name().unwrap(), "vector");
    assert!(!grammar.is_empty());
    assert!(grammar.start().is_some());
    assert!(grammar.input_symbols().unwrap().is_none());
    let table = grammar.output_symbols().unwrap().expect("output symbols");
    assert_eq!(table.len(), 256 + 6);
    assert_eq!(table.label("OPEN(Quantity)"), Some(label(OPEN_QUANTITY)));
    assert_eq!(table.label("OPEN(Text)"), Some(label(OPEN_TEXT)));
    assert_eq!(table.label("CLOSE"), Some(label(CLOSE)));
    assert_eq!(table.label("FIELD(integer)"), Some(label(FIELD_INTEGER)));
    assert_eq!(table.label("FIELD(words)"), Some(label(FIELD_WORDS)));
    assert_eq!(table.name(label(VERSION)), Some("#toy=1"));
    assert_eq!(table.name(Label::EPSILON), Some("<epsilon>"));
    assert_eq!(table.name(b'a'.into()), Some("0x61"));
    assert_eq!(table.label("missing"), None);
}

#[test]
fn classify_best_path_and_n_best() {
    let far = Far::open(testdata("toy_classify.far")).unwrap();
    let grammar = far
        .get_sorted("TOKENIZE_AND_CLASSIFY", SortOrder::InputLabel)
        .unwrap();
    let table = grammar.output_symbols().unwrap().unwrap();

    let sentence = b"I have 42 apples";
    let input = LinearFst::from_bytes(sentence).unwrap().to_fst().unwrap();
    let mut lattice = compose(&input, &grammar).unwrap();
    lattice.rm_epsilon().unwrap();
    assert!(!lattice.is_empty());

    let best = shortest_path(&lattice)
        .unwrap()
        .expect("the grammar accepts the sentence");
    assert_eq!(
        render(best.output_labels(), &table),
        "[OPEN(Text)][FIELD(words)]I[CLOSE] [OPEN(Text)][FIELD(words)]have[CLOSE] \
         [OPEN(Quantity)][FIELD(integer)]42[CLOSE] \
         [OPEN(Text)][FIELD(words)]apples[CLOSE]"
    );
    assert_eq!(best.weight(), Weight::new(10.0));
    assert_eq!(
        best.input_labels()
            .filter_map(Label::as_byte)
            .collect::<Vec<_>>(),
        sentence
    );

    let paths = n_best(&lattice, 8, &NBestOptions::new()).unwrap();
    // Compared as a set: the order among equal-weight paths is not portable
    // across C++ standard libraries.
    let analyses: BTreeSet<(String, String)> = paths
        .iter()
        .map(|path| {
            (
                render(path.output_labels(), &table),
                path.weight().to_string(),
            )
        })
        .collect();
    let expected: BTreeSet<(String, String)> = [
        (
            "[OPEN(Text)][FIELD(words)]I[CLOSE] [OPEN(Text)][FIELD(words)]have[CLOSE] \
             [OPEN(Quantity)][FIELD(integer)]42[CLOSE] \
             [OPEN(Text)][FIELD(words)]apples[CLOSE]",
            "10",
        ),
        (
            "[OPEN(Text)][FIELD(words)]I[CLOSE] [OPEN(Text)][FIELD(words)]have[CLOSE] \
             [OPEN(Text)][FIELD(words)]42[CLOSE] \
             [OPEN(Text)][FIELD(words)]apples[CLOSE]",
            "12",
        ),
    ]
    .into_iter()
    .map(|(labels, weight)| (labels.to_owned(), weight.to_owned()))
    .collect();
    assert_eq!(analyses, expected, "two analyses of 42");
    assert_eq!(paths[0].weight(), best.weight(), "best first");
    for path in &paths {
        // Alignment invariant: the consumed input re-concatenates to the
        // sentence even though determinization re-shuffled the arcs.
        assert_eq!(
            path.input_labels()
                .filter_map(Label::as_byte)
                .collect::<Vec<_>>(),
            sentence
        );
    }
}

#[test]
fn verbalize_structural_input() {
    let far = Far::open(testdata("toy_verbalize.far")).unwrap();
    assert_eq!(far.entry_names().unwrap(), vec!["ALL".to_owned()]);
    let grammar = far.get("ALL").unwrap();
    let table = grammar.input_symbols().unwrap().expect("input symbols");
    assert!(grammar.output_symbols().unwrap().is_none());
    let grammar = grammar.into_sorted(SortOrder::InputLabel).unwrap();

    let input = LinearFst::from_bytes_and_labels([
        Piece::Label(table.label("OPEN(Quantity)").unwrap()),
        Piece::Label(table.label("FIELD(integer)").unwrap()),
        Piece::Bytes(b"42"),
        Piece::Label(table.label("CLOSE").unwrap()),
    ])
    .unwrap()
    .to_fst()
    .unwrap();
    let mut lattice = compose(&input, &grammar).unwrap();
    lattice.rm_epsilon().unwrap();
    let best = shortest_path(&lattice)
        .unwrap()
        .expect("the verbalizer knows 42");
    assert_eq!(render(best.output_labels(), &table), "forty two");
    assert_eq!(best.weight(), Weight::ONE);

    // A number the verbalizer does not know: no path, no exit.
    let input = LinearFst::from_bytes_and_labels([
        Piece::Label(label(OPEN_QUANTITY)),
        Piece::Label(label(FIELD_INTEGER)),
        Piece::Bytes(b"43"),
        Piece::Label(label(CLOSE)),
    ])
    .unwrap()
    .to_fst()
    .unwrap();
    let lattice = compose(&input, &grammar).unwrap();
    assert_eq!(shortest_path(&lattice).unwrap(), None);
}

#[test]
fn truncated_far_is_an_error() {
    let bytes = std::fs::read(testdata("toy_classify.far")).unwrap();
    let directory = tempfile::TempDir::new().unwrap();
    let path = directory.path().join("truncated.far");
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    // Either the open or the entry read fails; neither may terminate the
    // process (fst_error_fatal is cleared).
    let outcome = Far::open(&path).and_then(|far| far.get("TOKENIZE_AND_CLASSIFY"));
    assert!(outcome.is_err(), "got {outcome:?}");
}

#[test]
fn archive_from_bytes_matches_the_file() {
    let bytes = std::fs::read(testdata("toy_classify.far")).unwrap();
    let from_file = Far::open(testdata("toy_classify.far")).unwrap();
    let from_bytes = Far::from_bytes(&bytes).unwrap();
    assert_eq!(from_bytes.path(), None);
    assert_eq!(from_bytes.far_type(), FarType::StTable);
    assert_eq!(from_bytes.arc_type(), ArcType::Standard);
    assert_eq!(
        from_bytes.entry_names().unwrap(),
        from_file.entry_names().unwrap()
    );
    assert!(from_bytes.contains("TOKENIZE_AND_CLASSIFY").unwrap());
    assert!(!from_bytes.contains("ALL").unwrap());
    assert!(!from_bytes.contains("").unwrap());
    assert!(matches!(
        from_bytes.get("ALL"),
        Err(Error::EntryNotFound { key }) if key == "ALL"
    ));

    let grammar = from_bytes
        .get_sorted("TOKENIZE_AND_CLASSIFY", SortOrder::InputLabel)
        .unwrap();
    let table = grammar.output_symbols().unwrap().unwrap();
    assert_eq!(table.label("OPEN(Quantity)"), Some(label(OPEN_QUANTITY)));
    let input = LinearFst::from_bytes(b"I have 42 apples")
        .unwrap()
        .to_fst()
        .unwrap();
    let mut lattice = compose(&input, &grammar).unwrap();
    lattice.rm_epsilon().unwrap();
    let best = shortest_path(&lattice)
        .unwrap()
        .expect("the grammar accepts the sentence");
    assert_eq!(best.weight(), Weight::new(10.0));

    // One-entry archive: its key is reachable from memory.
    let bytes = std::fs::read(testdata("toy_verbalize.far")).unwrap();
    let verbalizer = Far::from_bytes(&bytes).unwrap();
    assert_eq!(verbalizer.entry_names().unwrap(), vec!["ALL".to_owned()]);
    assert!(verbalizer
        .get("ALL")
        .unwrap()
        .input_symbols()
        .unwrap()
        .is_some());
}

#[test]
fn bytes_that_are_not_an_sttable_are_errors() {
    let bytes = std::fs::read(testdata("toy_classify.far")).unwrap();
    for (what, candidate) in [
        ("empty", Vec::new()),
        ("garbage", b"this is not an fst archive".to_vec()),
        ("truncated header", bytes[..6].to_vec()),
        ("truncated body", bytes[..bytes.len() / 2].to_vec()),
        ("truncated tail", bytes[..bytes.len() - 3].to_vec()),
    ] {
        let outcome = Far::from_bytes(&candidate)
            .and_then(|far| far.get("TOKENIZE_AND_CLASSIFY").map(|_| ()));
        assert!(outcome.is_err(), "{what}: got {outcome:?}");
    }
}
