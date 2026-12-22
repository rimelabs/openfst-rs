//! Documents the shape of paths returned by `shortest_paths(n > 1)` and
//! `n_best`. OpenFST's `NShortestPath` builds a tree whose start state has
//! one epsilon arc per path (added in best-first order), so every returned
//! path for `n > 1` begins with a `(0, 0)` transition of weight one.
//! `Path::input_labels()` / `output_labels()` filter it out; `Path::trs()`
//! and `Path::len()` do not. How many bookkeeping transitions there are is
//! not pinned down: it depends on OpenFST's tree construction, not on the
//! lattice.

use openfst::{
    compose, n_best, shortest_path, shortest_paths, Fst, Label, LinearFst, NBestOptions, SortOrder,
    StateId, Tr, Weight,
};

fn label(raw: i32) -> Label {
    Label::from_raw(raw).expect("a non-negative label")
}

fn ambiguous_rule() -> Fst {
    let mut rule = Fst::new();
    let start = rule.add_state();
    let end = rule.add_state();
    rule.set_start(start).unwrap();
    rule.set_final(end, Weight::ONE).unwrap();
    rule.add_arc(
        start,
        Tr::new(b'a'.into(), b'x'.into(), Weight::new(1.0), end),
    )
    .unwrap();
    rule.add_arc(
        start,
        Tr::new(b'a'.into(), b'y'.into(), Weight::new(2.0), end),
    )
    .unwrap();
    rule
}

fn is_bookkeeping(tr: &Tr) -> bool {
    tr.ilabel.is_epsilon() && tr.olabel.is_epsilon()
}

#[test]
fn paths_for_n_greater_than_one_start_with_an_epsilon_arc() {
    let rule = ambiguous_rule().into_sorted(SortOrder::InputLabel).unwrap();
    let input = LinearFst::from_bytes(b"a").unwrap().to_fst().unwrap();
    let lattice = compose(&input, &rule).unwrap();

    let single = shortest_path(&lattice)
        .unwrap()
        .expect("the rule accepts \"a\"");
    assert_eq!(single.len(), 1, "n = 1 uses SingleShortestPath: no epsilon");

    let several = shortest_paths(&lattice, 8).unwrap();
    assert_eq!(several.len(), 2);
    for path in &several {
        let first = path.trs()[0];
        assert!(
            is_bookkeeping(&first),
            "NShortestPath's tree prefixes every path with a (0, 0) arc"
        );
        let epsilon_arcs = path.iter().filter(|tr| is_bookkeeping(tr)).count();
        println!(
            "n = 8 path: {} arcs, {} of them (0, 0) epsilons: {:?}",
            path.len(),
            epsilon_arcs,
            path.trs()
        );
        assert_eq!(path.len() - epsilon_arcs, 1, "exactly one real arc");
        assert!(epsilon_arcs >= 1);
    }

    let best = n_best(&lattice, 8, &NBestOptions::new()).unwrap();
    assert_eq!(best.len(), 2);
    assert_eq!(best[0].weight(), Weight::new(1.0));
    assert_eq!(best[1].weight(), Weight::new(2.0));
    for path in &best {
        assert!(is_bookkeeping(&path.trs()[0]));
    }
}

/// `n_best` decodes its paths as `fst::Decode` does: the final epsilon arc
/// of each path is folded into the final weight of the state before it, so
/// the path's `final_weight` is the lattice's, whatever bookkeeping arcs
/// precede the real one.
#[test]
fn n_best_folds_the_final_weight_into_the_last_state_of_each_path() {
    let mut rule = ambiguous_rule();
    let end = StateId::from_raw(1).unwrap();
    rule.set_final(end, Weight::new(0.5)).unwrap();
    let rule = rule.into_sorted(SortOrder::InputLabel).unwrap();
    let input = LinearFst::from_bytes(b"a").unwrap().to_fst().unwrap();
    let lattice = compose(&input, &rule).unwrap();
    let best = n_best(&lattice, 8, &NBestOptions::new()).unwrap();
    assert_eq!(best.len(), 2, "two distinct alignments");

    // Best first, with the final weight kept apart from the arc weights.
    assert_eq!(best[0].weight(), Weight::new(1.5));
    assert_eq!(best[1].weight(), Weight::new(2.5));
    for path in &best {
        assert_eq!(path.final_weight(), Weight::new(0.5));
        assert_eq!(path.input_labels().collect::<Vec<_>>(), vec![label(97)]);
        let real: Vec<_> = path.iter().filter(|tr| !is_bookkeeping(tr)).collect();
        assert_eq!(real.len(), 1, "one real transition per path");
    }
    assert_eq!(
        best[0].output_labels().collect::<Vec<_>>(),
        vec![label(120)],
        "the cheaper reading of `a` is `x`"
    );
    assert_eq!(
        best[1].output_labels().collect::<Vec<_>>(),
        vec![label(121)],
        "the dearer reading of `a` is `y`"
    );
}
