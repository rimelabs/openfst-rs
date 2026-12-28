//! Parity tests comparing `Fst::rm_epsilon`, `Fst::rm_epsilon_with`, and
//! `n_best` / `NBestSearch` against plain OpenFST 1.8.5 `fst::RmEpsilon`
//! across epsilon-free, duplicate-arc, disconnected, cyclic, high-degree,
//! and weighted FSTs.

use std::collections::{BTreeMap, BTreeSet};
use std::pin::Pin;

use openfst::{
    enumerate_paths, equal, n_best, shortest_path, Error, Fst, FstView, Label, NBestOptions,
    NBestSearch, Operation, Path, Properties, PruneOptions, RmEpsilonOptions, SortOrder, StateId,
    SymbolTable, Tr, Weight,
};
use proptest::prelude::*;

const SHORTEST_DELTA: f32 = 1e-6;

fn label(raw: i32) -> Label {
    Label::from_raw(raw).expect("non-negative label")
}

fn state(raw: i32) -> StateId {
    StateId::from_raw(raw).expect("non-negative state id")
}

fn tr(ilabel: i32, olabel: i32, weight: f32, nextstate: i32) -> Tr {
    Tr::new(
        label(ilabel),
        label(olabel),
        Weight::new(weight),
        state(nextstate),
    )
}

/// Calls plain `fst::RmEpsilon` directly on `fst`, bypassing the epsilon-free
/// fast path.
fn reference_rm_epsilon(fst: &mut Fst, connect: bool, delta: f32) -> Result<(), String> {
    // SAFETY: `as_raw_handle_mut` returns a valid, exclusively borrowed pointer
    // to the handle owned by `fst` for the duration of this call, and the
    // handle is never moved out of its `UniquePtr`.
    let handle = unsafe { Pin::new_unchecked(&mut *fst.as_raw_handle_mut()) };
    openfst_sys::fst_rm_epsilon_reference(handle, connect, delta)
        .map_err(|exception| exception.what().to_owned())
}

/// Reports whether `fst` qualifies for the epsilon-free fast path using the
/// same scanner `rm_epsilon` runs.
fn is_fast_path_eligible(fst: &Fst) -> bool {
    // SAFETY: `as_raw_handle` returns a valid pointer for the lifetime of `fst`.
    let handle = unsafe { &*fst.as_raw_handle() };
    openfst_sys::fst_rm_epsilon_fast_eligible(handle).unwrap()
}

/// Asserts that `actual` and `expected` match bit-for-bit on states, arcs,
/// arc order, IEEE-754 weight bit patterns, epsilon counts, symbol tables,
/// cached properties, serialized `.fst` bytes, and full computed properties.
fn assert_bit_exact(actual: &Fst, expected: &Fst, context: &str) {
    assert_eq!(actual.start(), expected.start(), "{context}: start state");
    assert_eq!(
        actual.num_states(),
        expected.num_states(),
        "{context}: num_states"
    );
    assert_eq!(
        actual.known_properties().unwrap(),
        expected.known_properties().unwrap(),
        "{context}: known_properties"
    );
    assert!(
        equal(actual, expected, SHORTEST_DELTA).unwrap(),
        "{context}: fst::Equal failed"
    );
    for index in 0..actual.num_states() {
        let s = StateId::try_from(index).unwrap();
        assert_eq!(
            actual.final_weight(s).unwrap().value().to_bits(),
            expected.final_weight(s).unwrap().value().to_bits(),
            "{context}: state {index} final weight bits"
        );
        assert_eq!(
            actual.num_input_epsilons(s).unwrap(),
            expected.num_input_epsilons(s).unwrap(),
            "{context}: state {index} input epsilons"
        );
        assert_eq!(
            actual.num_output_epsilons(s).unwrap(),
            expected.num_output_epsilons(s).unwrap(),
            "{context}: state {index} output epsilons"
        );
        let actual_arcs: Vec<_> = actual
            .arcs(s)
            .unwrap()
            .map(|a| (a.ilabel, a.olabel, a.weight.value().to_bits(), a.nextstate))
            .collect();
        let expected_arcs: Vec<_> = expected
            .arcs(s)
            .unwrap()
            .map(|a| (a.ilabel, a.olabel, a.weight.value().to_bits(), a.nextstate))
            .collect();
        assert_eq!(actual_arcs, expected_arcs, "{context}: state {index} arcs");
    }
    assert_eq!(
        actual.input_symbols().unwrap(),
        expected.input_symbols().unwrap(),
        "{context}: input symbols"
    );
    assert_eq!(
        actual.output_symbols().unwrap(),
        expected.output_symbols().unwrap(),
        "{context}: output symbols"
    );
    assert_eq!(
        actual.write_bytes().unwrap(),
        expected.write_bytes().unwrap(),
        "{context}: serialized .fst bytes"
    );
    assert_eq!(
        actual.properties(),
        expected.properties(),
        "{context}: computed properties"
    );
}

fn check_rm_epsilon_parity(fst: &Fst, context: &str) {
    let mut actual = fst.clone();
    let mut expected = fst.clone();
    actual.rm_epsilon().unwrap();
    reference_rm_epsilon(&mut expected, true, SHORTEST_DELTA).unwrap();
    assert_bit_exact(&actual, &expected, &format!("{context} (rm_epsilon)"));

    for connect in [true, false] {
        let opts = RmEpsilonOptions::new().with_connect(connect);
        let mut actual = fst.clone();
        let mut expected = fst.clone();
        actual.rm_epsilon_with(&opts).unwrap();
        reference_rm_epsilon(&mut expected, connect, SHORTEST_DELTA).unwrap();
        assert_bit_exact(
            &actual,
            &expected,
            &format!("{context} (rm_epsilon_with connect={connect})"),
        );
    }
}

fn check_rm_epsilon_with_pruning_parity(
    fst: &Fst,
    connect: bool,
    weight_threshold: Option<Weight>,
    state_threshold: Option<usize>,
    delta: f32,
    context: &str,
) {
    let mut opts = RmEpsilonOptions::new()
        .with_connect(connect)
        .with_delta(delta);
    let mut prune_opts = PruneOptions::new().with_delta(delta);
    if let Some(weight) = weight_threshold {
        opts = opts.with_weight_threshold(weight);
        prune_opts = prune_opts.with_weight_threshold(weight);
    }
    if let Some(states) = state_threshold {
        opts = opts.with_state_threshold(states);
        prune_opts = prune_opts.with_state_threshold(states);
    }
    let pruning =
        weight_threshold.is_some_and(|w| w.value() < f32::INFINITY) || state_threshold.is_some();

    let mut actual = fst.clone();
    let mut expected = fst.clone();
    actual.rm_epsilon_with(&opts).unwrap();
    reference_rm_epsilon(&mut expected, connect || pruning, delta).unwrap();
    if pruning {
        expected.prune_with(&prune_opts).unwrap();
    }
    assert_bit_exact(&actual, &expected, context);
}

// --- unit tests --------------------------------------------------------------

#[test]
fn empty_and_startless_fsts_match_openfst() {
    let empty = Fst::new();
    check_rm_epsilon_parity(&empty, "empty");
    check_rm_epsilon_with_pruning_parity(
        &empty,
        false,
        Some(Weight::new(1.0)),
        Some(2),
        1e-4,
        "empty with thresholds",
    );

    // Non-empty FST whose start state was never set: RmEpsilon returns without
    // deleting states or modifying properties, and `properties()` must not
    // crash in OpenFST's `ComputeProperties` on its weighted arc.
    let mut startless = Fst::new();
    let s0 = startless.add_state();
    let s1 = startless.add_state();
    startless.set_final(s1, Weight::new(2.0)).unwrap();
    startless.add_arc(s0, tr(1, 2, 0.5, 1)).unwrap();
    let props = startless.properties();
    assert!(props.is_weighted());
    assert!(props.has_unweighted_cycles());
    assert!(!props.has_weighted_cycles());
    assert!(is_fast_path_eligible(&startless));
    check_rm_epsilon_parity(&startless, "startless");
    check_rm_epsilon_with_pruning_parity(
        &startless,
        false,
        Some(Weight::new(1.0)),
        None,
        SHORTEST_DELTA,
        "startless with weight threshold",
    );
}

#[test]
fn input_only_and_output_only_epsilons_match_openfst() {
    let mut fst = Fst::new();
    let s0 = fst.add_state();
    let s1 = fst.add_state();
    let s2 = fst.add_state();
    fst.set_start(s0).unwrap();
    fst.set_final(s2, Weight::new(0.25)).unwrap();
    fst.add_arc(s0, tr(0, 10, 1.0, 1)).unwrap();
    fst.add_arc(s0, tr(20, 0, 2.0, 1)).unwrap();
    fst.add_arc(s1, tr(3, 3, 0.0, 2)).unwrap();
    fst.add_arc(s1, tr(0, 4, 0.5, 2)).unwrap();
    let _ = fst.properties();
    assert!(is_fast_path_eligible(&fst));
    check_rm_epsilon_parity(&fst, "one-sided epsilons");
    check_rm_epsilon_with_pruning_parity(
        &fst,
        true,
        Some(Weight::new(0.5)),
        None,
        SHORTEST_DELTA,
        "one-sided epsilons pruned",
    );
}

#[test]
fn cached_properties_and_state_order_edge_cases_match_openfst() {
    // Non-acceptor arc on state 0, empty arcs on state 1 (final):
    // when kTopSorted is set, RmEpsilon expands state 1 then state 0 (leaving
    // kNotAcceptor set when connect=false); when kTopSorted is cleared and
    // start=0, RmEpsilon expands state 0 then state 1 (DeleteArcs(1) clears
    // kNotAcceptor when connect=false).
    let mut top_sorted = Fst::new();
    let s0 = top_sorted.add_state();
    let s1 = top_sorted.add_state();
    top_sorted.set_start(s0).unwrap();
    top_sorted.set_final(s1, Weight::ONE).unwrap();
    top_sorted.add_arc(s0, tr(1, 2, 0.5, 1)).unwrap();
    let _ = top_sorted.properties();
    assert!(top_sorted.known_properties().unwrap().is_top_sorted());
    check_rm_epsilon_parity(&top_sorted, "top-sorted non-acceptor");

    // Non-zero start state (start = 2 of 4 states), not top-sorted, with
    // non-acceptor arc on state 2 and no arcs on state 3.
    let mut nonzero_start = Fst::new();
    let states: Vec<_> = (0..4).map(|_| nonzero_start.add_state()).collect();
    nonzero_start.set_start(states[2]).unwrap();
    nonzero_start.set_final(states[0], Weight::ONE).unwrap();
    nonzero_start.add_arc(states[2], tr(1, 9, 0.5, 0)).unwrap();
    nonzero_start.add_arc(states[2], tr(2, 2, 1.0, 1)).unwrap();
    nonzero_start.add_arc(states[1], tr(3, 3, 0.25, 0)).unwrap();
    // State 3 is unreachable with no arcs.
    check_rm_epsilon_parity(&nonzero_start, "nonzero start raw");
    let _ = nonzero_start.properties();
    check_rm_epsilon_parity(&nonzero_start, "nonzero start precomputed");

    // Unreachable state with a backward arc while kAcyclic is known and
    // kTopSorted is not: with connect=true, RmEpsilon skips expanding the
    // unreachable state (never calling AddArc), so kAcyclic survives in
    // known_properties.
    let mut unreachable_back_arc = Fst::new();
    let u0 = unreachable_back_arc.add_state();
    let u1 = unreachable_back_arc.add_state();
    unreachable_back_arc.set_start(u0).unwrap();
    unreachable_back_arc.set_final(u0, Weight::ONE).unwrap();
    unreachable_back_arc.add_arc(u1, tr(1, 1, 0.0, 0)).unwrap();
    let _ = unreachable_back_arc.properties();
    assert!(unreachable_back_arc
        .known_properties()
        .unwrap()
        .is_acyclic());
    assert!(!unreachable_back_arc
        .known_properties()
        .unwrap()
        .is_top_sorted());
    check_rm_epsilon_parity(&unreachable_back_arc, "unreachable back arc");

    // Input-sorted and output-sorted FSTs: RmEpsilon reverses arcs and clears
    // kILabelSorted / kOLabelSorted in known_properties.
    let mut sorted = Fst::new();
    let a0 = sorted.add_state();
    let a1 = sorted.add_state();
    sorted.set_start(a0).unwrap();
    sorted.set_final(a1, Weight::ONE).unwrap();
    sorted.add_arc(a0, tr(1, 3, 0.5, 1)).unwrap();
    sorted.add_arc(a0, tr(2, 2, 1.0, 1)).unwrap();
    sorted.add_arc(a0, tr(3, 1, 1.5, 1)).unwrap();
    sorted.arc_sort(SortOrder::InputLabel).unwrap();
    assert!(sorted.known_properties().unwrap().is_input_label_sorted());
    check_rm_epsilon_parity(&sorted, "input-sorted");
    sorted.arc_sort(SortOrder::OutputLabel).unwrap();
    assert!(sorted.known_properties().unwrap().is_output_label_sorted());
    check_rm_epsilon_parity(&sorted, "output-sorted");
}

#[test]
fn disconnected_dead_ends_and_empty_language_match_openfst() {
    // Accessible dead end, unreachable cycle, and no final states at all.
    let mut no_finals = Fst::new();
    let s0 = no_finals.add_state();
    let _s1 = no_finals.add_state();
    let s2 = no_finals.add_state();
    no_finals.set_start(s0).unwrap();
    no_finals.add_arc(s0, tr(1, 1, 0.5, 1)).unwrap();
    no_finals.add_arc(s2, tr(2, 2, 0.5, 2)).unwrap();
    check_rm_epsilon_parity(&no_finals, "no final states");

    // Unreachable component that has an incoming edge from another unreachable
    // state (so `noneps_in` is true for one unreachable state and false for
    // the other, then `Connect` deletes both).
    let mut chain = Fst::new();
    let c0 = chain.add_state();
    let c1 = chain.add_state();
    let c2 = chain.add_state();
    let c3 = chain.add_state();
    chain.set_start(c0).unwrap();
    chain.set_final(c1, Weight::ONE).unwrap();
    chain.set_final(c3, Weight::ONE).unwrap();
    chain.add_arc(c0, tr(1, 1, 0.0, 1)).unwrap();
    chain.add_arc(c2, tr(2, 3, 1.0, 3)).unwrap();
    chain.add_arc(c3, tr(4, 5, 2.0, 2)).unwrap();
    check_rm_epsilon_parity(&chain, "unreachable component");
}

#[test]
fn special_weights_and_cycles_match_openfst() {
    // Negative zero (`-0.0`), `+inf` (`Weight::ZERO`) arc weights, negative
    // weights, and weighted/unweighted cycles (epsilon-free).
    let mut fst = Fst::new();
    let s0 = fst.add_state();
    let s1 = fst.add_state();
    let s2 = fst.add_state();
    fst.set_start(s0).unwrap();
    fst.set_final(s0, Weight::new(-0.0)).unwrap();
    fst.set_final(s2, Weight::new(-1.5)).unwrap();
    fst.add_arc(s0, tr(1, 1, -0.0, 1)).unwrap();
    fst.add_arc(s0, tr(2, 3, f32::INFINITY, 1)).unwrap();
    fst.add_arc(s1, tr(4, 4, -2.0, 0)).unwrap();
    fst.add_arc(s1, tr(5, 6, 0.0, 2)).unwrap();
    fst.add_arc(s2, tr(7, 7, 3.25, 2)).unwrap();
    check_rm_epsilon_parity(&fst, "negative zero, inf, negative cycle");
}

#[test]
fn duplicate_arcs_and_degree_boundary_match_openfst() {
    // Duplicate (ilabel, olabel, nextstate) at various positions must fall back
    // and merge weights via tropical Plus (minimum).
    let mut dup = Fst::new();
    let s0 = dup.add_state();
    let s1 = dup.add_state();
    dup.set_start(s0).unwrap();
    dup.set_final(s1, Weight::ONE).unwrap();
    dup.add_arc(s0, tr(1, 1, 5.0, 1)).unwrap();
    dup.add_arc(s0, tr(2, 2, 1.0, 1)).unwrap();
    dup.add_arc(s0, tr(1, 1, 0.25, 1)).unwrap();
    dup.add_arc(s0, tr(3, 3, 2.0, 1)).unwrap();
    assert!(!is_fast_path_eligible(&dup));
    check_rm_epsilon_parity(&dup, "duplicate arcs");

    // Exact boundary around the 32-arc scan limit: 32 distinct arcs (fast path),
    // 32 arcs with one duplicate (fallback), and 33 distinct arcs (fallback).
    for (count, duplicate_last, expect_fast) in
        [(32, false, true), (32, true, false), (33, false, false)]
    {
        let mut fan = Fst::new();
        let start = fan.add_state();
        let end = fan.add_state();
        fan.set_start(start).unwrap();
        fan.set_final(end, Weight::new(0.5)).unwrap();
        for i in 1..=count {
            let lbl = if duplicate_last && i == count { 1 } else { i };
            fan.add_arc(start, tr(lbl, lbl + 100, (count - i) as f32 * 0.25, 1))
                .unwrap();
        }
        assert_eq!(
            is_fast_path_eligible(&fan),
            expect_fast,
            "degree={count} duplicate_last={duplicate_last}"
        );
        check_rm_epsilon_parity(
            &fan,
            &format!("degree={count} duplicate_last={duplicate_last}"),
        );
    }
}

#[test]
fn symbol_tables_and_error_state_match_openfst() {
    let mut fst = Fst::new();
    let s0 = fst.add_state();
    let s1 = fst.add_state();
    fst.set_start(s0).unwrap();
    fst.set_final(s1, Weight::new(1.0)).unwrap();
    fst.add_arc(s0, tr(1, 2, 0.5, 1)).unwrap();
    fst.add_arc(s0, tr(2, 1, 1.5, 1)).unwrap();
    let isyms = SymbolTable::from_pairs([(label(0), "<eps>"), (label(1), "a"), (label(2), "b")]);
    let osyms = SymbolTable::from_pairs([(label(0), "<eps>"), (label(1), "x"), (label(2), "y")]);
    fst.set_input_symbols(Some(&isyms)).unwrap();
    fst.set_output_symbols(Some(&osyms)).unwrap();
    check_rm_epsilon_parity(&fst, "with symbol tables");

    // An FST already in the error state is refused cleanly by both rm_epsilon
    // and rm_epsilon_with (a failed minimize sets kError).
    let mut nondet = Fst::new();
    let n0 = nondet.add_state();
    let n1 = nondet.add_state();
    let n2 = nondet.add_state();
    nondet.set_start(n0).unwrap();
    nondet.set_final(n2, Weight::ONE).unwrap();
    nondet.add_arc(n0, tr(1, 1, 0.0, 1)).unwrap();
    nondet.add_arc(n0, tr(1, 1, 1.0, 2)).unwrap();
    nondet.add_arc(n1, tr(2, 2, 0.0, 2)).unwrap();
    assert!(nondet.minimize().is_err());
    assert!(nondet.properties().contains(Properties::ERROR));

    assert!(matches!(
        nondet.clone().rm_epsilon(),
        Err(Error::Operation {
            operation: Operation::RmEpsilon,
            ..
        })
    ));
    assert!(matches!(
        nondet.rm_epsilon_with(&RmEpsilonOptions::new().with_connect(false)),
        Err(Error::Operation {
            operation: Operation::RmEpsilon,
            ..
        })
    ));
}

#[test]
fn epsilon_on_unreachable_state_matches_openfst() {
    let mut fst = Fst::new();
    let s0 = fst.add_state();
    let s1 = fst.add_state();
    let s2 = fst.add_state();
    fst.set_start(s0).unwrap();
    fst.set_final(s1, Weight::ONE).unwrap();
    fst.add_arc(s0, tr(1, 2, 0.5, 1)).unwrap();
    fst.add_arc(s0, tr(3, 4, 1.5, 1)).unwrap();
    fst.add_arc(s2, tr(0, 0, 0.0, 2)).unwrap();
    assert!(!is_fast_path_eligible(&fst));
    check_rm_epsilon_parity(&fst, "unreachable epsilon self-loop");
}

// --- proptest parity ---------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum GraphKind {
    /// Epsilon-free with distinct `(ilabel, olabel, nextstate)` per state
    /// (exercises the fast path directly).
    EpsilonFreeUnique,
    /// Epsilon-free, allowing duplicate arcs and negative weights.
    EpsilonFreeWithDuplicates,
    /// Allows `(0, 0)` arcs with non-negative weights (exercises fallback).
    WithEpsilons,
    /// Epsilon-free with a high-degree state crossing the 32-arc boundary.
    HighDegree,
}

type RawArcSpec = (i32, i32, f32, usize);

#[derive(Clone, Debug)]
struct RandomFst {
    num_states: usize,
    start: Option<usize>,
    finals: Vec<Option<f32>>,
    arcs: Vec<Vec<RawArcSpec>>,
    prep: u8,
    all_non_negative: bool,
    expect_fast_path: bool,
}

impl RandomFst {
    fn build(&self) -> Fst {
        let mut fst = Fst::new();
        let states: Vec<_> = (0..self.num_states).map(|_| fst.add_state()).collect();
        if let Some(start) = self.start {
            fst.set_start(states[start]).unwrap();
        }
        for (index, final_weight) in self.finals.iter().enumerate() {
            if let Some(weight) = final_weight {
                fst.set_final(states[index], Weight::new(*weight)).unwrap();
            }
        }
        for (src, state_arcs) in self.arcs.iter().enumerate() {
            for &(ilabel, olabel, weight, dst) in state_arcs {
                fst.add_arc(
                    states[src],
                    Tr::new(
                        label(ilabel),
                        label(olabel),
                        Weight::new(weight),
                        states[dst],
                    ),
                )
                .unwrap();
            }
        }
        match self.prep {
            0 => {}
            1 => {
                let _ = fst.properties();
            }
            2 => fst.arc_sort(SortOrder::InputLabel).unwrap(),
            3 => fst.arc_sort(SortOrder::OutputLabel).unwrap(),
            _ => {
                if fst.start().is_some() {
                    let _ = fst.top_sort();
                }
            }
        }
        fst
    }
}

fn weight_strategy(allow_negative: bool) -> impl Strategy<Value = f32> {
    if allow_negative {
        prop_oneof![
            1 => Just(-0.0f32),
            1 => Just(0.0f32),
            1 => Just(f32::INFINITY),
            5 => -100.0f32..100.0f32,
        ]
        .boxed()
    } else {
        prop_oneof![
            1 => Just(-0.0f32),
            1 => Just(0.0f32),
            1 => Just(f32::INFINITY),
            5 => 0.0f32..100.0f32,
        ]
        .boxed()
    }
}

fn random_fst_strategy() -> impl Strategy<Value = RandomFst> {
    let kind = prop_oneof![
        3 => Just(GraphKind::EpsilonFreeUnique),
        2 => Just(GraphKind::EpsilonFreeWithDuplicates),
        2 => Just(GraphKind::WithEpsilons),
        1 => Just(GraphKind::HighDegree),
    ];
    (kind, 0usize..=8, 0u8..5).prop_flat_map(|(kind, num_states, prep)| {
        let allow_negative = !matches!(kind, GraphKind::WithEpsilons);
        let start = if num_states == 0 {
            Just(None).boxed()
        } else {
            prop_oneof![
                1 => Just(None),
                5 => (0..num_states).prop_map(Some),
            ]
            .boxed()
        };
        let finals = prop::collection::vec(
            prop::option::of(weight_strategy(allow_negative)),
            num_states,
        );
        let arcs_per_state: Vec<BoxedStrategy<Vec<RawArcSpec>>> = (0..num_states)
            .map(|state_idx| {
                let max_arcs = match kind {
                    GraphKind::HighDegree if state_idx == 0 => 36,
                    _ => 6,
                };
                let min_arcs = match kind {
                    GraphKind::HighDegree if state_idx == 0 => 30,
                    _ => 0,
                };
                let label_upper = match kind {
                    GraphKind::HighDegree => 12,
                    _ => 3,
                };
                let arc = (
                    0i32..=label_upper,
                    0i32..=label_upper,
                    weight_strategy(allow_negative),
                    0..num_states,
                )
                    .prop_map(move |(mut ilabel, olabel, weight, dst)| {
                        if !matches!(kind, GraphKind::WithEpsilons) && ilabel == 0 && olabel == 0 {
                            ilabel = 1;
                        }
                        (ilabel, olabel, weight, dst)
                    });
                prop::collection::vec(arc, min_arcs..=max_arcs)
                    .prop_map(move |mut list| {
                        if matches!(kind, GraphKind::EpsilonFreeUnique) {
                            let mut seen = BTreeSet::new();
                            list.retain(|&(i, o, _, d)| seen.insert((i, o, d)));
                        }
                        list
                    })
                    .boxed()
            })
            .collect();
        (start, finals, arcs_per_state).prop_map(move |(start, finals, arcs)| {
            let all_non_negative = finals.iter().flatten().all(|&w| w >= 0.0)
                && arcs.iter().flatten().all(|&(_, _, w, _)| w >= 0.0);
            RandomFst {
                num_states,
                start,
                finals,
                arcs,
                prep,
                all_non_negative,
                expect_fast_path: matches!(kind, GraphKind::EpsilonFreeUnique),
            }
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn rm_epsilon_matches_openfst_on_random_fsts(spec in random_fst_strategy()) {
        let fst = spec.build();
        if spec.expect_fast_path {
            prop_assert!(is_fast_path_eligible(&fst));
        }
        check_rm_epsilon_parity(&fst, "random fst");

        if spec.all_non_negative {
            check_rm_epsilon_with_pruning_parity(
                &fst,
                true,
                Some(Weight::new(2.0)),
                None,
                SHORTEST_DELTA,
                "random fst weight threshold",
            );
            check_rm_epsilon_with_pruning_parity(
                &fst,
                false,
                Some(Weight::new(1.5)),
                Some(3),
                1e-4,
                "random fst weight+state thresholds connect=false",
            );
            check_rm_epsilon_with_pruning_parity(
                &fst,
                true,
                None,
                Some(2),
                SHORTEST_DELTA,
                "random fst state threshold",
            );
        }
    }
}

// --- n_best parity on epsilon-free, duplicate, disconnected & mixed lattices -

type LatticeArcSpec = (i32, i32, u8, usize);

#[derive(Clone, Debug)]
struct AcyclicLattice {
    arcs: Vec<Vec<LatticeArcSpec>>,
    finals: Vec<Option<u8>>,
    add_unreachable: bool,
}

impl AcyclicLattice {
    fn build(&self) -> Fst {
        let mut fst = Fst::new();
        let states: Vec<_> = (0..self.arcs.len()).map(|_| fst.add_state()).collect();
        fst.set_start(states[0]).unwrap();
        for (index, final_half) in self.finals.iter().enumerate() {
            if let Some(half) = final_half {
                fst.set_final(states[index], Weight::new(f32::from(*half) * 0.5))
                    .unwrap();
            }
        }
        for (src, state_arcs) in self.arcs.iter().enumerate() {
            for &(ilabel, olabel, half, dst) in state_arcs {
                fst.add_arc(
                    states[src],
                    Tr::new(
                        label(ilabel),
                        label(olabel),
                        Weight::new(f32::from(half) * 0.5),
                        states[dst],
                    ),
                )
                .unwrap();
            }
        }
        if self.add_unreachable {
            let dead = fst.add_state();
            fst.set_final(dead, Weight::ONE).unwrap();
            fst.add_arc(dead, tr(1, 2, 0.5, dead.raw())).unwrap();
        }
        fst
    }
}

fn acyclic_lattice_strategy() -> impl Strategy<Value = AcyclicLattice> {
    (2usize..=6, any::<bool>(), any::<bool>()).prop_flat_map(
        |(num_states, allow_epsilons, add_unreachable)| {
            let states: Vec<BoxedStrategy<Vec<LatticeArcSpec>>> = (0..num_states)
                .map(|index| {
                    if index + 1 == num_states {
                        Just(Vec::new()).boxed()
                    } else {
                        let arc = (0i32..=3, 0i32..=3, 0u8..=6, (index + 1)..num_states).prop_map(
                            move |(mut ilabel, olabel, half, dst)| {
                                if !allow_epsilons && ilabel == 0 && olabel == 0 {
                                    ilabel = 1;
                                }
                                (ilabel, olabel, half, dst)
                            },
                        );
                        prop::collection::vec(arc, 0..=4).boxed()
                    }
                })
                .collect();
            let finals = prop::collection::vec(prop::option::of(0u8..=6), num_states);
            (states, finals).prop_map(move |(arcs, finals)| AcyclicLattice {
                arcs,
                finals,
                add_unreachable,
            })
        },
    )
}

fn label_pairs(path: &Path) -> Vec<(Label, Label)> {
    path.iter()
        .filter(|tr| !(tr.ilabel.is_epsilon() && tr.olabel.is_epsilon()))
        .map(|tr| (tr.ilabel, tr.olabel))
        .collect()
}

fn sequence_weights(paths: &[Path]) -> BTreeMap<Vec<(Label, Label)>, f32> {
    let mut map = BTreeMap::new();
    for path in paths {
        let weight = path.weight().value();
        map.entry(label_pairs(path))
            .and_modify(|best: &mut f32| *best = best.min(weight))
            .or_insert(weight);
    }
    map
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn n_best_matches_reference_on_random_lattices(
        lattice in acyclic_lattice_strategy(),
        n in 1usize..=6,
        prune_half in prop::option::of(0u8..=8),
    ) {
        let fst = lattice.build();
        let mut options = NBestOptions::new();
        if let Some(half) = prune_half {
            options = options.with_prune_threshold(Weight::new(f32::from(half) * 0.5));
        }

        let search = NBestSearch::try_new(&fst, &options).unwrap();
        let best = search.best().unwrap();
        let found = search.paths(n).unwrap();

        // Build the exact reference lattice with plain `fst::RmEpsilon` (after
        // the same prune when requested) and verify `NBestSearch::best()`
        // agrees on the exact best path and weight. Equal-weight tie-breaking
        // matches because `rm_epsilon` preserves exact arc order and OpenFST's
        // `Encode` does not reorder arcs.
        let mut reference_lattice = fst.clone();
        if let Some(threshold) = options.prune_threshold() {
            reference_lattice.prune(threshold).unwrap();
        }
        reference_rm_epsilon(&mut reference_lattice, true, SHORTEST_DELTA).unwrap();
        let reference_best = shortest_path(&reference_lattice).unwrap();
        prop_assert_eq!(best.is_some(), reference_best.is_some());
        if let (Some(actual_best), Some(expected_best)) = (&best, &reference_best) {
            prop_assert_eq!(label_pairs(actual_best), label_pairs(expected_best));
            prop_assert_eq!(
                actual_best.weight().value().to_bits(),
                expected_best.weight().value().to_bits()
            );
        }

        // Verify `n_best` matches exhaustive enumeration of the reference
        // lattice (distinct sequences, non-decreasing weights, top-n weights).
        let all = enumerate_paths(&reference_lattice, None).unwrap();
        let exhaustive = sequence_weights(&all);
        let mut sorted_weights: Vec<f32> = exhaustive.values().copied().collect();
        sorted_weights.sort_by(f32::total_cmp);

        prop_assert_eq!(found.len(), n.min(exhaustive.len()));
        let mut seen = BTreeSet::new();
        for path in &found {
            let seq = label_pairs(path);
            prop_assert!(seen.insert(seq.clone()));
            prop_assert_eq!(exhaustive.get(&seq).copied(), Some(path.weight().value()));
        }
        let returned_weights: Vec<f32> = found.iter().map(|p| p.weight().value()).collect();
        let expected_top: Vec<f32> = sorted_weights.into_iter().take(n).collect();
        prop_assert_eq!(&returned_weights, &expected_top);

        // Without pruning, also compare against a clone forced onto the
        // `fst::RmEpsilon` fallback via an unreachable `(0, 0)` self-loop.
        if prune_half.is_none() {
            let mut forced_fallback = fst.clone();
            let extra = forced_fallback.add_state();
            forced_fallback.add_arc(extra, tr(0, 0, 0.0, extra.raw())).unwrap();
            let fallback_search = NBestSearch::try_new(&forced_fallback, &options).unwrap();
            let fallback_best = fallback_search.best().unwrap();
            prop_assert_eq!(
                best.as_ref().map(|p| (label_pairs(p), p.weight().value().to_bits())),
                fallback_best.as_ref().map(|p| (label_pairs(p), p.weight().value().to_bits()))
            );
            let fallback_paths = n_best(&forced_fallback, n, &options).unwrap();
            prop_assert_eq!(fallback_paths.len(), found.len());
            let fallback_weights: Vec<f32> =
                fallback_paths.iter().map(|p| p.weight().value()).collect();
            prop_assert_eq!(&fallback_weights, &expected_top);
        }
    }
}
