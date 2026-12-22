//! Documents the shape of paths returned by `shortest_paths(n > 1)` and
//! `n_best`. OpenFST's `NShortestPath` builds a tree whose start state has
//! one epsilon arc per path (added in best-first order), so every returned
//! path for `n > 1` begins with a `(0, 0)` arc of weight one.
//! `Path::input_labels()` / `output_labels()` filter it out; `Path::arcs()`
//! and `Path::len()` do not.

use openfst::{
    compose, n_best, shortest_path, shortest_paths, Arc, Fst, LinearFst, NBestConfig, SortOrder,
    Weight, EPSILON,
};

fn ambiguous_rule() -> Fst {
    let mut rule = Fst::new();
    let start = rule.add_state();
    let end = rule.add_state();
    rule.set_start(start).unwrap();
    rule.set_final(end, Weight::ONE).unwrap();
    rule.add_arc(
        start,
        Arc::new(b'a'.into(), b'x'.into(), Weight::new(1.0), end),
    )
    .unwrap();
    rule.add_arc(
        start,
        Arc::new(b'a'.into(), b'y'.into(), Weight::new(2.0), end),
    )
    .unwrap();
    rule
}

#[test]
fn paths_for_n_greater_than_one_start_with_an_epsilon_arc() {
    let rule = ambiguous_rule().into_sorted(SortOrder::InputLabel).unwrap();
    let lattice = compose(&LinearFst::from_bytes(b"a").unwrap().to_fst(), &rule).unwrap();

    let single = shortest_path(&lattice).unwrap();
    assert_eq!(single.len(), 1, "n = 1 uses SingleShortestPath: no epsilon");

    let several = shortest_paths(&lattice, 8).unwrap();
    assert_eq!(several.len(), 2);
    for path in &several {
        let first = path.arcs()[0];
        assert_eq!(
            (first.ilabel, first.olabel),
            (EPSILON, EPSILON),
            "NShortestPath's tree prefixes every path with a (0, 0) arc"
        );
        let epsilon_arcs = path
            .arcs()
            .iter()
            .filter(|arc| arc.ilabel == EPSILON && arc.olabel == EPSILON)
            .count();
        println!(
            "n = 8 path: {} arcs, {} of them (0, 0) epsilons: {:?}",
            path.len(),
            epsilon_arcs,
            path.arcs()
        );
        assert_eq!(path.len() - epsilon_arcs, 1, "exactly one real arc");
        assert!(epsilon_arcs >= 1);
    }

    let best = n_best(&lattice, &NBestConfig::new(8)).unwrap();
    assert_eq!(best.len(), 2);
    assert_eq!(best[0].weight(), Weight::new(1.0));
    assert_eq!(best[1].weight(), Weight::new(2.0));
    for path in &best {
        let first = path.arcs()[0];
        assert_eq!((first.ilabel, first.olabel), (EPSILON, EPSILON));
    }
}

/// `n_best` decodes its paths as `fst::Decode` does: the final epsilon arc
/// of each path is folded into the final weight of the state before it.
#[test]
fn n_best_folds_the_final_weight_into_the_last_state_of_each_path() {
    let mut rule = ambiguous_rule();
    rule.set_final(1, Weight::new(0.5)).unwrap();
    let rule = rule.into_sorted(SortOrder::InputLabel).unwrap();
    let lattice = compose(&LinearFst::from_bytes(b"a").unwrap().to_fst(), &rule).unwrap();
    let best = n_best(&lattice, &NBestConfig::new(8)).unwrap();
    let shapes: Vec<_> = best
        .iter()
        .map(|path| {
            let arcs: Vec<_> = path
                .arcs()
                .iter()
                .map(|arc| (arc.ilabel, arc.olabel, arc.weight.value()))
                .collect();
            (arcs, path.final_weight().value())
        })
        .collect();
    assert_eq!(
        shapes,
        vec![
            (vec![(0, 0, 0.0), (0, 0, 0.0), (97, 120, 1.0)], 0.5),
            (vec![(0, 0, 0.0), (0, 0, 0.0), (97, 121, 2.0)], 0.5),
        ]
    );
}
