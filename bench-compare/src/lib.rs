//! Three-way speed comparison of the `openfst` crate (this workspace), the
//! pure-Rust `rustfst` crate, and OpenFST's C++ library called directly, on
//! identical inputs.
//!
//! Every fixture is generated deterministically here, built once with the
//! `openfst` crate, serialized to OpenFST's binary `.fst` format, and loaded
//! from those same bytes by all three engines, so each benchmark times the
//! same operation on the same automaton. The unit tests check that the
//! three engines agree on the state and arc counts (or shortest-path
//! weights) of every fixture, which is what makes the numbers comparable.
//!
//! The fixtures:
//!
//! | Fixture | Shape | Benchmarks |
//! | --- | --- | --- |
//! | [`Fixtures::transducer`] | 1,000 states, 4,000 weighted arcs, 6 labels | construct + `ArcSort`, `.fst` read and write, right side of `compose_synthetic` |
//! | [`Fixtures::synthetic_input`] | a 64-label walk through the transducer | left side of `compose_synthetic` |
//! | [`Fixtures::toy_grammar_bytes`] | `TOKENIZE_AND_CLASSIFY` from `openfst/testdata/toy_classify.far` | right side of `compose_toy_grammar` |
//! | [`Fixtures::epsilon_bytes`] | 400-state chain with diamonds, about a third of the arcs epsilon | `rm_epsilon` |
//! | [`Fixtures::nondeterministic_bytes`] | acyclic weighted acceptor, 184 states, 602 arcs, shared prefix and suffix | `determinize_and_minimize` |
//! | [`Fixtures::lattice_bytes`] | 501-state, 1,970-arc layered DAG | `shortest_path_1best`, `shortest_path_8best` |
//!
//! Run the comparison with `cargo bench -p bench-compare`.

#![warn(clippy::pedantic)]

use std::path::Path;
use std::sync::OnceLock;

use openfst::FstView;

pub mod cpp;
pub mod engines;

/// Any failure: the three engines report three different error types.
pub type Error = Box<dyn std::error::Error + Send + Sync + 'static>;

/// `Result` with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// One weighted transition of a fixture: `(src, ilabel, olabel, weight,
/// dst)`, laid out as the C++ helpers read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    /// Source state.
    pub src: u32,
    /// Input label (0 is epsilon).
    pub ilabel: u32,
    /// Output label (0 is epsilon).
    pub olabel: u32,
    /// Tropical weight.
    pub weight: f32,
    /// Destination state.
    pub dst: u32,
}

impl From<(u32, u32, u32, f32, u32)> for Transition {
    fn from((src, input, output, weight, dst): (u32, u32, u32, f32, u32)) -> Transition {
        Transition {
            src,
            ilabel: input,
            olabel: output,
            weight,
            dst,
        }
    }
}

/// A final state and its final weight, laid out as the C++ helpers read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinalState {
    /// The state.
    pub state: u32,
    /// Its tropical final weight.
    pub weight: f32,
}

/// A complete description of a fixture automaton, from which every engine
/// builds the same FST.
#[derive(Clone, Debug, PartialEq)]
pub struct FstSpec {
    /// States are `0..num_states`.
    pub num_states: u32,
    /// The start state.
    pub start: u32,
    /// The final states.
    pub finals: Vec<FinalState>,
    /// The transitions, grouped by source state in ascending order and
    /// unsorted by label.
    pub transitions: Vec<Transition>,
}

/// One FST engine. Each method is the operation a user of that engine would
/// write, with no extra work in the timed region.
pub trait Engine {
    /// The name Criterion reports.
    const NAME: &'static str;
    /// A mutable FST; `Clone` must be a deep copy.
    type Fst: Clone;
    /// The left operand of composition (a linear acceptor).
    type Linear;
    /// The right operand of composition (sorted by input label).
    type Sorted;
    /// The result of a shortest-path search.
    type Paths;

    /// Builds the FST from the spec and arc-sorts it by input label.
    ///
    /// # Errors
    ///
    /// When the engine rejects the spec.
    fn build_and_sort(spec: &FstSpec) -> Result<Self::Fst>;

    /// Reads a binary `.fst` from memory.
    ///
    /// # Errors
    ///
    /// When the bytes are not an FST the engine can read.
    fn read_bytes(bytes: &[u8]) -> Result<Self::Fst>;

    /// Writes a binary `.fst` into memory.
    ///
    /// # Errors
    ///
    /// When the engine cannot serialize the FST.
    fn write_bytes(fst: &Self::Fst) -> Result<Vec<u8>>;

    /// A linear acceptor over `labels` (all positive), weight one.
    ///
    /// # Errors
    ///
    /// When a label is out of range.
    fn linear(labels: &[u32]) -> Result<Self::Linear>;

    /// Reads a binary `.fst` and prepares it as the right operand of
    /// composition (sorted by input label).
    ///
    /// # Errors
    ///
    /// When the bytes are not an FST the engine can read.
    fn sorted_from_bytes(bytes: &[u8]) -> Result<Self::Sorted>;

    /// Composes the two operands into an expanded FST.
    ///
    /// # Errors
    ///
    /// When composition fails.
    fn compose(left: &Self::Linear, right: &Self::Sorted) -> Result<Self::Fst>;

    /// Removes epsilon transitions in place.
    ///
    /// # Errors
    ///
    /// When epsilon removal fails.
    fn rm_epsilon(fst: &mut Self::Fst) -> Result<()>;

    /// Determinizes, then minimizes the result.
    ///
    /// # Errors
    ///
    /// When either step fails.
    fn determinize_and_minimize(fst: &Self::Fst) -> Result<Self::Fst>;

    /// The `n` shortest paths.
    ///
    /// # Errors
    ///
    /// When the search fails.
    fn shortest_path(fst: &Self::Fst, n: usize) -> Result<Self::Paths>;

    /// The state count.
    fn num_states(fst: &Self::Fst) -> usize;

    /// The arc count over every state.
    fn num_arcs(fst: &Self::Fst) -> usize;

    /// The total weight of every path found, in no particular order.
    ///
    /// # Errors
    ///
    /// When the result cannot be inspected.
    fn path_weights(paths: &Self::Paths) -> Result<Vec<f32>>;
}

/// Every fixture, generated once per process.
#[derive(Clone, Debug)]
pub struct Fixtures {
    /// The 1,000-state / 4,000-arc weighted transducer, as a spec: the
    /// input of the construct benchmark.
    pub transducer: FstSpec,
    /// [`Fixtures::transducer`] built with the `openfst` crate, arc-sorted
    /// by input label, and serialized: the input of the read benchmark, the
    /// source of the write benchmark, and the right side of
    /// `compose_synthetic`.
    pub transducer_bytes: Vec<u8>,
    /// 64 input labels that the transducer accepts: the left side of
    /// `compose_synthetic`.
    pub synthetic_input: Vec<u32>,
    /// The `TOKENIZE_AND_CLASSIFY` grammar of `toy_classify.far`, serialized
    /// as a vector FST with its input and output symbol tables stripped.
    pub toy_grammar_bytes: Vec<u8>,
    /// The bytes of `"123 abc"` as labels: the left side of
    /// `compose_toy_grammar`.
    pub toy_input: Vec<u32>,
    /// The epsilon-heavy transducer for `rm_epsilon`.
    pub epsilon_bytes: Vec<u8>,
    /// The nondeterministic acyclic acceptor for `determinize_and_minimize`.
    pub nondeterministic_bytes: Vec<u8>,
    /// The layered DAG lattice for the shortest-path benchmarks.
    pub lattice_bytes: Vec<u8>,
}

/// The `.far` the toy grammar comes from.
pub const TOY_FAR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../openfst/testdata/toy_classify.far"
);

/// The archive entry of the toy grammar.
pub const TOY_ENTRY: &str = "TOKENIZE_AND_CLASSIFY";

/// The input run through the toy grammar.
pub const TOY_INPUT: &[u8] = b"123 abc";

impl Fixtures {
    /// Generates every fixture.
    ///
    /// # Errors
    ///
    /// When the toy FAR cannot be read or the `openfst` crate rejects a
    /// generated automaton.
    pub fn build() -> Result<Fixtures> {
        let transducer = transducer_spec();
        let transducer_bytes = engines::build_openfst(&transducer, true)?.write_bytes()?;
        let synthetic_input = synthetic_input(&transducer);
        let mut grammar = openfst::Far::open(Path::new(TOY_FAR))?.get(TOY_ENTRY)?;
        // `toy_classify.far` attaches a sparse OpenFST symbol table whose
        // structural labels start at 2,031,616, and `rustfst`'s binary FST
        // parser rejects symbol tables with holes. Composition only uses the
        // integer arc labels, so dropping the tables leaves every state, arc,
        // label, and weight identical for all three engines.
        grammar.set_input_symbols(None)?;
        grammar.set_output_symbols(None)?;
        let toy_grammar_bytes = grammar.write_bytes()?;
        let toy_input = TOY_INPUT.iter().map(|&byte| u32::from(byte)).collect();
        Ok(Fixtures {
            transducer,
            transducer_bytes,
            synthetic_input,
            toy_grammar_bytes,
            toy_input,
            epsilon_bytes: spec_to_bytes(&epsilon_spec())?,
            nondeterministic_bytes: spec_to_bytes(&nondeterministic_spec())?,
            lattice_bytes: spec_to_bytes(&lattice_spec())?,
        })
    }

    /// The fixtures, generated on first use and shared afterwards.
    ///
    /// # Panics
    ///
    /// When [`Fixtures::build`] fails.
    #[must_use]
    pub fn get() -> &'static Fixtures {
        static FIXTURES: OnceLock<Fixtures> = OnceLock::new();
        FIXTURES.get_or_init(|| Fixtures::build().expect("bench-compare fixtures"))
    }
}

/// A spec built with the `openfst` crate (arc order as given) and
/// serialized.
fn spec_to_bytes(spec: &FstSpec) -> Result<Vec<u8>> {
    Ok(engines::build_openfst(spec, false)?.write_bytes()?)
}

/// A small deterministic generator (a 64-bit LCG), so every fixture is the
/// same on every machine and run.
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Lcg {
        Lcg(seed)
    }

    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from(self.0 >> 33).unwrap_or(u32::MAX)
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }

    /// A weight in `[0, 4)` in steps of `1/16`: exact in `f32`, so sums of a
    /// few hundred of them round identically everywhere.
    fn weight(&mut self) -> f32 {
        f32::from(u16::try_from(self.below(64)).unwrap_or(0)) / 16.0
    }
}

/// Number of states of the construct / read / write / compose transducer.
pub const TRANSDUCER_STATES: u32 = 1_000;
/// Arcs per state of that transducer.
pub const TRANSDUCER_ARCS_PER_STATE: u32 = 4;
/// Label alphabet size of that transducer (labels `1..=6`).
pub const TRANSDUCER_LABELS: u32 = 6;
/// Length of the synthetic composition input.
pub const SYNTHETIC_INPUT_LENGTH: usize = 64;

/// The 1,000-state / 4,000-arc weighted transducer: from every state, four
/// arcs to pseudo-random states with pseudo-random labels and weights.
/// Every 16th state is final, plus wherever the synthetic input's walk ends.
#[must_use]
pub fn transducer_spec() -> FstSpec {
    let mut rng = Lcg::new(0x5EED_0001);
    let mut transitions =
        Vec::with_capacity((TRANSDUCER_STATES * TRANSDUCER_ARCS_PER_STATE) as usize);
    for src in 0..TRANSDUCER_STATES {
        for _ in 0..TRANSDUCER_ARCS_PER_STATE {
            let ilabel = 1 + rng.below(TRANSDUCER_LABELS);
            let olabel = 1 + rng.below(TRANSDUCER_LABELS);
            let weight = rng.weight();
            let dst = rng.below(TRANSDUCER_STATES);
            transitions.push(Transition {
                src,
                ilabel,
                olabel,
                weight,
                dst,
            });
        }
    }
    let mut finals: Vec<FinalState> = (0..TRANSDUCER_STATES)
        .step_by(16)
        .map(|state| FinalState { state, weight: 0.0 })
        .collect();
    let mut spec = FstSpec {
        num_states: TRANSDUCER_STATES,
        start: 0,
        finals: Vec::new(),
        transitions,
    };
    let end = walk(&spec).1;
    if !end.is_multiple_of(16) {
        finals.push(FinalState {
            state: end,
            weight: 0.0,
        });
        finals.sort_by_key(|final_state| final_state.state);
    }
    spec.finals = finals;
    spec
}

/// A 64-step walk through the transducer from its start state, taking arc
/// `step % 4` at each state: the input labels read and the state reached.
fn walk(spec: &FstSpec) -> (Vec<u32>, u32) {
    let mut labels = Vec::with_capacity(SYNTHETIC_INPUT_LENGTH);
    let mut state = spec.start;
    for step in 0..SYNTHETIC_INPUT_LENGTH {
        let index = state as usize * TRANSDUCER_ARCS_PER_STATE as usize
            + step % TRANSDUCER_ARCS_PER_STATE as usize;
        let tr = spec.transitions[index];
        labels.push(tr.ilabel);
        state = tr.dst;
    }
    (labels, state)
}

/// The 64 input labels of `compose_synthetic`: a walk through the
/// transducer, so the composition is never empty.
#[must_use]
pub fn synthetic_input(spec: &FstSpec) -> Vec<u32> {
    walk(spec).0
}

/// Number of states of the epsilon-removal fixture.
pub const EPSILON_STATES: u32 = 400;

/// A 400-state weighted transducer: a labeled chain `i -> i + 1`, an
/// epsilon skip `i -> i + 2` from every third state (a diamond with the two
/// chain arcs it bypasses), and an epsilon parallel to the chain arc from
/// every fifth state. 213 of its 612 arcs are epsilon.
#[must_use]
pub fn epsilon_spec() -> FstSpec {
    let mut rng = Lcg::new(0x5EED_0002);
    let mut transitions = Vec::new();
    for src in 0..EPSILON_STATES - 1 {
        transitions.push(Transition {
            src,
            ilabel: 1 + src % 5,
            olabel: 1 + (src * 3) % 5,
            weight: rng.weight(),
            dst: src + 1,
        });
        if src % 3 == 0 && src + 2 < EPSILON_STATES {
            transitions.push(Transition {
                src,
                ilabel: 0,
                olabel: 0,
                weight: rng.weight(),
                dst: src + 2,
            });
        }
        if src % 5 == 2 {
            transitions.push(Transition {
                src,
                ilabel: 0,
                olabel: 0,
                weight: rng.weight(),
                dst: src + 1,
            });
        }
    }
    FstSpec {
        num_states: EPSILON_STATES,
        start: 0,
        finals: vec![FinalState {
            state: EPSILON_STATES - 1,
            weight: 0.0,
        }],
        transitions,
    }
}

/// Number of parallel chains of the determinization fixture.
pub const NONDET_CHAINS: u32 = 60;
/// States per chain of the determinization fixture.
pub const NONDET_DEPTH: u32 = 3;

/// A nondeterministic weighted acceptor over labels `1..=4`: from the start
/// state, 60 arcs (15 per label) into 60 chains of 3 states; from every
/// chain state, three arcs to the next level of its own chain and of two
/// others; every chain's last state leads into a shared 2-arc suffix.
/// 184 states, 602 arcs, acyclic, so determinization always terminates.
#[must_use]
pub fn nondeterministic_spec() -> FstSpec {
    let mut rng = Lcg::new(0x5EED_0003);
    let chain_state = |chain: u32, level: u32| 1 + chain * NONDET_DEPTH + level;
    let suffix_start = 1 + NONDET_CHAINS * NONDET_DEPTH;
    let mut transitions = Vec::new();
    for chain in 0..NONDET_CHAINS {
        let label = 1 + chain % 4;
        transitions.push(Transition {
            src: 0,
            ilabel: label,
            olabel: label,
            weight: rng.weight(),
            dst: chain_state(chain, 0),
        });
    }
    for chain in 0..NONDET_CHAINS {
        for level in 0..NONDET_DEPTH {
            let src = chain_state(chain, level);
            for (offset, label) in [
                (0, 1 + rng.below(4)),
                (1, 1 + rng.below(4)),
                (7, 1 + rng.below(4)),
            ] {
                let dst = if level + 1 < NONDET_DEPTH {
                    chain_state((chain + offset) % NONDET_CHAINS, level + 1)
                } else {
                    suffix_start
                };
                transitions.push(Transition {
                    src,
                    ilabel: label,
                    olabel: label,
                    weight: rng.weight(),
                    dst,
                });
            }
        }
    }
    for (step, label) in [(0, 1), (1, 2)] {
        transitions.push(Transition {
            src: suffix_start + step,
            ilabel: label,
            olabel: label,
            weight: rng.weight(),
            dst: suffix_start + step + 1,
        });
    }
    FstSpec {
        num_states: suffix_start + 3,
        start: 0,
        finals: vec![FinalState {
            state: suffix_start + 2,
            weight: 0.0,
        }],
        transitions,
    }
}

/// Layers of the shortest-path lattice.
pub const LATTICE_LAYERS: u32 = 50;
/// States per layer of the shortest-path lattice.
pub const LATTICE_WIDTH: u32 = 10;

/// A layered weighted DAG: a start state, 50 layers of 10 states, four arcs
/// from every state to the next layer (and ten from the start into the
/// first), pseudo-random labels and weights, every last-layer state final.
/// 501 states, 1,970 arcs.
#[must_use]
pub fn lattice_spec() -> FstSpec {
    let mut rng = Lcg::new(0x5EED_0004);
    let state_of = |layer: u32, index: u32| 1 + layer * LATTICE_WIDTH + index;
    let mut transitions = Vec::new();
    for index in 0..LATTICE_WIDTH {
        let label = 1 + rng.below(20);
        transitions.push(Transition {
            src: 0,
            ilabel: label,
            olabel: label,
            weight: rng.weight(),
            dst: state_of(0, index),
        });
    }
    for layer in 0..LATTICE_LAYERS - 1 {
        for index in 0..LATTICE_WIDTH {
            for k in 0..4 {
                let label = 1 + rng.below(20);
                transitions.push(Transition {
                    src: state_of(layer, index),
                    ilabel: label,
                    olabel: label,
                    weight: rng.weight(),
                    dst: state_of(layer + 1, (index + layer + 3 * k) % LATTICE_WIDTH),
                });
            }
        }
    }
    let finals = (0..LATTICE_WIDTH)
        .map(|index| FinalState {
            state: state_of(LATTICE_LAYERS - 1, index),
            weight: rng.weight(),
        })
        .collect();
    FstSpec {
        num_states: 1 + LATTICE_LAYERS * LATTICE_WIDTH,
        start: 0,
        finals,
        transitions,
    }
}

#[cfg(test)]
mod tests {
    use super::engines::{CppEngine, OpenFstEngine, RustFstEngine};
    use super::*;

    /// State and arc counts of an engine's FST.
    fn counts<E: Engine>(fst: &E::Fst) -> (usize, usize) {
        (E::num_states(fst), E::num_arcs(fst))
    }

    /// Sorted path weights, for comparison across engines.
    fn sorted_weights<E: Engine>(paths: &E::Paths) -> Vec<f32> {
        let mut weights = E::path_weights(paths).expect("path weights");
        weights.sort_by(f32::total_cmp);
        weights
    }

    fn assert_close(left: &[f32], right: &[f32], what: &str) {
        assert_eq!(left.len(), right.len(), "{what}: path counts differ");
        for (a, b) in left.iter().zip(right) {
            assert!(
                (a - b).abs() < 1e-3,
                "{what}: weights differ: {left:?} vs {right:?}"
            );
        }
    }

    #[test]
    fn fixture_sizes_are_as_documented() {
        let transducer = transducer_spec();
        assert_eq!(transducer.num_states, 1_000);
        assert_eq!(transducer.transitions.len(), 4_000);
        assert_eq!(synthetic_input(&transducer).len(), 64);

        let epsilon = epsilon_spec();
        let epsilons = epsilon
            .transitions
            .iter()
            .filter(|tr| tr.ilabel == 0 && tr.olabel == 0)
            .count();
        assert_eq!(epsilon.num_states, 400);
        assert_eq!(epsilon.transitions.len(), 612);
        assert_eq!(epsilons, 213);

        let nondeterministic = nondeterministic_spec();
        assert_eq!(nondeterministic.num_states, 184);
        assert_eq!(nondeterministic.transitions.len(), 602);

        let lattice = lattice_spec();
        assert_eq!(lattice.num_states, 501);
        assert_eq!(lattice.transitions.len(), 1_970);
    }

    #[test]
    fn construct_and_arc_sort_agree() {
        let fixtures = Fixtures::get();
        let expected = (1_000, 4_000);
        let built = OpenFstEngine::build_and_sort(&fixtures.transducer).expect("openfst build");
        assert_eq!(counts::<OpenFstEngine>(&built), expected);
        assert!(built
            .properties()
            .contains(openfst::Properties::INPUT_LABEL_SORTED));
        let built = RustFstEngine::build_and_sort(&fixtures.transducer).expect("rustfst build");
        assert_eq!(counts::<RustFstEngine>(&built), expected);
        let built = CppEngine::build_and_sort(&fixtures.transducer).expect("cpp build");
        assert_eq!(counts::<CppEngine>(&built), expected);
    }

    #[test]
    fn read_and_write_bytes_agree() {
        let fixtures = Fixtures::get();
        let bytes = &fixtures.transducer_bytes;
        let expected = (1_000, 4_000);

        let fst = OpenFstEngine::read_bytes(bytes).expect("openfst read");
        assert_eq!(counts::<OpenFstEngine>(&fst), expected);
        let written = OpenFstEngine::write_bytes(&fst).expect("openfst write");
        let reread = openfst::Fst::read_bytes(&written).expect("reread");
        assert_eq!(counts::<OpenFstEngine>(&reread), expected);

        let fst = RustFstEngine::read_bytes(bytes).expect("rustfst read");
        assert_eq!(counts::<RustFstEngine>(&fst), expected);
        let written = RustFstEngine::write_bytes(&fst).expect("rustfst write");
        let reread = openfst::Fst::read_bytes(&written).expect("reread rustfst bytes");
        assert_eq!(counts::<OpenFstEngine>(&reread), expected);

        let fst = CppEngine::read_bytes(bytes).expect("cpp read");
        assert_eq!(counts::<CppEngine>(&fst), expected);
        let written = CppEngine::write_bytes(&fst).expect("cpp write");
        let reread = openfst::Fst::read_bytes(&written).expect("reread cpp bytes");
        assert_eq!(counts::<OpenFstEngine>(&reread), expected);
    }

    fn compose_counts<E: Engine>(input: &[u32], grammar: &[u8]) -> (usize, usize) {
        let left = E::linear(input).expect("linear");
        let right = E::sorted_from_bytes(grammar).expect("sorted");
        let lattice = E::compose(&left, &right).expect("compose");
        counts::<E>(&lattice)
    }

    #[test]
    fn compose_synthetic_agrees() {
        let fixtures = Fixtures::get();
        let expected =
            compose_counts::<OpenFstEngine>(&fixtures.synthetic_input, &fixtures.transducer_bytes);
        assert!(expected.0 > 1, "the synthetic composition is empty");
        assert_eq!(
            compose_counts::<RustFstEngine>(&fixtures.synthetic_input, &fixtures.transducer_bytes),
            expected
        );
        assert_eq!(
            compose_counts::<CppEngine>(&fixtures.synthetic_input, &fixtures.transducer_bytes),
            expected
        );
    }

    #[test]
    fn compose_toy_grammar_agrees() {
        let fixtures = Fixtures::get();
        let expected =
            compose_counts::<OpenFstEngine>(&fixtures.toy_input, &fixtures.toy_grammar_bytes);
        assert!(expected.0 > 1, "the toy composition is empty");
        assert_eq!(
            compose_counts::<RustFstEngine>(&fixtures.toy_input, &fixtures.toy_grammar_bytes),
            expected
        );
        assert_eq!(
            compose_counts::<CppEngine>(&fixtures.toy_input, &fixtures.toy_grammar_bytes),
            expected
        );
    }

    fn rm_epsilon_counts<E: Engine>(bytes: &[u8]) -> (usize, usize) {
        let mut fst = E::read_bytes(bytes).expect("read");
        E::rm_epsilon(&mut fst).expect("rm_epsilon");
        counts::<E>(&fst)
    }

    #[test]
    fn rm_epsilon_agrees() {
        let fixtures = Fixtures::get();
        let mut reference = openfst::Fst::read_bytes(&fixtures.epsilon_bytes).expect("read");
        reference.rm_epsilon().expect("rm_epsilon");
        assert!(reference
            .properties()
            .contains(openfst::Properties::NO_EPSILONS));
        let expected = counts::<OpenFstEngine>(&reference);
        assert_eq!(
            rm_epsilon_counts::<OpenFstEngine>(&fixtures.epsilon_bytes),
            expected
        );
        assert_eq!(
            rm_epsilon_counts::<RustFstEngine>(&fixtures.epsilon_bytes),
            expected
        );
        assert_eq!(
            rm_epsilon_counts::<CppEngine>(&fixtures.epsilon_bytes),
            expected
        );
    }

    fn determinize_counts<E: Engine>(bytes: &[u8]) -> (usize, usize) {
        let fst = E::read_bytes(bytes).expect("read");
        let out = E::determinize_and_minimize(&fst).expect("determinize + minimize");
        counts::<E>(&out)
    }

    #[test]
    fn determinize_and_minimize_agree() {
        let fixtures = Fixtures::get();
        let expected = determinize_counts::<OpenFstEngine>(&fixtures.nondeterministic_bytes);
        assert!(expected.0 > 1, "the minimized acceptor is trivial");
        let reference = openfst::Fst::read_bytes(&fixtures.nondeterministic_bytes).expect("read");
        assert!(reference
            .properties()
            .contains(openfst::Properties::ACYCLIC));
        assert!(reference
            .properties()
            .contains(openfst::Properties::NON_INPUT_DETERMINISTIC));
        assert_eq!(
            determinize_counts::<RustFstEngine>(&fixtures.nondeterministic_bytes),
            expected
        );
        assert_eq!(
            determinize_counts::<CppEngine>(&fixtures.nondeterministic_bytes),
            expected
        );
    }

    fn shortest_weights<E: Engine>(bytes: &[u8], n: usize) -> Vec<f32> {
        let fst = E::read_bytes(bytes).expect("read");
        let paths = E::shortest_path(&fst, n).expect("shortest path");
        sorted_weights::<E>(&paths)
    }

    #[test]
    fn shortest_path_1best_agrees() {
        let fixtures = Fixtures::get();
        let expected = shortest_weights::<OpenFstEngine>(&fixtures.lattice_bytes, 1);
        assert_eq!(expected.len(), 1);
        assert_close(
            &shortest_weights::<RustFstEngine>(&fixtures.lattice_bytes, 1),
            &expected,
            "rustfst 1-best",
        );
        assert_close(
            &shortest_weights::<CppEngine>(&fixtures.lattice_bytes, 1),
            &expected,
            "cpp 1-best",
        );
    }

    #[test]
    fn shortest_path_8best_agrees() {
        let fixtures = Fixtures::get();
        let expected = shortest_weights::<OpenFstEngine>(&fixtures.lattice_bytes, 8);
        assert_eq!(expected.len(), 8);
        assert!(expected.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_close(
            &shortest_weights::<RustFstEngine>(&fixtures.lattice_bytes, 8),
            &expected,
            "rustfst 8-best",
        );
        assert_close(
            &shortest_weights::<CppEngine>(&fixtures.lattice_bytes, 8),
            &expected,
            "cpp 8-best",
        );
    }
}
