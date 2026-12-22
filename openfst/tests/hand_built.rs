//! Unit tests on tiny FSTs built by hand: no pre-built testdata FARs
//! involved (the two archive tests at the end use a missing path and a
//! garbage file).

use std::collections::BTreeSet;

use openfst::{
    compose, enumerate_paths, n_best, shortest_path, shortest_paths, Error, Far, Fst, FstView,
    Label, LinearFst, NBestOptions, NBestSearch, Operation, Path, Piece, SortOrder, StateId, Tr,
    Weight,
};

fn label(raw: i32) -> Label {
    Label::from_raw(raw).expect("a non-negative label")
}

fn state(raw: i32) -> StateId {
    StateId::from_raw(raw).expect("a non-negative state id")
}

/// A transducer that maps `a` to `x` (weight 1) or to `y` (weight 2), then
/// `b` to `z` (weight 0); and also accepts `a` alone as `x` with weight 5.
fn ambiguous_rule() -> Fst {
    let mut fst = Fst::new();
    let start = fst.add_state();
    let middle = fst.add_state();
    let end = fst.add_state();
    fst.set_start(start).unwrap();
    fst.set_final(end, Weight::ONE).unwrap();
    fst.set_final(middle, Weight::new(5.0)).unwrap();
    fst.add_arc(
        start,
        Tr::new(b'a'.into(), b'x'.into(), Weight::new(1.0), middle),
    )
    .unwrap();
    fst.add_arc(
        start,
        Tr::new(b'a'.into(), b'y'.into(), Weight::new(2.0), middle),
    )
    .unwrap();
    fst.add_arc(middle, Tr::new(b'b'.into(), b'z'.into(), Weight::ONE, end))
        .unwrap();
    fst
}

/// The toolchain-independent view of an n-best result: the set of
/// (output string, weight) pairs.
fn outputs_and_weights(paths: &[Path]) -> BTreeSet<(String, String)> {
    paths
        .iter()
        .map(|path| (output_string(path), path.weight().to_string()))
        .collect()
}

fn output_string(path: &Path) -> String {
    path.output_labels()
        .filter_map(Label::as_byte)
        .map(char::from)
        .collect()
}

#[test]
fn build_inspect_and_walk() {
    let fst = ambiguous_rule();
    assert_eq!(fst.num_states(), 3);
    assert!(!fst.is_empty());
    assert_eq!(fst.start(), Some(state(0)));
    assert_eq!(fst.num_arcs(state(0)).unwrap(), 2);
    assert_eq!(fst.num_arcs_total(), 3);
    assert_eq!(fst.final_weight(state(2)).unwrap(), Weight::ONE);
    assert_eq!(fst.final_weight(state(1)).unwrap(), Weight::new(5.0));
    assert!(fst.final_weight(state(0)).unwrap().is_zero());
    assert!(fst.is_final(state(2)).unwrap());
    assert!(!fst.is_final(state(0)).unwrap());
    let arcs: Vec<Tr> = fst.arcs(state(0)).unwrap().collect();
    assert_eq!(arcs.len(), 2);
    assert_eq!(
        arcs[0],
        Tr::new(label(97), label(120), Weight::new(1.0), state(1))
    );
    assert_eq!(fst.arcs(state(0)).unwrap().len(), 2);
    assert_eq!(fst.type_name().unwrap(), "vector");
    assert_eq!(
        fst.final_weight(state(7)),
        Err(Error::InvalidState { state: state(7) })
    );
    assert_eq!(
        fst.num_arcs(state(3)),
        Err(Error::InvalidState { state: state(3) })
    );
    let properties = fst.properties();
    assert!(!properties.has_error());
    assert!(!properties.is_acceptor());
    assert!(properties.is_acyclic());
    assert!(properties.has_no_epsilons());
    assert!(fst.input_symbols().unwrap().is_none());
    assert!(fst.output_symbols().unwrap().is_none());
    assert_eq!(Fst::new().start(), None);
    assert!(Fst::new().is_empty());
}

/// Epsilon removal leaves what OpenFST's `RmEpsilon` leaves, whose arc
/// order the searches' ties follow: on an FST without epsilons each state's
/// arcs reversed, two alike arcs merged at the lighter weight, and the
/// states no path reaches dropped; epsilons removed into their sources.
#[test]
fn epsilon_removal_keeps_the_arc_order_of_openfst() {
    let arcs = |fst: &Fst, from: StateId| fst.arcs(from).unwrap().collect::<Vec<_>>();
    let mut fst = Fst::new();
    let start = fst.add_state();
    let end = fst.add_state();
    let unreached = fst.add_state();
    fst.set_start(start).unwrap();
    fst.set_final(end, Weight::new(0.5)).unwrap();
    let x = Tr::new(label(1), label(1), Weight::new(1.0), end);
    let y = Tr::new(label(2), label(3), Weight::new(2.0), end);
    let z = Tr::new(label(4), label(4), Weight::ONE, end);
    for arc in [x, y, z] {
        fst.add_arc(start, arc).unwrap();
    }
    fst.add_arc(unreached, x).unwrap();
    let mut reversed = fst.clone();
    reversed.rm_epsilon().unwrap();
    assert_eq!(reversed.num_states(), 2);
    assert_eq!(arcs(&reversed, start), vec![z, y, x]);
    assert_eq!(reversed.final_weight(end).unwrap(), Weight::new(0.5));

    let mut alike = fst.clone();
    alike
        .add_arc(start, Tr::new(label(1), label(1), Weight::new(0.25), end))
        .unwrap();
    alike.rm_epsilon().unwrap();
    assert_eq!(
        arcs(&alike, start),
        vec![z, y, Tr::new(label(1), label(1), Weight::new(0.25), end)]
    );

    let mut epsilon = fst;
    epsilon
        .add_arc(
            start,
            Tr::new(Label::EPSILON, Label::EPSILON, Weight::new(3.0), end),
        )
        .unwrap();
    epsilon.rm_epsilon().unwrap();
    assert_eq!(arcs(&epsilon, start), vec![z, y, x]);
    assert_eq!(epsilon.final_weight(start).unwrap(), Weight::new(3.5));
}

#[test]
fn builder_rejects_bad_states() {
    let mut fst = Fst::new();
    let only = fst.add_state();
    assert_eq!(
        fst.set_start(state(3)),
        Err(Error::InvalidState { state: state(3) })
    );
    assert_eq!(
        fst.set_final(state(9), Weight::ONE),
        Err(Error::InvalidState { state: state(9) })
    );
    assert_eq!(
        fst.add_arc(only, Tr::new(label(1), label(1), Weight::ONE, state(4))),
        Err(Error::InvalidState { state: state(4) })
    );
    assert_eq!(
        fst.add_arc(state(2), Tr::new(label(1), label(1), Weight::ONE, only)),
        Err(Error::InvalidState { state: state(2) })
    );
}

#[test]
fn linear_input_and_composition() {
    let rule = ambiguous_rule().into_sorted(SortOrder::InputLabel).unwrap();
    assert_eq!(rule.sort_order(), SortOrder::InputLabel);
    assert_eq!(rule.type_name().unwrap(), "const");
    assert!(rule.properties().is_input_label_sorted());

    let input = LinearFst::from_bytes(b"ab").unwrap().to_fst().unwrap();
    assert_eq!(input.num_states(), 3);
    assert!(input.properties().is_acceptor());
    let mut lattice = compose(&input, &rule).unwrap();
    lattice.rm_epsilon().unwrap();
    let best = shortest_path(&lattice)
        .unwrap()
        .expect("the rule accepts \"ab\"");
    assert_eq!(output_string(&best), "xz");
    assert_eq!(best.weight(), Weight::new(1.0));
    let triples: Vec<_> = best.triples().collect();
    assert_eq!(
        triples,
        vec![
            (label(97), label(120), Weight::new(1.0)),
            (label(98), label(122), Weight::ONE),
        ]
    );
    assert_eq!(best.len(), 2);
    assert!(!best.is_empty());
    assert_eq!(
        best.input_labels().collect::<Vec<_>>(),
        vec![label(97), label(98)]
    );

    // Two paths as paths; n_best sees them as distinct label sequences too.
    let two = shortest_paths(&lattice, 5).unwrap();
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].weight(), Weight::new(1.0));
    assert_eq!(two[1].weight(), Weight::new(2.0));
    let all = enumerate_paths(&lattice, None).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(enumerate_paths(&lattice, Some(1)).unwrap().len(), 1);

    // Input that the rule does not accept: no path, no error.
    let rejected = LinearFst::from_bytes(b"ac").unwrap().to_fst().unwrap();
    let lattice = compose(&rejected, &rule).unwrap();
    assert_eq!(shortest_path(&lattice).unwrap(), None);
    assert!(shortest_paths(&lattice, 3).unwrap().is_empty());
    assert!(n_best(&lattice, 2, &NBestOptions::new())
        .unwrap()
        .is_empty());

    // Composition in the other direction needs the rule sorted on output.
    let rule_by_output = ambiguous_rule()
        .into_sorted(SortOrder::OutputLabel)
        .unwrap();
    let expected = LinearFst::from_bytes(b"xz").unwrap().to_fst().unwrap();
    let lattice = compose(&rule_by_output, &expected).unwrap();
    assert_eq!(
        shortest_path(&lattice).unwrap().map(|path| path.weight()),
        Some(Weight::new(1.0))
    );
}

#[test]
fn unsorted_composition_is_an_error_not_an_exit() {
    // Neither side sorted on the matching labels (OpenFST tests the actual
    // arc order): ComposeFst sets kError instead of exiting.
    fn two_arcs(first: i32, second: i32, on_output: bool) -> Fst {
        let mut fst = Fst::new();
        let start = fst.add_state();
        let end = fst.add_state();
        fst.set_start(start).unwrap();
        fst.set_final(end, Weight::ONE).unwrap();
        for raw in [first, second] {
            let (ilabel, olabel) = if on_output {
                (label(1), label(raw))
            } else {
                (label(raw), label(1))
            };
            fst.add_arc(start, Tr::new(ilabel, olabel, Weight::ONE, end))
                .unwrap();
        }
        fst
    }
    let left = two_arcs(9, 5, true);
    let right = two_arcs(9, 5, false);
    assert!(!left.properties().is_output_label_sorted());
    assert!(!right.properties().is_input_label_sorted());
    match compose(&left, &right) {
        Err(Error::Operation { operation, .. }) => assert_eq!(operation, Operation::Compose),
        other => panic!("expected a compose error, got {other:?}"),
    }
    // Sorting either side fixes it.
    let sorted = left.to_sorted(SortOrder::OutputLabel).unwrap();
    assert_eq!(
        shortest_paths(&compose(&sorted, &right).unwrap(), 8)
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn n_best_returns_distinct_sequences_best_first() {
    // Two different paths with the same labels: n_best merges them.
    let mut rule = Fst::new();
    let start = rule.add_state();
    let end = rule.add_state();
    rule.set_start(start).unwrap();
    rule.set_final(end, Weight::ONE).unwrap();
    for weight in [3.0, 1.0, 2.0] {
        rule.add_arc(
            start,
            Tr::new(b'a'.into(), b'x'.into(), Weight::new(weight), end),
        )
        .unwrap();
    }
    rule.add_arc(
        start,
        Tr::new(b'a'.into(), b'y'.into(), Weight::new(1.5), end),
    )
    .unwrap();
    let rule = rule.into_sorted(SortOrder::InputLabel).unwrap();
    let input = LinearFst::from_bytes(b"a").unwrap().to_fst().unwrap();
    let lattice = compose(&input, &rule).unwrap();
    assert_eq!(shortest_paths(&lattice, 8).unwrap().len(), 4);

    let paths = n_best(&lattice, 8, &NBestOptions::new()).unwrap();
    assert_eq!(
        outputs_and_weights(&paths),
        BTreeSet::from([
            ("x".to_owned(), "1".to_owned()),
            ("y".to_owned(), "1.5".to_owned())
        ])
    );
    assert_eq!(paths[0].weight(), Weight::new(1.0), "best first");

    // n caps the count; the prune band drops the worse reading.
    assert_eq!(n_best(&lattice, 1, &NBestOptions::new()).unwrap().len(), 1);
    let pruned = n_best(
        &lattice,
        8,
        &NBestOptions::new().with_prune_threshold(Weight::new(0.25)),
    )
    .unwrap();
    assert_eq!(pruned.len(), 1);

    // One search answers for any n as n_best does.
    let search = NBestSearch::try_new(&lattice, &NBestOptions::new()).unwrap();
    assert_eq!(search.paths(1).unwrap().len(), 1);
    assert_eq!(search.paths(8).unwrap(), paths);
    assert!(search.paths(0).unwrap().is_empty());
    // Its best path is the one the single shortest path takes.
    let mut plain = lattice.clone();
    plain.rm_epsilon().unwrap();
    let best = shortest_path(&plain)
        .unwrap()
        .expect("the rule accepts \"a\"");
    let kept = search.best().unwrap().expect("the rule accepts \"a\"");
    assert_eq!(
        kept.output_labels().collect::<Vec<_>>(),
        best.output_labels().collect::<Vec<_>>()
    );
    assert_eq!(kept.weight(), best.weight());

    // A cap below the determinized size refuses instead of pruning; a cap
    // of zero refuses even the start state.
    assert_eq!(
        n_best(&lattice, 8, &NBestOptions::new().with_state_cap(1)),
        Err(Error::StateCapExceeded { cap: 1, reached: 2 })
    );
    assert_eq!(
        n_best(&lattice, 8, &NBestOptions::new().with_state_cap(0)),
        Err(Error::StateCapExceeded { cap: 0, reached: 1 })
    );

    // Asking for no paths returns none, without running the recipe (the
    // zero cap would otherwise refuse).
    assert!(shortest_paths(&lattice, 0).unwrap().is_empty());
    assert!(n_best(&lattice, 0, &NBestOptions::new().with_state_cap(0))
        .unwrap()
        .is_empty());
}

#[test]
fn n_best_keeps_alignment_through_epsilons() {
    // Rule: "ab" -> "pq" with an inserted marker, two readings of the
    // marker.
    let mut rule = Fst::new();
    let states: Vec<_> = (0..4).map(|_| rule.add_state()).collect();
    rule.set_start(states[0]).unwrap();
    rule.set_final(states[3], Weight::ONE).unwrap();
    rule.add_arc(
        states[0],
        Tr::new(b'a'.into(), b'p'.into(), Weight::ONE, states[1]),
    )
    .unwrap();
    rule.add_arc(
        states[1],
        Tr::new(Label::EPSILON, label(300), Weight::new(1.0), states[2]),
    )
    .unwrap();
    rule.add_arc(
        states[1],
        Tr::new(Label::EPSILON, label(301), Weight::new(2.0), states[2]),
    )
    .unwrap();
    rule.add_arc(
        states[2],
        Tr::new(b'b'.into(), b'q'.into(), Weight::ONE, states[3]),
    )
    .unwrap();
    let rule = rule.into_sorted(SortOrder::InputLabel).unwrap();
    let input = LinearFst::from_bytes(b"ab").unwrap().to_fst().unwrap();
    let lattice = compose(&input, &rule).unwrap();
    let paths = n_best(&lattice, 8, &NBestOptions::new()).unwrap();
    assert_eq!(
        paths
            .iter()
            .map(|path| (
                path.output_labels().collect::<Vec<_>>(),
                path.weight().to_string()
            ))
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            (vec![label(112), label(300), label(113)], "1".to_owned()),
            (vec![label(112), label(301), label(113)], "2".to_owned()),
        ])
    );
    for path in &paths {
        // Every path consumes exactly the input, in order, with the
        // inserted marker on an epsilon-input arc between the two bytes.
        assert_eq!(
            path.input_labels().collect::<Vec<_>>(),
            vec![label(97), label(98)]
        );
        let outputs: Vec<_> = path.output_labels().collect();
        assert_eq!(outputs[0], label(112));
        assert!(outputs[1] == label(300) || outputs[1] == label(301));
        assert_eq!(outputs[2], label(113));
    }
    assert_eq!(paths[0].weight(), Weight::new(1.0), "best first");
}

#[test]
fn linear_fst_from_pieces() {
    let linear = LinearFst::from_bytes_and_labels([
        Piece::Label(label(0x1F_0000)),
        Piece::Bytes(b"42"),
        Piece::Label(label(0x1F_1000)),
    ])
    .unwrap();
    assert_eq!(
        linear.labels(),
        &[label(0x1F_0000), label(52), label(50), label(0x1F_1000)]
    );
    let fst = linear.to_fst().unwrap();
    assert_eq!(fst.num_states(), 5);
    let path = shortest_path(&fst)
        .unwrap()
        .expect("a linear FST accepts its own labels");
    assert_eq!(path.input_labels().collect::<Vec<_>>(), linear.labels());

    assert_eq!(
        LinearFst::from_bytes(b"a\0b"),
        Err(Error::InvalidLabel { label: 0 })
    );
    assert_eq!(
        LinearFst::from_labels(&[label(5), Label::EPSILON]),
        Err(Error::InvalidLabel { label: 0 })
    );
    // A rejected append leaves the receiver untouched.
    let mut partial = LinearFst::from_bytes(b"x").unwrap();
    assert!(partial.push_bytes(b"a\0b").is_err());
    assert_eq!(partial.labels(), &[Label::from(b'x')]);
    let empty = LinearFst::new().to_fst().unwrap();
    assert_eq!(empty.num_states(), 1);
    assert!(shortest_path(&empty)
        .unwrap()
        .expect("the empty input is accepted")
        .is_empty());
}

#[test]
fn project_prune_connect() {
    let input = LinearFst::from_bytes(b"ab").unwrap().to_fst().unwrap();
    let mut lattice = compose(
        &input,
        &ambiguous_rule().into_sorted(SortOrder::InputLabel).unwrap(),
    )
    .unwrap();
    lattice.prune(Weight::new(0.5)).unwrap();
    assert_eq!(shortest_paths(&lattice, 8).unwrap().len(), 1);
    lattice.project(openfst::ProjectType::Output).unwrap();
    assert!(lattice.properties().is_acceptor());
    assert_eq!(
        shortest_path(&lattice)
            .unwrap()
            .expect("pruning keeps the best path")
            .input_labels()
            .collect::<Vec<_>>(),
        vec![label(120), label(122)]
    );
    lattice.connect().unwrap();
    let copy = lattice.clone();
    assert_eq!(copy.num_states(), lattice.num_states());
}

#[test]
fn missing_far_is_an_error() {
    match Far::open("/nonexistent/directory/grammar.far") {
        Err(Error::Open {
            path: Some(path), ..
        }) => {
            assert!(path.ends_with("grammar.far"));
        }
        other => panic!("expected an open error, got {other:?}"),
    }
}

#[test]
fn garbage_far_is_an_error() {
    let directory = tempfile::TempDir::new().unwrap();
    let path = directory.path().join("garbage.far");
    std::fs::write(&path, b"this is not an fst archive at all").unwrap();
    assert!(matches!(Far::open(&path), Err(Error::Open { .. })));
}
