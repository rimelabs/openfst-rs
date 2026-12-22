//! Compile-time trait assertions on the public types and property-based
//! tests: the tropical semiring axioms of `Weight`, the invariants of
//! `SymbolTable`, and `n_best` against exhaustive path enumeration on
//! random acyclic transducers.

use std::collections::{BTreeMap, BTreeSet};

use openfst::{
    enumerate_paths, n_best, ArcMapKind, ArcType, Arcs, ClosureType, ComposeFilter, ComposeOptions,
    DeterminizeOptions, DeterminizeType, EncodeFlags, EncodeTable, Error, Far, FarIter, FarType,
    FarWriter, Fst, FstView, Label, MinimizeOptions, NBestOptions, NBestSearch, Path, Properties,
    PruneOptions, PushOptions, RandArcSelector, RandGenOptions, ReweightType, RmEpsilonOptions,
    ShortestDistanceOptions, ShortestPathOptions, SortedFst, StateId, SymbolTable,
    SymbolTableIntoIter, SymbolTableIter, Tr, Weight,
};
use proptest::prelude::*;
use static_assertions::{assert_impl_all, assert_not_impl_any};

// --- compile-time -------------------------------------------------------------------

assert_impl_all!(Fst: Send, Clone, Default, std::fmt::Debug);
assert_not_impl_any!(Fst: Sync);
assert_impl_all!(SortedFst: Send, Sync, std::fmt::Debug);
assert_impl_all!(Far: Send, Sync, std::fmt::Debug);
assert_impl_all!(NBestSearch: Send, std::fmt::Debug);
assert_not_impl_any!(NBestSearch: Sync);
assert_impl_all!(Error: std::error::Error, Send, Sync, Eq);
assert_impl_all!(Properties: Copy, Eq, std::hash::Hash, std::fmt::Debug, Default);
assert_impl_all!(SymbolTable: Clone, Eq, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(
    SymbolTableIter<'static>: Clone,
    std::fmt::Debug,
    ExactSizeIterator,
    DoubleEndedIterator,
    std::iter::FusedIterator
);
assert_impl_all!(
    SymbolTableIntoIter: std::fmt::Debug,
    ExactSizeIterator,
    DoubleEndedIterator,
    std::iter::FusedIterator
);
assert_impl_all!(
    Arcs: Clone,
    std::fmt::Debug,
    ExactSizeIterator,
    DoubleEndedIterator,
    std::iter::FusedIterator
);
assert_impl_all!(Path: Clone, PartialEq, std::fmt::Debug, AsRef<[Tr]>, IntoIterator);
assert_impl_all!(Label: Copy, Eq, Ord, std::hash::Hash, Send, Sync);
assert_impl_all!(StateId: Copy, Eq, Ord, std::hash::Hash, Send, Sync);
assert_impl_all!(Weight: Copy, PartialEq, PartialOrd, Send, Sync);
assert_impl_all!(NBestOptions: Copy, PartialEq, Default, std::fmt::Debug);

// FAR writing and streaming.
assert_impl_all!(FarWriter: Send, std::fmt::Debug);
assert_not_impl_any!(FarWriter: Sync);
assert_impl_all!(FarIter<'static>: Send, std::fmt::Debug, std::iter::FusedIterator);
assert_impl_all!(FarType: Copy, Eq, std::hash::Hash, std::fmt::Debug, std::fmt::Display);
assert_impl_all!(ArcType: Copy, Eq, std::hash::Hash, std::fmt::Debug, std::fmt::Display);

// Encoding.
assert_impl_all!(EncodeTable: Send, std::fmt::Debug);
assert_not_impl_any!(EncodeTable: Sync);
assert_impl_all!(EncodeFlags: Copy, Eq, std::hash::Hash, std::fmt::Debug, Send, Sync);

// The Tier-1 enums: plain `Copy` values, hashable, shareable.
assert_impl_all!(ClosureType: Copy, Eq, std::hash::Hash, std::fmt::Debug, Send, Sync);
assert_impl_all!(ComposeFilter: Copy, Eq, std::hash::Hash, std::fmt::Debug, Send, Sync);
assert_impl_all!(DeterminizeType: Copy, Eq, std::hash::Hash, std::fmt::Debug, Send, Sync);
assert_impl_all!(ReweightType: Copy, Eq, std::hash::Hash, std::fmt::Debug, Send, Sync);
assert_impl_all!(RandArcSelector: Copy, Eq, std::hash::Hash, std::fmt::Debug, Send, Sync);
assert_impl_all!(ArcMapKind: Copy, PartialEq, std::fmt::Debug, Send, Sync);

// The Tier-1 option structs: `Copy`, `Default`, comparable. The ones that
// carry an `f32` delta are `PartialEq` only; the rest are `Eq + Hash`.
assert_impl_all!(ComposeOptions: Copy, Eq, std::hash::Hash, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(RandGenOptions: Copy, Eq, std::hash::Hash, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(DeterminizeOptions: Copy, PartialEq, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(MinimizeOptions: Copy, PartialEq, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(PushOptions: Copy, PartialEq, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(ShortestPathOptions: Copy, PartialEq, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(ShortestDistanceOptions: Copy, PartialEq, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(PruneOptions: Copy, PartialEq, Default, std::fmt::Debug, Send, Sync);
assert_impl_all!(RmEpsilonOptions: Copy, PartialEq, Default, std::fmt::Debug, Send, Sync);

// --- weights -------------------------------------------------------------------

/// Any `f32`, including `NaN` and both infinities.
fn any_weight() -> impl Strategy<Value = Weight> {
    any::<f32>().prop_map(Weight::new)
}

/// A member of the tropical semiring: anything but `NaN` and `-inf`.
fn member() -> impl Strategy<Value = Weight> {
    any::<f32>()
        .prop_filter("semiring member", |value| {
            !value.is_nan() && *value != f32::NEG_INFINITY
        })
        .prop_map(Weight::new)
}

/// A finite cost in `(-bound, bound)`.
fn finite(bound: f32) -> impl Strategy<Value = Weight> {
    (-bound..bound).prop_map(Weight::new)
}

/// Equality that treats every non-member (`NaN`, `-inf`) alike, since
/// `NaN != NaN`.
fn same(a: Weight, b: Weight) -> bool {
    (!a.is_member() && !b.is_member()) || a == b
}

proptest! {
    #[test]
    fn plus_is_commutative(a in any_weight(), b in any_weight()) {
        prop_assert!(same(a.plus(b), b.plus(a)), "{a} {b}");
    }

    #[test]
    fn plus_is_associative_and_idempotent(a in member(), b in member(), c in member()) {
        prop_assert_eq!(a.plus(b).plus(c), a.plus(b.plus(c)));
        prop_assert_eq!(a.plus(a), a);
        prop_assert!(a.plus(b).is_member());
        prop_assert_eq!(a.plus(Weight::ZERO), a);
        prop_assert_eq!(Weight::ZERO.plus(a), a);
    }

    #[test]
    fn times_is_commutative(a in any_weight(), b in any_weight()) {
        prop_assert!(same(a.times(b), b.times(a)), "{a} {b}");
    }

    #[test]
    fn times_is_associative_with_identity_and_annihilator(
        a in finite(1e3),
        b in finite(1e3),
        c in finite(1e3),
        m in member(),
    ) {
        prop_assert!(a.times(b).times(c).approx_eq(a.times(b.times(c)), 1e-2));
        prop_assert_eq!(m.times(Weight::ONE), m);
        prop_assert_eq!(Weight::ONE.times(m), m);
        prop_assert_eq!(m.times(Weight::ZERO), Weight::ZERO);
        prop_assert_eq!(Weight::ZERO.times(m), Weight::ZERO);
    }

    #[test]
    fn non_members_propagate(a in any_weight()) {
        for bad in [Weight::NO_WEIGHT, Weight::new(f32::NEG_INFINITY)] {
            prop_assert!(!bad.is_member());
            prop_assert!(!bad.times(a).is_member());
            prop_assert!(!a.times(bad).is_member());
            prop_assert!(!bad.plus(a).is_member());
            prop_assert!(!a.plus(bad).is_member());
            prop_assert!(!bad.divide(a).is_member());
            prop_assert!(!a.divide(bad).is_member());
        }
    }

    #[test]
    fn divide_inverts_times(a in finite(1e3), b in finite(1e3)) {
        prop_assert!(a.times(b).divide(b).approx_eq(a, 1e-2));
        prop_assert!(a.divide(b).times(b).approx_eq(a, 1e-2));
        prop_assert!(!a.divide(Weight::ZERO).is_member());
        prop_assert_eq!(Weight::ZERO.divide(a), Weight::ZERO);
    }

    #[test]
    fn approx_eq_is_reflexive_except_for_nan(a in any_weight(), delta in 0.0f32..1.0) {
        if a.value().is_nan() {
            prop_assert!(!a.approx_eq(a, delta));
        } else {
            prop_assert!(a.approx_eq(a, delta));
        }
        prop_assert!(!a.approx_eq(Weight::NO_WEIGHT, delta));
        prop_assert!(!Weight::NO_WEIGHT.approx_eq(a, delta));
    }

    #[test]
    fn quantize_is_idempotent(a in finite(1e3), delta in 0.01f32..10.0) {
        let once = a.quantize(delta);
        prop_assert!(once.is_member());
        prop_assert_eq!(once.quantize(delta), once);
        prop_assert!(once.approx_eq(a, delta), "{a} quantized by {delta} is {once}");
    }

    #[test]
    fn quantize_preserves_non_members_and_zero(delta in 0.01f32..10.0) {
        prop_assert!(!Weight::NO_WEIGHT.quantize(delta).is_member());
        prop_assert_eq!(
            Weight::new(f32::NEG_INFINITY).quantize(delta),
            Weight::new(f32::NEG_INFINITY)
        );
        prop_assert_eq!(Weight::ZERO.quantize(delta), Weight::ZERO);
        prop_assert_eq!(Weight::ONE.quantize(delta), Weight::ONE);
    }
}

#[test]
fn approx_eq_on_the_infinities() {
    for delta in [0.0, 1e-6, 1.0] {
        assert!(Weight::ZERO.approx_eq(Weight::ZERO, delta));
        let negative = Weight::new(f32::NEG_INFINITY);
        assert!(negative.approx_eq(negative, delta));
        assert!(!Weight::ZERO.approx_eq(negative, delta));
        assert!(!Weight::NO_WEIGHT.approx_eq(Weight::NO_WEIGHT, delta));
    }
    assert!(
        !Weight::ONE.approx_eq(Weight::ONE, -1e-6),
        "a negative delta matches nothing"
    );
}

// --- symbol tables ---------------------------------------------------------------

fn pairs() -> impl Strategy<Value = Vec<(i32, String)>> {
    prop::collection::vec((0..64i32, "[a-d]{0,3}"), 0..24)
}

proptest! {
    #[test]
    fn symbol_table_invariants(raw in pairs()) {
        let pairs: Vec<(Label, String)> = raw
            .into_iter()
            .map(|(label, name)| (Label::from_raw(label).unwrap(), name))
            .collect();
        let table =
            SymbolTable::from_pairs(pairs.iter().map(|(label, name)| (*label, name.as_str())));
        let collected: SymbolTable = pairs.iter().cloned().collect();
        prop_assert_eq!(&collected, &table);

        // The last name given to a label wins.
        let mut expected: BTreeMap<Label, &str> = BTreeMap::new();
        for (label, name) in &pairs {
            expected.insert(*label, name);
        }
        prop_assert_eq!(table.len(), expected.len());
        prop_assert_eq!(table.is_empty(), pairs.is_empty());
        for (label, name) in &expected {
            prop_assert_eq!(table.name(*label), Some(*name));
        }

        // Both iterators agree with each other and with the lookups.
        let by_ref: Vec<(Label, String)> =
            table.iter().map(|(label, name)| (label, name.to_owned())).collect();
        let by_value: Vec<(Label, String)> = table.clone().into_iter().collect();
        prop_assert_eq!(&by_ref, &by_value);
        prop_assert_eq!(by_ref.len(), table.len());
        for (label, name) in &by_ref {
            prop_assert_eq!(table.name(*label), Some(name.as_str()));
            let owner = table.label(name);
            prop_assert!(owner.is_some(), "{name:?} has no label");
            prop_assert_eq!(table.name(owner.unwrap()), Some(name.as_str()));
        }
        for name in expected.values() {
            let owner = table.label(name).unwrap();
            prop_assert_eq!(table.name(owner), Some(*name));
        }
        prop_assert_eq!(table.label("never a name"), None);

        // Labels come out in first-insertion order.
        let order: Vec<Label> = by_ref.iter().map(|(label, _)| *label).collect();
        let mut seen = BTreeSet::new();
        let mut first_order = Vec::new();
        for (label, _) in &pairs {
            if seen.insert(*label) {
                first_order.push(*label);
            }
        }
        prop_assert_eq!(order, first_order);
    }
}

// --- n-best against exhaustive enumeration -----------------------------------------

/// `(ilabel, olabel, weight in half-units, next state)`.
type LatticeArc = (u8, u8, u8, usize);

/// A random acyclic transducer: arcs only go forward, labels are `1..=3`
/// (no epsilons), and weights are multiples of `0.5` so that every sum is
/// exact in `f32`.
#[derive(Clone, Debug)]
struct Lattice {
    arcs: Vec<Vec<LatticeArc>>,
    finals: Vec<Option<u8>>,
}

impl Lattice {
    fn build(&self) -> Fst {
        let mut fst = Fst::new();
        let states: Vec<StateId> = (0..self.arcs.len()).map(|_| fst.add_state()).collect();
        fst.set_start(states[0]).unwrap();
        for (index, arcs) in self.arcs.iter().enumerate() {
            if let Some(half_units) = self.finals[index] {
                fst.set_final(states[index], Weight::new(f32::from(half_units) * 0.5))
                    .unwrap();
            }
            for &(ilabel, olabel, half_units, next) in arcs {
                let tr = Tr::new(
                    Label::from(ilabel),
                    Label::from(olabel),
                    Weight::new(f32::from(half_units) * 0.5),
                    states[next],
                );
                fst.add_arc(states[index], tr).unwrap();
            }
        }
        fst
    }
}

fn lattice_strategy() -> impl Strategy<Value = Lattice> {
    (3usize..=7).prop_flat_map(|num_states| {
        let states: Vec<BoxedStrategy<Vec<LatticeArc>>> = (0..num_states)
            .map(|index| {
                if index + 1 == num_states {
                    Just(Vec::<LatticeArc>::new()).boxed()
                } else {
                    prop::collection::vec(
                        (1u8..=3, 1u8..=3, 0u8..=8, (index + 1)..num_states),
                        1..=4,
                    )
                    .boxed()
                }
            })
            .collect();
        let finals = prop::collection::vec(prop::option::of(0u8..=8), num_states);
        (states, finals).prop_map(|(arcs, mut finals)| {
            let last = finals.len() - 1;
            finals[last] = Some(0);
            Lattice { arcs, finals }
        })
    })
}

/// The label pairs of a path, without n-best's `(0, 0)` bookkeeping arcs.
fn label_pairs(path: &Path) -> Vec<(Label, Label)> {
    path.iter()
        .filter(|tr| !(tr.ilabel.is_epsilon() && tr.olabel.is_epsilon()))
        .map(|tr| (tr.ilabel, tr.olabel))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn n_best_matches_exhaustive_enumeration(lattice in lattice_strategy(), n in 1usize..=6) {
        let fst = lattice.build();
        prop_assert!(fst.properties().is_acyclic());
        let all = enumerate_paths(&fst, None).unwrap();

        // The minimum weight of every distinct label-pair sequence.
        let mut best_per_sequence: BTreeMap<Vec<(Label, Label)>, f32> = BTreeMap::new();
        for path in &all {
            let weight = path.weight().value();
            best_per_sequence
                .entry(label_pairs(path))
                .and_modify(|best| *best = best.min(weight))
                .or_insert(weight);
        }
        let mut expected: Vec<(f32, Vec<(Label, Label)>)> = best_per_sequence
            .into_iter()
            .map(|(sequence, weight)| (weight, sequence))
            .collect();
        expected.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let found = n_best(&fst, n, &NBestOptions::new()).unwrap();
        prop_assert_eq!(found.len(), n.min(expected.len()));

        // Distinct, best first, each at its own minimum weight.
        let mut seen = BTreeSet::new();
        let mut previous = f32::NEG_INFINITY;
        for path in &found {
            let sequence = label_pairs(path);
            prop_assert!(seen.insert(sequence.clone()), "duplicate {sequence:?}");
            let weight = path.weight().value();
            prop_assert!(weight >= previous, "not best first: {weight} after {previous}");
            previous = weight;
            let exhaustive = expected
                .iter()
                .find(|(_, candidate)| *candidate == sequence)
                .map(|(weight, _)| *weight);
            prop_assert_eq!(exhaustive, Some(weight), "{:?}", sequence);
            prop_assert!(path.final_weight().is_member());
        }

        // The returned weights are exactly the top n of the exhaustive list.
        let returned: Vec<f32> = found.iter().map(|path| path.weight().value()).collect();
        let top: Vec<f32> = expected.iter().take(n).map(|(weight, _)| *weight).collect();
        prop_assert_eq!(returned, top);

        // Asking for every sequence returns every sequence.
        let everything = n_best(&fst, expected.len() + 1, &NBestOptions::new()).unwrap();
        prop_assert_eq!(everything.len(), expected.len());
        let sequences: BTreeSet<_> = everything.iter().map(label_pairs).collect();
        let expected_sequences: BTreeSet<_> =
            expected.iter().map(|(_, sequence)| sequence.clone()).collect();
        prop_assert_eq!(sequences, expected_sequences);
    }
}
