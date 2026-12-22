//! The Tier-1 algorithms and their option structs: rational and set
//! operations, determinization, minimization, pushing, equivalence tests,
//! transformation and mapping, search and sampling. Each test checks the
//! language or the shape of the result against what OpenFST 1.8.5 defines,
//! and that the argument checks fire before OpenFST runs.

use std::collections::BTreeSet;

use openfst::{
    arc_map, compose, compose_with_options, decode, determinize, difference, encode,
    enumerate_paths, equal, equivalent, intersect, isomorphic, prune, push, rand_gen, reverse,
    shortest_distance, shortest_path, shortest_path_fst, ArcMapKind, ClosureType, ComposeFilter,
    ComposeOptions, DeterminizeOptions, DeterminizeType, EncodeFlags, EncodeTable, Error, Fst,
    FstView, Label, LinearFst, MinimizeOptions, Operation, PruneOptions, PushOptions,
    RandArcSelector, RandGenOptions, ReweightType, RmEpsilonOptions, ShortestDistanceOptions,
    ShortestPathOptions, SortOrder, StateId, SymbolTable, Tr, Weight,
};
use static_assertions::{assert_impl_all, assert_not_impl_any};

assert_impl_all!(EncodeTable: Send, std::fmt::Debug);
assert_not_impl_any!(EncodeTable: Sync);
assert_impl_all!(ComposeOptions: Copy, Eq, std::hash::Hash, Default);
assert_impl_all!(
    DeterminizeOptions: Copy, Default, std::fmt::Debug, PartialEq
);
assert_impl_all!(RandGenOptions: Copy, Eq, std::hash::Hash, Default);
assert_impl_all!(ArcMapKind: Copy, std::fmt::Debug, PartialEq);
assert_impl_all!(EncodeFlags: Copy, Eq, std::hash::Hash);

fn label(raw: i32) -> Label {
    Label::from_raw(raw).expect("a non-negative label")
}

fn state(raw: i32) -> StateId {
    StateId::from_raw(raw).expect("a non-negative state id")
}

fn tr(ilabel: i32, olabel: i32, weight: f32, nextstate: i32) -> Tr {
    Tr::new(
        label(ilabel),
        label(olabel),
        Weight::new(weight),
        state(nextstate),
    )
}

/// The linear acceptor of `bytes`.
fn acceptor(bytes: &[u8]) -> Fst {
    LinearFst::from_bytes(bytes).unwrap().to_fst().unwrap()
}

/// The linear acceptor of `bytes` with the given arc weights.
fn weighted_acceptor(bytes: &[u8], weights: &[f32]) -> Fst {
    assert_eq!(bytes.len(), weights.len());
    let mut fst = Fst::new();
    let mut current = fst.add_state();
    fst.set_start(current).unwrap();
    for (&byte, &weight) in bytes.iter().zip(weights) {
        let next = fst.add_state();
        fst.add_arc(current, tr(byte.into(), byte.into(), weight, next.raw()))
            .unwrap();
        current = next;
    }
    fst.set_final(current, Weight::ONE).unwrap();
    fst
}

/// A non-deterministic five-state acceptor of "ab" by two paths, of
/// weights 1 (through state 1) and 5 (through state 2), and of "ac" by one
/// path of weight 2 (through state 4); state 3 is the only final state.
fn nondeterministic() -> Fst {
    let mut fst = Fst::new();
    let s0 = fst.add_state();
    let s1 = fst.add_state();
    let s2 = fst.add_state();
    let s3 = fst.add_state();
    let s4 = fst.add_state();
    fst.set_start(s0).unwrap();
    fst.set_final(s3, Weight::ONE).unwrap();
    fst.add_arc(s0, tr(b'a'.into(), b'a'.into(), 1.0, s1.raw()))
        .unwrap();
    fst.add_arc(s0, tr(b'a'.into(), b'a'.into(), 5.0, s2.raw()))
        .unwrap();
    fst.add_arc(s0, tr(b'a'.into(), b'a'.into(), 2.0, s4.raw()))
        .unwrap();
    fst.add_arc(s1, tr(b'b'.into(), b'b'.into(), 0.0, s3.raw()))
        .unwrap();
    fst.add_arc(s2, tr(b'b'.into(), b'b'.into(), 0.0, s3.raw()))
        .unwrap();
    fst.add_arc(s4, tr(b'c'.into(), b'c'.into(), 0.0, s3.raw()))
        .unwrap();
    fst
}

/// Every accepted string of an acyclic FST with its path weight, as
/// `(input bytes, output bytes, weight)`, epsilons left out.
fn language(fst: &(impl FstView + ?Sized)) -> BTreeSet<(Vec<u8>, Vec<u8>, String)> {
    let bytes = |labels: &mut dyn Iterator<Item = Label>| -> Vec<u8> {
        labels
            .filter(|label| !label.is_epsilon())
            .filter_map(Label::as_byte)
            .collect()
    };
    enumerate_paths(fst, None)
        .unwrap()
        .iter()
        .map(|path| {
            (
                bytes(&mut path.input_labels()),
                bytes(&mut path.output_labels()),
                path.weight().to_string(),
            )
        })
        .collect()
}

fn accepts(fst: &Fst, input: &[u8]) -> bool {
    let mut sorted = fst.clone();
    sorted.arc_sort(SortOrder::InputLabel).unwrap();
    let lattice = compose(&acceptor(input), &sorted).unwrap();
    shortest_path(&lattice).unwrap().is_some()
}

fn sorted(mut fst: Fst) -> Fst {
    fst.arc_sort(SortOrder::InputLabel).unwrap();
    fst
}

fn assert_operation(result: Result<impl std::fmt::Debug, Error>, operation: Operation) {
    match result {
        Err(Error::Operation { operation: got, .. }) => assert_eq!(got, operation),
        other => panic!("expected an {operation} error, got {other:?}"),
    }
}

// --- rational operations --------------------------------------------------------------

#[test]
fn union_concat_closure_and_reverse_build_the_expected_languages() {
    let mut union = acceptor(b"ab");
    union.union(&acceptor(b"cd")).unwrap();
    assert_eq!(
        union.num_states(),
        6,
        "the start state has no incoming arc, so no new start state is needed"
    );
    union.rm_epsilon().unwrap();
    assert_eq!(
        language(&union),
        [b"ab".to_vec(), b"cd".to_vec()]
            .into_iter()
            .map(|word| (word.clone(), word, "0".to_owned()))
            .collect()
    );

    let mut concat = acceptor(b"ab");
    concat.concat(&acceptor(b"cd")).unwrap();
    concat.rm_epsilon().unwrap();
    assert_eq!(
        language(&concat),
        BTreeSet::from([(b"abcd".to_vec(), b"abcd".to_vec(), "0".to_owned())])
    );

    let mut star = acceptor(b"ab");
    star.closure(ClosureType::Star).unwrap();
    assert!(star.properties().is_cyclic());
    assert!(accepts(&star, b""));
    assert!(accepts(&star, b"abab"));
    assert!(!accepts(&star, b"aba"));
    let mut plus = acceptor(b"ab");
    plus.closure(ClosureType::Plus).unwrap();
    assert!(!accepts(&plus, b""));
    assert!(accepts(&plus, b"ab"));
    assert!(accepts(&plus, b"ababab"));

    let reversed = reverse(&acceptor(b"abc")).unwrap();
    assert_eq!(
        reversed.num_states(),
        5,
        "a superinitial state is always added"
    );
    assert!(accepts(&reversed, b"cba"));
    assert!(!accepts(&reversed, b"abc"));

    let mut incompatible = acceptor(b"ab");
    incompatible
        .set_input_symbols(Some(&SymbolTable::from_pairs([(label(97), "a")])))
        .unwrap();
    let mut other = acceptor(b"cd");
    other
        .set_input_symbols(Some(&SymbolTable::from_pairs([(label(97), "x")])))
        .unwrap();
    assert_operation(incompatible.clone().union(&other), Operation::Union);
    assert_operation(incompatible.clone().concat(&other), Operation::Concat);
}

// --- composition and set operations ---------------------------------------------------

#[test]
fn compose_options_intersect_and_difference() {
    let options = ComposeOptions::new()
        .with_connect(false)
        .with_filter(ComposeFilter::Sequence);
    assert!(!options.connect());
    assert_eq!(options.filter(), ComposeFilter::Sequence);
    assert_eq!(ComposeOptions::default(), ComposeOptions::new());

    let input = acceptor(b"ab");
    let grammar = sorted(nondeterministic());
    let plain = compose(&input, &grammar).unwrap();
    for filter in [
        ComposeFilter::Auto,
        ComposeFilter::Sequence,
        ComposeFilter::AltSequence,
        ComposeFilter::Match,
        ComposeFilter::NoMatch,
        ComposeFilter::Null,
        ComposeFilter::Trivial,
    ] {
        let composed =
            compose_with_options(&input, &grammar, &ComposeOptions::new().with_filter(filter))
                .unwrap();
        assert_eq!(language(&composed), language(&plain), "{filter:?}");
    }
    let unconnected =
        compose_with_options(&input, &grammar, &ComposeOptions::new().with_connect(false)).unwrap();
    assert!(unconnected.num_states() >= plain.num_states());

    let both = intersect(&acceptor(b"ab"), &sorted(nondeterministic())).unwrap();
    assert_eq!(
        language(&both),
        BTreeSet::from([
            (b"ab".to_vec(), b"ab".to_vec(), "1".to_owned()),
            (b"ab".to_vec(), b"ab".to_vec(), "5".to_owned()),
        ])
    );
    let neither = intersect(&acceptor(b"ad"), &sorted(nondeterministic())).unwrap();
    assert!(neither.is_empty());

    let only_left = difference(&sorted(nondeterministic()), &sorted(acceptor(b"ab"))).unwrap();
    assert_eq!(
        language(&only_left),
        BTreeSet::from([(b"ac".to_vec(), b"ac".to_vec(), "2".to_owned())])
    );
    let nothing = difference(&acceptor(b"ab"), &sorted(acceptor(b"ab"))).unwrap();
    assert!(nothing.is_empty());

    let mut transducer = Fst::new();
    let s0 = transducer.add_state();
    let s1 = transducer.add_state();
    transducer.set_start(s0).unwrap();
    transducer.set_final(s1, Weight::ONE).unwrap();
    transducer
        .add_arc(s0, tr(b'a'.into(), b'x'.into(), 0.0, s1.raw()))
        .unwrap();
    assert_operation(
        intersect(&transducer, &sorted(acceptor(b"a"))),
        Operation::Intersect,
    );
    assert_operation(
        difference(&transducer, &sorted(acceptor(b"a"))),
        Operation::Difference,
    );
}

// --- optimization and equivalence -------------------------------------------------------

#[test]
fn determinize_minimize_and_equivalence() {
    let options = DeterminizeOptions::new()
        .with_delta(1e-3)
        .with_weight_threshold(Weight::new(4.0))
        .with_state_threshold(10)
        .with_subsequential_label(label(1000))
        .with_determinize_type(DeterminizeType::Disambiguate)
        .with_increment_subsequential_label(true);
    assert_eq!(options.delta(), 1e-3);
    assert_eq!(options.weight_threshold(), Some(Weight::new(4.0)));
    assert_eq!(options.state_threshold(), Some(10));
    assert_eq!(options.subsequential_label(), label(1000));
    assert_eq!(options.determinize_type(), DeterminizeType::Disambiguate);
    assert!(options.increment_subsequential_label());
    assert_eq!(DeterminizeOptions::default(), DeterminizeOptions::new());

    let input = nondeterministic();
    let det = determinize(&input, &DeterminizeOptions::new()).unwrap();
    assert!(det.properties().is_input_deterministic());
    assert_eq!(language(&det).len(), 2, "ab (weight 1) and ac (weight 2)");
    assert_eq!(
        shortest_path(&det).unwrap().unwrap().weight(),
        Weight::new(1.0)
    );
    let pruned = determinize(
        &input,
        &DeterminizeOptions::new().with_weight_threshold(Weight::new(0.5)),
    )
    .unwrap();
    assert_eq!(language(&pruned).len(), 1, "only the best path survives");

    let mut minimized = det.clone();
    minimized.minimize().unwrap();
    assert!(minimized.num_states() <= det.num_states());
    assert_eq!(language(&minimized), language(&det));
    assert!(equivalent(&minimized, &det, 1e-6).unwrap());
    assert!(!equivalent(&minimized, &acceptor(b"ab"), 1e-6).unwrap());
    assert_operation(equivalent(&input, &det, 1e-6), Operation::Equivalent);
    assert_operation(equivalent(&det, &det, 0.0), Operation::Equivalent);
    assert_operation(equivalent(&det, &det, f32::NAN), Operation::Equivalent);

    // A refused minimization leaves OpenFST's error bit set, as every
    // failed in-place operation does; each attempt gets a fresh FST.
    let mut refused = nondeterministic();
    assert_operation(refused.minimize(), Operation::Minimize);
    assert_operation(refused.minimize(), Operation::Minimize);
    let mut nondet = nondeterministic();
    assert_operation(
        nondet.minimize_with(&MinimizeOptions::new().with_delta(-1.0)),
        Operation::Minimize,
    );
    nondet
        .minimize_with(&MinimizeOptions::new().with_allow_nondet(true))
        .unwrap();
    assert_eq!(language(&nondet), language(&nondeterministic()));
    assert_eq!(MinimizeOptions::default().delta(), 1e-6);
    assert!(!MinimizeOptions::default().allow_nondet());

    assert_operation(
        determinize(&input, &DeterminizeOptions::new().with_delta(0.0)),
        Operation::Determinize,
    );
    assert_eq!(
        determinize(
            &input,
            &DeterminizeOptions::new().with_weight_threshold(Weight::NO_WEIGHT)
        )
        .err(),
        Some(Error::InvalidWeight)
    );
    assert_operation(
        determinize(
            &input,
            &DeterminizeOptions::new().with_state_threshold(usize::MAX),
        ),
        Operation::Determinize,
    );
}

#[test]
fn push_moves_weights_and_keeps_path_totals() {
    let options = PushOptions::new()
        .with_push_weights(true)
        .with_push_labels(true)
        .with_reweight_type(ReweightType::ToFinal)
        .with_delta(1e-4)
        .with_remove_total_weight(true)
        .with_remove_common_affix(true);
    assert!(options.push_weights());
    assert!(options.push_labels());
    assert_eq!(options.reweight_type(), ReweightType::ToFinal);
    assert_eq!(options.delta(), 1e-4);
    assert!(options.remove_total_weight());
    assert!(options.remove_common_affix());
    assert_eq!(
        PushOptions::default().reweight_type(),
        ReweightType::ToInitial
    );

    let input = weighted_acceptor(b"ab", &[1.0, 3.0]);
    let to_initial = push(&input, &PushOptions::new()).unwrap();
    assert_eq!(
        shortest_path(&to_initial).unwrap().unwrap().weight(),
        Weight::new(4.0),
        "pushing keeps the path weight"
    );
    let start = to_initial.start().unwrap();
    let first: Vec<Tr> = to_initial.arcs(start).unwrap().collect();
    assert_eq!(first.len(), 1);
    assert_eq!(
        first[0].weight,
        Weight::new(4.0),
        "all the weight moved to the front"
    );

    let to_final = push(
        &input,
        &PushOptions::new().with_reweight_type(ReweightType::ToFinal),
    )
    .unwrap();
    assert_eq!(
        shortest_path(&to_final).unwrap().unwrap().weight(),
        Weight::new(4.0)
    );

    let normalized = push(&input, &PushOptions::new().with_remove_total_weight(true)).unwrap();
    assert_eq!(
        shortest_path(&normalized).unwrap().unwrap().weight(),
        Weight::ONE
    );

    let labels = push(
        &input,
        &PushOptions::new()
            .with_push_weights(false)
            .with_push_labels(true),
    )
    .unwrap();
    assert_eq!(language(&labels), language(&input));

    assert_operation(
        push(&input, &PushOptions::new().with_delta(f32::INFINITY)),
        Operation::Push,
    );
}

/// A deterministic two-state FST whose start state has a self-loop of
/// weight -1e38: the shortest distances overflow to -inf, which OpenFST
/// reports as `NoWeight`. With `olabel` equal to the input labels it is a
/// weighted acceptor, otherwise a transducer.
fn diverging_negative_cycle(transducer: bool) -> Fst {
    let mut fst = Fst::new();
    let start = fst.add_state();
    let end = fst.add_state();
    fst.set_start(start).unwrap();
    fst.set_final(end, Weight::ONE).unwrap();
    let olabel = |ilabel: i32| if transducer { ilabel + 10 } else { ilabel };
    fst.add_arc(start, tr(1, olabel(1), -1e38, start.raw()))
        .unwrap();
    fst.add_arc(start, tr(2, olabel(2), 0.0, end.raw()))
        .unwrap();
    fst
}

#[test]
fn minimize_and_push_refuse_diverging_negative_cycles() {
    // `fst::Minimize` weight-pushes a weighted acceptor or a transducer
    // before partitioning; the diverging distances would otherwise turn
    // into NaN arc weights and reach `ArcSort`. The bridge checks the
    // distances first, so the result is an error, not a crash.
    for transducer in [false, true] {
        let mut fst = diverging_negative_cycle(transducer);
        assert_operation(fst.minimize(), Operation::Minimize);
        let mut fst = diverging_negative_cycle(transducer);
        assert_operation(
            fst.minimize_with(&MinimizeOptions::new()),
            Operation::Minimize,
        );
    }

    // Combined weight and label pushing reweights too, in either direction.
    let fst = diverging_negative_cycle(false);
    for reweight_type in [ReweightType::ToInitial, ReweightType::ToFinal] {
        let options = PushOptions::new()
            .with_push_weights(true)
            .with_push_labels(true)
            .with_reweight_type(reweight_type);
        assert_operation(push(&fst, &options), Operation::Push);
    }
}

#[test]
fn isomorphic_and_equal_compare_structure() {
    let original = nondeterministic();
    let mut permuted = original.clone();
    permuted
        .state_sort(&[state(4), state(3), state(2), state(1), state(0)])
        .unwrap();
    assert_eq!(permuted.start(), Some(state(4)));
    assert!(isomorphic(&original, &permuted, 1e-6).unwrap());
    assert!(!equal(&original, &permuted, 1e-6).unwrap());
    assert!(equal(&original, &original.clone(), 1e-6).unwrap());
    assert!(!isomorphic(&original, &acceptor(b"ab"), 1e-6).unwrap());

    let mut heavier = original.clone();
    heavier
        .set_arc(state(1), 0, tr(b'b'.into(), b'b'.into(), 0.5, 3))
        .unwrap();
    assert!(!equal(&original, &heavier, 1e-6).unwrap());
    assert!(equal(&original, &heavier, 1.0).unwrap());
    assert_operation(equal(&original, &heavier, -1.0), Operation::Equal);
    assert_operation(isomorphic(&original, &heavier, 0.0), Operation::Isomorphic);
}

// --- transformation and mapping -------------------------------------------------------

#[test]
fn invert_top_sort_and_state_sort() {
    let mut transducer = Fst::new();
    let s0 = transducer.add_state();
    let s1 = transducer.add_state();
    transducer.set_start(s0).unwrap();
    transducer.set_final(s1, Weight::ONE).unwrap();
    transducer
        .add_arc(s0, tr(b'a'.into(), b'x'.into(), 0.5, s1.raw()))
        .unwrap();
    let input = SymbolTable::from_pairs([(label(97), "a")]);
    let output = SymbolTable::from_pairs([(label(120), "x")]);
    transducer.set_input_symbols(Some(&input)).unwrap();
    transducer.set_output_symbols(Some(&output)).unwrap();
    transducer.invert().unwrap();
    let arc = transducer.arcs(s0).unwrap().next().unwrap();
    assert_eq!((arc.ilabel, arc.olabel), (label(120), label(97)));
    assert_eq!(transducer.input_symbols().unwrap().unwrap(), output);
    assert_eq!(transducer.output_symbols().unwrap().unwrap(), input);

    // A chain numbered backwards: 2 -> 1 -> 0.
    let mut backwards = Fst::new();
    backwards.add_states(3).unwrap();
    backwards.set_start(state(2)).unwrap();
    backwards.set_final(state(0), Weight::ONE).unwrap();
    backwards
        .add_arc(state(2), tr(b'a'.into(), b'a'.into(), 0.0, 1))
        .unwrap();
    backwards
        .add_arc(state(1), tr(b'b'.into(), b'b'.into(), 0.0, 0))
        .unwrap();
    assert!(backwards.top_sort().unwrap());
    assert_eq!(backwards.start(), Some(state(0)));
    assert!(backwards.properties().is_top_sorted());
    assert_eq!(
        language(&backwards),
        BTreeSet::from([(b"ab".to_vec(), b"ab".to_vec(), "0".to_owned())])
    );
    let mut cyclic = acceptor(b"ab");
    cyclic.closure(ClosureType::Plus).unwrap();
    assert!(!cyclic.top_sort().unwrap());

    let mut chain = acceptor(b"ab");
    assert_operation(
        chain.state_sort(&[state(0), state(1)]),
        Operation::StateSort,
    );
    assert_operation(
        chain.state_sort(&[state(0), state(1), state(1)]),
        Operation::StateSort,
    );
    assert_eq!(
        chain.state_sort(&[state(0), state(1), state(7)]),
        Err(Error::InvalidState { state: state(7) })
    );
    chain.state_sort(&[state(2), state(0), state(1)]).unwrap();
    assert_eq!(chain.start(), Some(state(2)));
    assert!(chain.is_final(state(1)).unwrap());
    assert_eq!(
        language(&chain),
        BTreeSet::from([(b"ab".to_vec(), b"ab".to_vec(), "0".to_owned())])
    );
}

#[test]
fn relabel_by_pairs_and_by_tables() {
    let mut fst = acceptor(b"ab");
    fst.relabel(&[(label(97), label(1))], &[(label(98), label(2))])
        .unwrap();
    assert_eq!(
        language(&fst),
        BTreeSet::from([(vec![1, 98], vec![97, 2], "0".to_owned())])
    );

    let old = SymbolTable::from_pairs([(label(0), "<eps>"), (label(97), "a"), (label(98), "b")]);
    let new = SymbolTable::from_pairs([(label(0), "<eps>"), (label(1), "a"), (label(2), "b")]);
    let mut fst = acceptor(b"ab");
    fst.set_input_symbols(Some(&old)).unwrap();
    fst.set_output_symbols(Some(&old)).unwrap();
    fst.relabel_with_tables(Some(&new), None).unwrap();
    assert_eq!(
        language(&fst),
        BTreeSet::from([(vec![1, 2], vec![97, 98], "0".to_owned())])
    );
    assert_eq!(fst.input_symbols().unwrap().unwrap(), new);
    assert_eq!(fst.output_symbols().unwrap().unwrap(), old);

    let missing = SymbolTable::from_pairs([(label(0), "<eps>"), (label(1), "a")]);
    let before = language(&fst);
    assert_operation(
        fst.relabel_with_tables(None, Some(&missing)),
        Operation::Relabel,
    );
    assert_eq!(language(&fst), before, "nothing changed");
    assert_eq!(fst.output_symbols().unwrap().unwrap(), old);

    let mut untabled = acceptor(b"ab");
    untabled
        .relabel_with_tables(Some(&new), Some(&new))
        .unwrap();
    assert_eq!(language(&untabled), language(&acceptor(b"ab")));
    assert!(untabled.input_symbols().unwrap().is_none());
}

#[test]
fn encode_and_decode_round_trip() {
    assert!(EncodeFlags::LABELS.encode_labels());
    assert!(!EncodeFlags::LABELS.encode_weights());
    assert!(EncodeFlags::BOTH.encode_weights());
    assert_eq!(EncodeFlags::new(false, true), EncodeFlags::WEIGHTS);

    let mut original = nondeterministic();
    original
        .set_arc(state(0), 0, tr(b'a'.into(), b'x'.into(), 1.0, 1))
        .unwrap();
    original
        .set_input_symbols(Some(&SymbolTable::from_pairs([(label(97), "a")])))
        .unwrap();
    for flags in [EncodeFlags::LABELS, EncodeFlags::WEIGHTS, EncodeFlags::BOTH] {
        let (encoded, table) = encode(&original, flags).unwrap();
        assert_eq!(table.flags(), flags);
        assert!(format!("{table:?}").contains("EncodeTable"));
        let properties = encoded.properties();
        if flags.encode_labels() {
            assert!(properties.is_acceptor(), "{flags:?}");
        }
        if flags.encode_weights() {
            assert!(properties.is_unweighted(), "{flags:?}");
        }
        assert!(
            encoded.input_symbols().unwrap().is_none(),
            "tables move into the mapper"
        );
        let decoded = decode(&encoded, &table).unwrap();
        assert_eq!(language(&decoded), language(&original), "{flags:?}");
        assert!(decoded.input_symbols().unwrap().is_some());

        let mut in_place = original.clone();
        let table = in_place.encode(flags).unwrap();
        assert!(equal(&in_place, &encoded, 1e-6).unwrap());
        in_place.decode(&table).unwrap();
        assert_eq!(language(&in_place), language(&original));
    }
    let mut unencoded = acceptor(b"ab");
    assert_operation(
        unencoded.encode(EncodeFlags::new(false, false)),
        Operation::Encode,
    );
    let (_, labels_table) = encode(&original, EncodeFlags::LABELS).unwrap();
    let (weights_encoded, _) = encode(&original, EncodeFlags::WEIGHTS).unwrap();
    assert_operation(decode(&weights_encoded, &labels_table), Operation::Decode);
}

#[test]
fn arc_map_kinds_and_their_checks() {
    let input = weighted_acceptor(b"ab", &[1.0, 3.0]);
    let weight_of = |fst: &Fst| shortest_path(fst).unwrap().unwrap().weight();
    assert_eq!(
        weight_of(&arc_map(&input, ArcMapKind::Identity).unwrap()),
        Weight::new(4.0)
    );
    assert_eq!(
        weight_of(&arc_map(&input, ArcMapKind::InvertWeight).unwrap()),
        Weight::new(-4.0)
    );
    assert_eq!(
        weight_of(&arc_map(&input, ArcMapKind::Plus(Weight::new(2.0))).unwrap()),
        Weight::new(3.0),
        "min(1, 2) + min(3, 2)"
    );
    assert_eq!(
        weight_of(&arc_map(&input, ArcMapKind::Times(Weight::new(2.0))).unwrap()),
        Weight::new(10.0),
        "(1 + 2) + (3 + 2) + (0 + 2): the final weight is mapped too"
    );
    assert_eq!(
        weight_of(&arc_map(&input, ArcMapKind::Power(2.0)).unwrap()),
        Weight::new(8.0)
    );
    assert_eq!(
        weight_of(&arc_map(&input, ArcMapKind::Quantize(2.0)).unwrap()),
        Weight::new(6.0),
        "1 rounds to 2 and 3 to 4"
    );
    assert_eq!(
        weight_of(&arc_map(&input, ArcMapKind::RmWeight).unwrap()),
        Weight::ONE
    );
    let superfinal = arc_map(&input, ArcMapKind::SuperFinal).unwrap();
    assert_eq!(superfinal.num_states(), input.num_states() + 1);
    assert_eq!(weight_of(&superfinal), Weight::new(4.0));

    let mut in_place = input.clone();
    in_place
        .arc_map(ArcMapKind::Times(Weight::new(1.0)))
        .unwrap();
    assert_eq!(weight_of(&in_place), Weight::new(7.0));

    assert_eq!(
        arc_map(&input, ArcMapKind::Plus(Weight::NO_WEIGHT)).err(),
        Some(Error::InvalidWeight)
    );
    assert_eq!(
        arc_map(&input, ArcMapKind::Times(Weight::new(f32::NEG_INFINITY))).err(),
        Some(Error::InvalidWeight)
    );
    assert_operation(
        arc_map(&input, ArcMapKind::Power(f32::INFINITY)),
        Operation::ArcMap,
    );
    assert_operation(
        arc_map(&input, ArcMapKind::Quantize(0.0)),
        Operation::ArcMap,
    );
    assert_operation(
        arc_map(&input, ArcMapKind::Quantize(f32::NAN)),
        Operation::ArcMap,
    );
}

// --- search and sampling ----------------------------------------------------------------

#[test]
fn shortest_path_fst_with_options() {
    let options = ShortestPathOptions::new()
        .with_n(3)
        .with_unique(true)
        .with_delta(1e-3)
        .with_weight_threshold(Weight::new(2.0))
        .with_state_threshold(5)
        .with_first_path(true);
    assert_eq!(options.n(), 3);
    assert!(options.unique());
    assert_eq!(options.delta(), 1e-3);
    assert_eq!(options.weight_threshold(), Some(Weight::new(2.0)));
    assert_eq!(options.state_threshold(), Some(5));
    assert!(options.first_path());
    assert_eq!(ShortestPathOptions::default().n(), 1);

    let input = nondeterministic();
    let two = shortest_path_fst(&input, &ShortestPathOptions::new().with_n(2)).unwrap();
    let weights: Vec<String> = language(&two).into_iter().map(|(_, _, w)| w).collect();
    assert_eq!(weights, ["1", "2"]);
    let unique = shortest_path_fst(
        &input,
        &ShortestPathOptions::new().with_n(3).with_unique(true),
    )
    .unwrap();
    assert_eq!(language(&unique).len(), 2, "ab once, ac once");
    let all = shortest_path_fst(&input, &ShortestPathOptions::new().with_n(10)).unwrap();
    assert_eq!(language(&all).len(), 3);
    let first =
        shortest_path_fst(&input, &ShortestPathOptions::new().with_first_path(true)).unwrap();
    assert_eq!(language(&first).len(), 1);
    let none = shortest_path_fst(&input, &ShortestPathOptions::new().with_n(0)).unwrap();
    assert!(none.is_empty());

    assert_operation(
        shortest_path_fst(&input, &ShortestPathOptions::new().with_delta(0.0)),
        Operation::ShortestPath,
    );
    assert_operation(
        shortest_path_fst(&input, &ShortestPathOptions::new().with_n(usize::MAX)),
        Operation::ShortestPath,
    );
    assert_eq!(
        shortest_path_fst(
            &input,
            &ShortestPathOptions::new().with_weight_threshold(Weight::NO_WEIGHT)
        )
        .err(),
        Some(Error::InvalidWeight)
    );
}

#[test]
fn shortest_distance_forward_and_reverse() {
    let options = ShortestDistanceOptions::new()
        .with_reverse(true)
        .with_delta(1e-3)
        .with_first_path(true);
    assert!(options.reverse());
    assert_eq!(options.delta(), 1e-3);
    assert!(options.first_path());
    assert!(!ShortestDistanceOptions::default().reverse());

    let input = weighted_acceptor(b"ab", &[1.0, 3.0]);
    assert_eq!(
        shortest_distance(&input, &ShortestDistanceOptions::new()).unwrap(),
        [Weight::ONE, Weight::new(1.0), Weight::new(4.0)]
    );
    assert_eq!(
        shortest_distance(&input, &ShortestDistanceOptions::new().with_reverse(true)).unwrap(),
        [Weight::new(4.0), Weight::new(3.0), Weight::ONE]
    );
    let mut unreachable = input.clone();
    unreachable.add_state();
    assert_eq!(
        shortest_distance(&unreachable, &ShortestDistanceOptions::new()).unwrap()[3],
        Weight::ZERO
    );
    assert_eq!(
        shortest_distance(&Fst::new(), &ShortestDistanceOptions::new()).unwrap(),
        Vec::<Weight>::new()
    );
    assert_operation(
        shortest_distance(&input, &ShortestDistanceOptions::new().with_delta(-1.0)),
        Operation::ShortestDistance,
    );
}

#[test]
fn prune_with_thresholds_checks_distances_first() {
    let options = PruneOptions::new()
        .with_weight_threshold(Weight::new(1.0))
        .with_state_threshold(4)
        .with_delta(1e-3);
    assert_eq!(options.weight_threshold(), Some(Weight::new(1.0)));
    assert_eq!(options.state_threshold(), Some(4));
    assert_eq!(options.delta(), 1e-3);
    assert_eq!(PruneOptions::default().weight_threshold(), None);

    let input = nondeterministic();
    let by_weight = prune(
        &input,
        &PruneOptions::new().with_weight_threshold(Weight::new(1.5)),
    )
    .unwrap();
    assert_eq!(
        language(&by_weight).len(),
        2,
        "weights 1 and 2 are within 1.5 of 1"
    );
    let tight = prune(
        &input,
        &PruneOptions::new().with_weight_threshold(Weight::new(0.5)),
    )
    .unwrap();
    assert_eq!(language(&tight).len(), 1);

    let mut by_states = acceptor(b"ab");
    by_states
        .prune_with(&PruneOptions::new().with_state_threshold(2))
        .unwrap();
    assert_eq!(by_states.num_states(), 2);
    let mut everything = acceptor(b"ab");
    everything.prune_with(&PruneOptions::new()).unwrap();
    assert_eq!(everything.num_states(), 3);

    assert_eq!(
        prune(
            &input,
            &PruneOptions::new().with_weight_threshold(Weight::NO_WEIGHT)
        )
        .err(),
        Some(Error::InvalidWeight)
    );
    assert_operation(
        prune(
            &input,
            &PruneOptions::new().with_state_threshold(usize::MAX),
        ),
        Operation::Prune,
    );
    assert_operation(
        prune(&input, &PruneOptions::new().with_delta(f32::NAN)),
        Operation::Prune,
    );
}

#[test]
fn rm_epsilon_with_options() {
    let options = RmEpsilonOptions::new()
        .with_connect(false)
        .with_weight_threshold(Weight::new(1.0))
        .with_state_threshold(4)
        .with_delta(1e-3);
    assert!(!options.connect());
    assert_eq!(options.weight_threshold(), Some(Weight::new(1.0)));
    assert_eq!(options.state_threshold(), Some(4));
    assert_eq!(options.delta(), 1e-3);
    assert!(RmEpsilonOptions::default().connect());

    // Two epsilon paths of weights 1 and 5 into "ab", plus a dead end.
    let mut input = Fst::new();
    let s0 = input.add_state();
    let s1 = input.add_state();
    let s2 = input.add_state();
    let dead = input.add_state();
    input.set_start(s0).unwrap();
    input.add_arc(s0, tr(0, 0, 1.0, s1.raw())).unwrap();
    input.add_arc(s0, tr(0, 0, 5.0, s1.raw())).unwrap();
    input.add_arc(s0, tr(0, 0, 0.0, dead.raw())).unwrap();
    input
        .add_arc(s1, tr(b'a'.into(), b'a'.into(), 0.0, s2.raw()))
        .unwrap();
    input.set_final(s2, Weight::ONE).unwrap();

    let mut connected = input.clone();
    connected.rm_epsilon_with(&RmEpsilonOptions::new()).unwrap();
    assert!(connected.properties().has_no_epsilons());
    assert_eq!(
        language(&connected),
        BTreeSet::from([(b"a".to_vec(), b"a".to_vec(), "1".to_owned())])
    );
    assert!(connected.num_states() < input.num_states());

    let mut unconnected = input.clone();
    unconnected
        .rm_epsilon_with(&RmEpsilonOptions::new().with_connect(false))
        .unwrap();
    assert_eq!(unconnected.num_states(), input.num_states());

    let mut pruned = input.clone();
    pruned
        .rm_epsilon_with(&RmEpsilonOptions::new().with_weight_threshold(Weight::new(0.5)))
        .unwrap();
    assert_eq!(language(&pruned), language(&connected));

    assert_eq!(
        input
            .clone()
            .rm_epsilon_with(&RmEpsilonOptions::new().with_weight_threshold(Weight::NO_WEIGHT)),
        Err(Error::InvalidWeight)
    );
    assert_operation(
        input
            .clone()
            .rm_epsilon_with(&RmEpsilonOptions::new().with_delta(0.0)),
        Operation::RmEpsilon,
    );
}

#[test]
fn rand_gen_samples_paths() {
    let options = RandGenOptions::new()
        .with_max_length(3)
        .with_npath(4)
        .with_weighted(true)
        .with_remove_total_weight(true)
        .with_seed(7)
        .with_selector(RandArcSelector::LogProb);
    assert_eq!(options.max_length(), 3);
    assert_eq!(options.npath(), 4);
    assert!(options.weighted());
    assert!(options.remove_total_weight());
    assert_eq!(options.seed(), 7);
    assert_eq!(options.selector(), RandArcSelector::LogProb);
    let defaults = RandGenOptions::default();
    assert_eq!(defaults.max_length(), usize::try_from(i32::MAX).unwrap());
    assert_eq!(defaults.npath(), 1);
    assert_eq!(defaults.selector(), RandArcSelector::Uniform);

    let input = nondeterministic();
    let expected = language(&input)
        .into_iter()
        .map(|(word, _, _)| word)
        .collect::<BTreeSet<_>>();
    for selector in [RandArcSelector::Uniform, RandArcSelector::LogProb] {
        let options = RandGenOptions::new()
            .with_npath(50)
            .with_seed(42)
            .with_selector(selector);
        let sampled = rand_gen(&input, &options).unwrap();
        let words: BTreeSet<Vec<u8>> = language(&sampled)
            .into_iter()
            .map(|(word, _, _)| word)
            .collect();
        assert!(!words.is_empty(), "{selector:?}");
        assert!(words.is_subset(&expected), "{selector:?}: {words:?}");
        let again = rand_gen(&input, &options).unwrap();
        assert!(
            equal(&sampled, &again, 1e-6).unwrap(),
            "the seed fixes the paths"
        );

        let weighted = rand_gen(&input, &options.with_weighted(true)).unwrap();
        assert!(weighted.properties().is_weighted(), "{selector:?}");
        let probabilities = rand_gen(
            &input,
            &options.with_weighted(true).with_remove_total_weight(true),
        )
        .unwrap();
        assert!(!probabilities.is_empty());
    }

    let mut cyclic = acceptor(b"ab");
    cyclic.closure(ClosureType::Plus).unwrap();
    let capped = rand_gen(
        &cyclic,
        &RandGenOptions::new().with_max_length(5).with_npath(10),
    )
    .unwrap();
    for (word, _, _) in language(&capped) {
        assert!(word.len() <= 5);
    }
    assert!(rand_gen(&Fst::new(), &RandGenOptions::new())
        .unwrap()
        .is_empty());
    assert_operation(
        rand_gen(&input, &RandGenOptions::new().with_npath(usize::MAX)),
        Operation::RandGen,
    );
    assert_operation(
        rand_gen(&input, &RandGenOptions::new().with_max_length(usize::MAX)),
        Operation::RandGen,
    );
}

#[test]
fn rand_gen_is_deterministic_for_a_fixed_seed() {
    let input = nondeterministic();
    for selector in [RandArcSelector::Uniform, RandArcSelector::LogProb] {
        for seed in [0, 1, 7, u64::MAX] {
            let options = RandGenOptions::new()
                .with_npath(25)
                .with_seed(seed)
                .with_selector(selector);
            let first = rand_gen(&input, &options).unwrap();
            let second = rand_gen(&input, &options).unwrap();
            assert!(
                equal(&first, &second, 1e-6).unwrap(),
                "{selector:?} with seed {seed}: the same seed must give the same tree"
            );
            assert_eq!(language(&first), language(&second));
            let weighted = options.with_weighted(true);
            let first = rand_gen(&input, &weighted).unwrap();
            let second = rand_gen(&input, &weighted).unwrap();
            assert!(
                equal(&first, &second, 1e-6).unwrap(),
                "{selector:?} weighted"
            );
        }
    }
    // Different seeds do, over enough paths, pick different trees.
    let options = RandGenOptions::new().with_npath(25);
    let trees: Vec<Fst> = (0..8u64)
        .map(|seed| rand_gen(&input, &options.with_seed(seed)).unwrap())
        .collect();
    assert!(
        trees
            .windows(2)
            .any(|pair| !equal(&pair[0], &pair[1], 1e-6).unwrap()),
        "eight seeds all drew the same 25 paths"
    );
}

#[test]
fn invalid_arguments_are_rejected_before_openfst_runs() {
    let input = weighted_acceptor(b"ab", &[1.0, 3.0]);
    let non_members = [Weight::NO_WEIGHT, Weight::new(f32::NEG_INFINITY)];
    let bad_deltas = [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

    // Arc mappers.
    for weight in non_members {
        assert_eq!(
            arc_map(&input, ArcMapKind::Plus(weight)).err(),
            Some(Error::InvalidWeight),
            "Plus({weight})"
        );
        assert_eq!(
            arc_map(&input, ArcMapKind::Times(weight)).err(),
            Some(Error::InvalidWeight),
            "Times({weight})"
        );
        assert_eq!(
            input.clone().arc_map(ArcMapKind::Plus(weight)).err(),
            Some(Error::InvalidWeight),
            "in-place Plus({weight})"
        );
    }
    for power in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_operation(arc_map(&input, ArcMapKind::Power(power)), Operation::ArcMap);
        assert_operation(
            input.clone().arc_map(ArcMapKind::Power(power)),
            Operation::ArcMap,
        );
    }
    for delta in bad_deltas {
        assert_operation(
            arc_map(&input, ArcMapKind::Quantize(delta)),
            Operation::ArcMap,
        );
    }
    // Zero and positive powers are finite and keep every weight a member.
    assert!(arc_map(&input, ArcMapKind::Power(0.0)).is_ok());
    assert!(arc_map(&input, ArcMapKind::Power(2.0)).is_ok());
    // A negative power is a valid argument, but `input` has non-final states
    // (final weight +inf), and Power(+inf, -1.0) is -inf, a non-member that
    // the post-operation validation catches.
    assert_operation(arc_map(&input, ArcMapKind::Power(-1.0)), Operation::ArcMap);
    // On an FST whose states are all final, the same power succeeds and
    // negates each finite weight.
    let mut all_final = Fst::new();
    let only = all_final.add_state();
    all_final.set_start(only).unwrap();
    all_final.set_final(only, Weight::new(1.5)).unwrap();
    let negated = arc_map(&all_final, ArcMapKind::Power(-1.0)).unwrap();
    assert_eq!(negated.final_weight(only).unwrap(), Weight::new(-1.5));

    // Option structs: a non-member weight threshold, a bad delta.
    for weight in non_members {
        assert_eq!(
            determinize(
                &input,
                &DeterminizeOptions::new().with_weight_threshold(weight)
            )
            .err(),
            Some(Error::InvalidWeight),
            "determinize {weight}"
        );
        assert_eq!(
            shortest_path_fst(
                &input,
                &ShortestPathOptions::new().with_weight_threshold(weight)
            )
            .err(),
            Some(Error::InvalidWeight),
            "shortest_path_fst {weight}"
        );
        assert_eq!(
            prune(&input, &PruneOptions::new().with_weight_threshold(weight)).err(),
            Some(Error::InvalidWeight),
            "prune {weight}"
        );
        assert_eq!(
            input
                .clone()
                .prune_with(&PruneOptions::new().with_weight_threshold(weight))
                .err(),
            Some(Error::InvalidWeight),
            "prune_with {weight}"
        );
        assert_eq!(
            input
                .clone()
                .rm_epsilon_with(&RmEpsilonOptions::new().with_weight_threshold(weight))
                .err(),
            Some(Error::InvalidWeight),
            "rm_epsilon_with {weight}"
        );
    }
    for delta in bad_deltas {
        assert_operation(
            determinize(&input, &DeterminizeOptions::new().with_delta(delta)),
            Operation::Determinize,
        );
        assert_operation(
            input
                .clone()
                .minimize_with(&MinimizeOptions::new().with_delta(delta)),
            Operation::Minimize,
        );
        assert_operation(
            push(&input, &PushOptions::new().with_delta(delta)),
            Operation::Push,
        );
        assert_operation(equivalent(&input, &input, delta), Operation::Equivalent);
        assert_operation(isomorphic(&input, &input, delta), Operation::Isomorphic);
        assert_operation(equal(&input, &input, delta), Operation::Equal);
        assert_operation(
            shortest_path_fst(&input, &ShortestPathOptions::new().with_delta(delta)),
            Operation::ShortestPath,
        );
        assert_operation(
            shortest_distance(&input, &ShortestDistanceOptions::new().with_delta(delta)),
            Operation::ShortestDistance,
        );
        assert_operation(
            prune(&input, &PruneOptions::new().with_delta(delta)),
            Operation::Prune,
        );
        assert_operation(
            input
                .clone()
                .rm_epsilon_with(&RmEpsilonOptions::new().with_delta(delta)),
            Operation::RmEpsilon,
        );
    }
    // A refused argument leaves the FST untouched, not in the error state.
    let mut untouched = input.clone();
    assert_operation(
        untouched.rm_epsilon_with(&RmEpsilonOptions::new().with_delta(f32::NAN)),
        Operation::RmEpsilon,
    );
    assert_eq!(
        untouched.prune_with(&PruneOptions::new().with_weight_threshold(Weight::NO_WEIGHT)),
        Err(Error::InvalidWeight)
    );
    assert!(!untouched.properties().has_error());
    assert!(equal(&untouched, &input, 1e-6).unwrap());

    // State sorting: wrong length, duplicates, out of range; nothing moves.
    let mut chain = acceptor(b"ab");
    let before = chain.clone();
    assert_operation(chain.state_sort(&[]), Operation::StateSort);
    assert_operation(
        chain.state_sort(&[state(0), state(1)]),
        Operation::StateSort,
    );
    assert_operation(
        chain.state_sort(&[state(0), state(1), state(2), state(2)]),
        Operation::StateSort,
    );
    assert_operation(
        chain.state_sort(&[state(0), state(0), state(1)]),
        Operation::StateSort,
    );
    assert_operation(
        chain.state_sort(&[state(2), state(2), state(2)]),
        Operation::StateSort,
    );
    assert_eq!(
        chain.state_sort(&[state(0), state(1), state(3)]),
        Err(Error::InvalidState { state: state(3) })
    );
    assert_eq!(
        chain.state_sort(&[state(0), state(1), state(i32::MAX)]),
        Err(Error::InvalidState {
            state: state(i32::MAX)
        })
    );
    assert!(equal(&chain, &before, 1e-6).unwrap(), "nothing moved");
    assert!(!chain.properties().has_error());
    chain.state_sort(&[state(0), state(1), state(2)]).unwrap();
    assert!(equal(&chain, &before, 1e-6).unwrap(), "the identity order");

    // Relabeling by tables with a name missing from the new table.
    let old = SymbolTable::from_pairs([(label(0), "<eps>"), (label(97), "a"), (label(98), "b")]);
    let missing_b = SymbolTable::from_pairs([(label(0), "<eps>"), (label(1), "a")]);
    let mut fst = acceptor(b"ab");
    fst.set_input_symbols(Some(&old)).unwrap();
    fst.set_output_symbols(Some(&old)).unwrap();
    let before = language(&fst);
    assert_operation(
        fst.relabel_with_tables(Some(&missing_b), None),
        Operation::Relabel,
    );
    assert_operation(
        fst.relabel_with_tables(None, Some(&missing_b)),
        Operation::Relabel,
    );
    assert_operation(
        fst.relabel_with_tables(Some(&missing_b), Some(&missing_b)),
        Operation::Relabel,
    );
    assert_eq!(language(&fst), before, "the FST is untouched");
    assert_eq!(
        fst.input_symbols().unwrap().unwrap(),
        old,
        "and so are its tables"
    );
    assert_eq!(fst.output_symbols().unwrap().unwrap(), old);
    assert!(!fst.properties().has_error());
}

#[test]
fn labeled_checksum_is_lowercase_hex_of_the_32_byte_digest() {
    let table = SymbolTable::from_pairs([(label(1), "a"), (label(2), "b")]);
    let checksum = table.labeled_checksum().unwrap();
    assert_eq!(checksum.len(), 64);
    assert!(checksum
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    assert_eq!(table.labeled_checksum().unwrap(), checksum);
    assert_ne!(
        SymbolTable::from_pairs([(label(1), "a"), (label(3), "b")])
            .labeled_checksum()
            .unwrap(),
        checksum
    );
    let non_ascii = SymbolTable::from_pairs([(label(1), "é"), (label(2), "日本")]);
    let digest = non_ascii.labeled_checksum().unwrap();
    assert_eq!(digest.len(), 64);
    assert!(digest.is_ascii());
}
