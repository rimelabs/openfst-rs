//! Unit tests on tiny FSTs built by hand: no pre-built testdata FARs
//! involved (the two archive tests at the end use a missing path and a
//! garbage file).

use std::collections::BTreeSet;

use openfst::{
    compose, enumerate_paths, n_best, shortest_path, shortest_paths, Arc, Error, Far, Fst, FstView,
    LinearFst, NBestConfig, NBestSearch, Piece, SortOrder, Weight, EPSILON, NO_STATE_ID,
};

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
        Arc::new(b'a'.into(), b'x'.into(), Weight::new(1.0), middle),
    )
    .unwrap();
    fst.add_arc(
        start,
        Arc::new(b'a'.into(), b'y'.into(), Weight::new(2.0), middle),
    )
    .unwrap();
    fst.add_arc(middle, Arc::new(b'b'.into(), b'z'.into(), Weight::ONE, end))
        .unwrap();
    fst
}

/// The toolchain-independent view of an n-best result: the set of
/// (output string, weight) pairs.
fn outputs_and_weights(paths: &[openfst::Path]) -> BTreeSet<(String, String)> {
    paths
        .iter()
        .map(|path| (output_string(path), path.weight().to_string()))
        .collect()
}

fn output_string(path: &openfst::Path) -> String {
    path.output_labels()
        .map(|label| char::from(label as u8))
        .collect()
}

#[test]
fn build_inspect_and_walk() {
    let fst = ambiguous_rule();
    assert_eq!(fst.num_states(), 3);
    assert_eq!(fst.start(), 0);
    assert_eq!(fst.num_arcs(0).unwrap(), 2);
    assert_eq!(fst.num_arcs_total(), 3);
    assert_eq!(fst.final_weight(2).unwrap(), Weight::ONE);
    assert_eq!(fst.final_weight(1).unwrap(), Weight::new(5.0));
    assert!(fst.final_weight(0).unwrap().is_zero());
    let arcs: Vec<Arc> = fst.arcs(0).unwrap().collect();
    assert_eq!(arcs.len(), 2);
    assert_eq!(arcs[0], Arc::new(97, 120, Weight::new(1.0), 1));
    assert_eq!(fst.arcs(0).unwrap().len(), 2);
    assert_eq!(fst.type_name().unwrap(), "vector");
    assert_eq!(fst.final_weight(7), Err(Error::InvalidState { state: 7 }));
    assert_eq!(fst.num_arcs(-1), Err(Error::InvalidState { state: -1 }));
    let properties = fst.properties();
    assert!(!properties.has_error());
    assert!(!properties.is_acceptor());
    assert!(properties.is_acyclic());
    assert!(properties.has_no_epsilons());
    assert!(fst.input_symbols().unwrap().is_none());
    assert!(fst.output_symbols().unwrap().is_none());
    assert_eq!(Fst::new().start(), NO_STATE_ID);
}

/// Epsilon removal leaves what OpenFST's `RmEpsilon` leaves, whose arc
/// order the searches' ties follow: on an FST without epsilons each state's
/// arcs reversed, two alike arcs merged at the lighter weight, and the
/// states no path reaches dropped; epsilons removed into their sources.
#[test]
fn epsilon_removal_keeps_the_arc_order_of_openfst() {
    let arcs = |fst: &Fst, state| fst.arcs(state).unwrap().collect::<Vec<_>>();
    let mut fst = Fst::new();
    let start = fst.add_state();
    let end = fst.add_state();
    let unreached = fst.add_state();
    fst.set_start(start).unwrap();
    fst.set_final(end, Weight::new(0.5)).unwrap();
    let x = Arc::new(1, 1, Weight::new(1.0), end);
    let y = Arc::new(2, 3, Weight::new(2.0), end);
    let z = Arc::new(4, 4, Weight::ONE, end);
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
        .add_arc(start, Arc::new(1, 1, Weight::new(0.25), end))
        .unwrap();
    alike.rm_epsilon().unwrap();
    assert_eq!(
        arcs(&alike, start),
        vec![z, y, Arc::new(1, 1, Weight::new(0.25), end)]
    );

    let mut epsilon = fst;
    epsilon
        .add_arc(start, Arc::new(EPSILON, EPSILON, Weight::new(3.0), end))
        .unwrap();
    epsilon.rm_epsilon().unwrap();
    assert_eq!(arcs(&epsilon, start), vec![z, y, x]);
    assert_eq!(epsilon.final_weight(start).unwrap(), Weight::new(3.5));
}

#[test]
fn builder_rejects_bad_states() {
    let mut fst = Fst::new();
    let state = fst.add_state();
    assert_eq!(fst.set_start(3), Err(Error::InvalidState { state: 3 }));
    assert_eq!(
        fst.set_final(9, Weight::ONE),
        Err(Error::InvalidState { state: 9 })
    );
    assert_eq!(
        fst.add_arc(state, Arc::new(1, 1, Weight::ONE, 4)),
        Err(Error::InvalidState { state: 4 })
    );
    assert_eq!(
        fst.add_arc(2, Arc::new(1, 1, Weight::ONE, state)),
        Err(Error::InvalidState { state: 2 })
    );
}

#[test]
fn linear_input_and_composition() {
    let rule = ambiguous_rule().into_sorted(SortOrder::InputLabel).unwrap();
    assert_eq!(rule.sort_order(), SortOrder::InputLabel);
    assert_eq!(rule.type_name().unwrap(), "const");
    assert!(rule.properties().is_input_label_sorted());

    let input = LinearFst::from_bytes(b"ab").unwrap().to_fst();
    assert_eq!(input.num_states(), 3);
    assert!(input.properties().is_acceptor());
    let mut lattice = compose(&input, &rule).unwrap();
    lattice.rm_epsilon().unwrap();
    let best = shortest_path(&lattice).unwrap();
    assert_eq!(output_string(&best), "xz");
    assert_eq!(best.weight(), Weight::new(1.0));
    let triples: Vec<_> = best.triples().collect();
    assert_eq!(
        triples,
        vec![(97, 120, Weight::new(1.0)), (98, 122, Weight::ONE),]
    );
    assert_eq!(best.len(), 2);
    assert!(!best.is_empty());
    assert_eq!(best.input_labels().collect::<Vec<_>>(), vec![97, 98]);

    // Two paths as paths; n_best sees them as distinct label sequences too.
    let two = shortest_paths(&lattice, 5).unwrap();
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].weight(), Weight::new(1.0));
    assert_eq!(two[1].weight(), Weight::new(2.0));
    let all = enumerate_paths(&lattice, None).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(enumerate_paths(&lattice, Some(1)).unwrap().len(), 1);

    // Input that the rule does not accept.
    let lattice = compose(&LinearFst::from_bytes(b"ac").unwrap().to_fst(), &rule).unwrap();
    assert_eq!(shortest_path(&lattice), Err(Error::NoPath));
    assert_eq!(n_best(&lattice, &NBestConfig::new(2)), Err(Error::NoPath));

    // Composition in the other direction needs the rule sorted on output.
    let rule_by_output = ambiguous_rule()
        .into_sorted(SortOrder::OutputLabel)
        .unwrap();
    let expected = LinearFst::from_bytes(b"xz").unwrap().to_fst();
    let lattice = compose(&rule_by_output, &expected).unwrap();
    assert_eq!(shortest_path(&lattice).unwrap().weight(), Weight::new(1.0));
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
        for label in [first, second] {
            let (ilabel, olabel) = if on_output { (1, label) } else { (label, 1) };
            fst.add_arc(start, Arc::new(ilabel, olabel, Weight::ONE, end))
                .unwrap();
        }
        fst
    }
    let left = two_arcs(9, 5, true);
    let right = two_arcs(9, 5, false);
    assert!(!left.properties().is_output_label_sorted());
    assert!(!right.properties().is_input_label_sorted());
    match compose(&left, &right) {
        Err(Error::Operation { operation, .. }) => assert_eq!(operation, "compose"),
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
            Arc::new(b'a'.into(), b'x'.into(), Weight::new(weight), end),
        )
        .unwrap();
    }
    rule.add_arc(
        start,
        Arc::new(b'a'.into(), b'y'.into(), Weight::new(1.5), end),
    )
    .unwrap();
    let rule = rule.into_sorted(SortOrder::InputLabel).unwrap();
    let lattice = compose(&LinearFst::from_bytes(b"a").unwrap().to_fst(), &rule).unwrap();
    assert_eq!(shortest_paths(&lattice, 8).unwrap().len(), 4);

    let paths = n_best(&lattice, &NBestConfig::new(8)).unwrap();
    assert_eq!(
        outputs_and_weights(&paths),
        BTreeSet::from([
            ("x".to_owned(), "1".to_owned()),
            ("y".to_owned(), "1.5".to_owned())
        ])
    );
    assert_eq!(paths[0].weight(), Weight::new(1.0), "best first");

    // n caps the count; the prune band drops the worse reading.
    assert_eq!(n_best(&lattice, &NBestConfig::new(1)).unwrap().len(), 1);
    let pruned = n_best(
        &lattice,
        &NBestConfig::new(8).with_prune_threshold(Weight::new(0.25)),
    )
    .unwrap();
    assert_eq!(pruned.len(), 1);

    // One search answers for any n as n_best does.
    let search = NBestSearch::new(&lattice, &NBestConfig::new(8)).unwrap();
    assert_eq!(search.paths(1).unwrap().len(), 1);
    assert_eq!(search.paths(8).unwrap(), paths);
    assert_eq!(search.paths(0).unwrap(), Vec::new());
    // Its best path is the one the single shortest path takes.
    let mut plain = lattice.clone();
    plain.rm_epsilon().unwrap();
    let best = shortest_path(&plain).unwrap();
    let kept = search.best().unwrap().unwrap();
    assert_eq!(
        kept.output_labels().collect::<Vec<_>>(),
        best.output_labels().collect::<Vec<_>>()
    );
    assert_eq!(kept.weight(), best.weight());

    // A cap below the determinized size refuses instead of pruning; a cap
    // of zero refuses even the start state.
    assert_eq!(
        n_best(&lattice, &NBestConfig::new(8).with_state_cap(1)),
        Err(Error::StateCapExceeded { cap: 1, reached: 2 })
    );
    assert_eq!(
        n_best(&lattice, &NBestConfig::new(8).with_state_cap(0)),
        Err(Error::StateCapExceeded { cap: 0, reached: 1 })
    );

    // Asking for no paths returns none, without running the recipe (the
    // zero cap would otherwise refuse).
    assert_eq!(shortest_paths(&lattice, 0).unwrap(), Vec::new());
    assert_eq!(
        n_best(&lattice, &NBestConfig::new(0).with_state_cap(0)).unwrap(),
        Vec::new()
    );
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
        Arc::new(b'a'.into(), b'p'.into(), Weight::ONE, states[1]),
    )
    .unwrap();
    rule.add_arc(
        states[1],
        Arc::new(EPSILON, 300, Weight::new(1.0), states[2]),
    )
    .unwrap();
    rule.add_arc(
        states[1],
        Arc::new(EPSILON, 301, Weight::new(2.0), states[2]),
    )
    .unwrap();
    rule.add_arc(
        states[2],
        Arc::new(b'b'.into(), b'q'.into(), Weight::ONE, states[3]),
    )
    .unwrap();
    let rule = rule.into_sorted(SortOrder::InputLabel).unwrap();
    let lattice = compose(&LinearFst::from_bytes(b"ab").unwrap().to_fst(), &rule).unwrap();
    let paths = n_best(&lattice, &NBestConfig::new(8)).unwrap();
    assert_eq!(
        paths
            .iter()
            .map(|path| (
                path.output_labels().collect::<Vec<_>>(),
                path.weight().to_string()
            ))
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            (vec![112, 300, 113], "1".to_owned()),
            (vec![112, 301, 113], "2".to_owned()),
        ])
    );
    for path in &paths {
        // Every path consumes exactly the input, in order, with the
        // inserted marker on an epsilon-input arc between the two bytes.
        assert_eq!(path.input_labels().collect::<Vec<_>>(), vec![97, 98]);
        let outputs: Vec<_> = path.output_labels().collect();
        assert_eq!(outputs[0], 112);
        assert!(outputs[1] == 300 || outputs[1] == 301);
        assert_eq!(outputs[2], 113);
    }
    assert_eq!(paths[0].weight(), Weight::new(1.0), "best first");
}

#[test]
fn linear_fst_from_pieces() {
    let linear = LinearFst::from_bytes_and_labels([
        Piece::Label(0x1F0000),
        Piece::Bytes(b"42"),
        Piece::Label(0x1F1000),
    ])
    .unwrap();
    assert_eq!(linear.labels(), &[0x1F0000, 52, 50, 0x1F1000]);
    let fst = linear.to_fst();
    assert_eq!(fst.num_states(), 5);
    let path = shortest_path(&fst).unwrap();
    assert_eq!(path.input_labels().collect::<Vec<_>>(), linear.labels());

    assert_eq!(
        LinearFst::from_bytes(b"a\0b"),
        Err(Error::InvalidLabel { label: 0 })
    );
    assert_eq!(
        LinearFst::from_labels(&[5, -1]),
        Err(Error::InvalidLabel { label: -1 })
    );
    // A rejected append leaves the receiver untouched.
    let mut partial = LinearFst::from_bytes(b"x").unwrap();
    assert!(partial.push_bytes(b"a\0b").is_err());
    assert_eq!(partial.labels(), &[i32::from(b'x')]);
    let empty = LinearFst::new().to_fst();
    assert_eq!(empty.num_states(), 1);
    assert!(shortest_path(&empty).unwrap().is_empty());
}

#[test]
fn project_prune_connect() {
    let mut lattice = compose(
        &LinearFst::from_bytes(b"ab").unwrap().to_fst(),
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
            .input_labels()
            .collect::<Vec<_>>(),
        vec![120, 122]
    );
    lattice.connect().unwrap();
    let copy = lattice.clone();
    assert_eq!(copy.num_states(), lattice.num_states());
}

#[test]
fn missing_far_is_an_error() {
    match Far::open("/nonexistent/directory/grammar.far") {
        Err(Error::Open { path, .. }) => {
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
