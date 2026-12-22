//! The three engines behind the [`Engine`] trait: the `openfst` crate, the
//! pure-Rust `rustfst` crate, and raw OpenFST C++ through
//! [`crate::cpp`].
//!
//! Every engine performs the same operation with the API a user of that
//! engine would reach for, including whatever validation the API does on
//! the way (the `openfst` crate range-checks results and checks shortest
//! distances before `Minimize`; raw C++ does neither).

use std::sync::Arc;

use openfst::{
    DeterminizeOptions, FstView, Label, LinearFst, ShortestPathOptions, SortOrder, StateId, Tr,
    Weight,
};
use rustfst::algorithms::compose::compose as rustfst_compose;
use rustfst::algorithms::determinize::determinize as rustfst_determinize;
use rustfst::algorithms::rm_epsilon::rm_epsilon as rustfst_rm_epsilon;
use rustfst::algorithms::tr_compares::ILabelCompare;
use rustfst::algorithms::{
    minimize as rustfst_minimize, shortest_path as rustfst_shortest_path,
    shortest_path_with_config, tr_sort, ShortestPathConfig,
};
use rustfst::fst_impls::VectorFst;
use rustfst::fst_traits::{ExpandedFst, MutableFst, SerializableFst};
use rustfst::semirings::{Semiring, TropicalWeight};
use rustfst::Tr as RustfstTr;

use crate::cpp::{RawConstFst, RawVectorFst};
use crate::{Engine, FstSpec, Result};

/// A `rustfst` vector FST over the tropical semiring.
pub type RustFst = VectorFst<TropicalWeight>;

/// The `openfst` crate (this workspace).
#[derive(Debug, Clone, Copy)]
pub struct OpenFstEngine;

/// The pure-Rust `rustfst` crate.
#[derive(Debug, Clone, Copy)]
pub struct RustFstEngine;

/// OpenFST's C++ library called directly, with no bridge in between.
#[derive(Debug, Clone, Copy)]
pub struct CppEngine;

fn label(raw: u32) -> Result<Label> {
    Label::from_raw(i32::try_from(raw)?).ok_or_else(|| "label out of range".into())
}

fn state(raw: u32) -> Result<StateId> {
    StateId::from_raw(i32::try_from(raw)?).ok_or_else(|| "state out of range".into())
}

/// Builds an `openfst::Fst` from a spec, arc-sorted by input label when
/// `sort` is set.
///
/// # Errors
///
/// When a label or state is out of range or the `openfst` crate reports an
/// error.
pub fn build_openfst(spec: &FstSpec, sort: bool) -> Result<openfst::Fst> {
    let mut fst = openfst::Fst::new();
    fst.add_states(usize::try_from(spec.num_states)?)?;
    fst.set_start(state(spec.start)?)?;
    for final_state in &spec.finals {
        fst.set_final(state(final_state.state)?, Weight::new(final_state.weight))?;
    }
    for tr in &spec.transitions {
        fst.add_arc(
            state(tr.src)?,
            Tr::new(
                label(tr.ilabel)?,
                label(tr.olabel)?,
                Weight::new(tr.weight),
                state(tr.dst)?,
            ),
        )?;
    }
    if sort {
        fst.arc_sort(SortOrder::InputLabel)?;
    }
    Ok(fst)
}

/// The total weights of every path of the FST serialized in `bytes`, in
/// OpenFST's enumeration order: how the C++ and `rustfst` results are
/// inspected, through the `openfst` crate.
///
/// # Errors
///
/// When the bytes are not a readable FST or the FST is cyclic.
pub fn path_weights_from_bytes(bytes: &[u8]) -> Result<Vec<f32>> {
    let fst = openfst::Fst::read_bytes(bytes)?;
    let paths = openfst::enumerate_paths(&fst, None)?;
    Ok(paths.iter().map(|path| path.weight().value()).collect())
}

impl Engine for OpenFstEngine {
    const NAME: &'static str = "openfst";
    type Fst = openfst::Fst;
    type Linear = openfst::Fst;
    type Sorted = openfst::SortedFst;
    type Paths = openfst::Fst;

    fn build_and_sort(spec: &FstSpec) -> Result<openfst::Fst> {
        build_openfst(spec, true)
    }

    fn read_bytes(bytes: &[u8]) -> Result<openfst::Fst> {
        Ok(openfst::Fst::read_bytes(bytes)?)
    }

    fn write_bytes(fst: &openfst::Fst) -> Result<Vec<u8>> {
        Ok(fst.write_bytes()?)
    }

    fn linear(labels: &[u32]) -> Result<openfst::Fst> {
        let labels = labels
            .iter()
            .map(|&raw| label(raw))
            .collect::<Result<Vec<Label>>>()?;
        Ok(LinearFst::from_labels(&labels)?.to_fst()?)
    }

    fn sorted_from_bytes(bytes: &[u8]) -> Result<openfst::SortedFst> {
        Ok(openfst::SortedFst::read_bytes(
            bytes,
            SortOrder::InputLabel,
        )?)
    }

    fn compose(left: &openfst::Fst, right: &openfst::SortedFst) -> Result<openfst::Fst> {
        Ok(openfst::compose(left, right)?)
    }

    fn rm_epsilon(fst: &mut openfst::Fst) -> Result<()> {
        Ok(fst.rm_epsilon()?)
    }

    fn determinize_and_minimize(fst: &openfst::Fst) -> Result<openfst::Fst> {
        let mut out = openfst::determinize(fst, &DeterminizeOptions::new())?;
        out.minimize()?;
        Ok(out)
    }

    // `shortest_path_fst` returns the n-best paths as an FST, exactly like
    // the C++ `ShortestPath` the other two engines time; enumerating the
    // paths happens in `path_weights`, outside the benchmark loop.
    fn shortest_path(fst: &openfst::Fst, n: usize) -> Result<openfst::Fst> {
        Ok(openfst::shortest_path_fst(
            fst,
            &ShortestPathOptions::new().with_n(n),
        )?)
    }

    fn num_states(fst: &openfst::Fst) -> usize {
        FstView::num_states(fst)
    }

    fn num_arcs(fst: &openfst::Fst) -> usize {
        fst.num_arcs_total()
    }

    fn path_weights(paths: &openfst::Fst) -> Result<Vec<f32>> {
        let paths = openfst::enumerate_paths(paths, None)?;
        Ok(paths.iter().map(|path| path.weight().value()).collect())
    }
}

impl Engine for RustFstEngine {
    const NAME: &'static str = "rustfst";
    type Fst = RustFst;
    // `rustfst::algorithms::compose` takes its operands as `Arc`s (its lazy
    // `ComposeFst` shares them), so the composition inputs are built once
    // behind one.
    type Linear = Arc<RustFst>;
    type Sorted = Arc<RustFst>;
    type Paths = RustFst;

    fn build_and_sort(spec: &FstSpec) -> Result<RustFst> {
        let mut fst = RustFst::new();
        fst.add_states(usize::try_from(spec.num_states)?);
        fst.set_start(spec.start)?;
        for final_state in &spec.finals {
            fst.set_final(final_state.state, TropicalWeight::new(final_state.weight))?;
        }
        for tr in &spec.transitions {
            fst.add_tr(
                tr.src,
                RustfstTr::new(tr.ilabel, tr.olabel, TropicalWeight::new(tr.weight), tr.dst),
            )?;
        }
        tr_sort(&mut fst, ILabelCompare {});
        Ok(fst)
    }

    fn read_bytes(bytes: &[u8]) -> Result<RustFst> {
        Ok(RustFst::load(bytes)?)
    }

    fn write_bytes(fst: &RustFst) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        fst.store(&mut out)?;
        Ok(out)
    }

    fn linear(labels: &[u32]) -> Result<Arc<RustFst>> {
        let mut fst = RustFst::new();
        let mut current = fst.add_state();
        fst.set_start(current)?;
        for &label in labels {
            let next = fst.add_state();
            fst.add_tr(
                current,
                RustfstTr::new(label, label, TropicalWeight::one(), next),
            )?;
            current = next;
        }
        fst.set_final(current, TropicalWeight::one())?;
        Ok(Arc::new(fst))
    }

    fn sorted_from_bytes(bytes: &[u8]) -> Result<Arc<RustFst>> {
        // The `openfst` crate discards the property bits a file carries and
        // sorts on load; `rustfst` trusts them, so sort explicitly to be
        // sure composition sees an input-label-sorted right-hand side.
        let mut fst = RustFst::load(bytes)?;
        tr_sort(&mut fst, ILabelCompare {});
        Ok(Arc::new(fst))
    }

    fn compose(left: &Arc<RustFst>, right: &Arc<RustFst>) -> Result<RustFst> {
        let out = rustfst_compose::<TropicalWeight, RustFst, RustFst, RustFst, _, _>(
            Arc::clone(left),
            Arc::clone(right),
        )?;
        Ok(out)
    }

    fn rm_epsilon(fst: &mut RustFst) -> Result<()> {
        Ok(rustfst_rm_epsilon(fst)?)
    }

    fn determinize_and_minimize(fst: &RustFst) -> Result<RustFst> {
        let mut out: RustFst = rustfst_determinize(fst)?;
        rustfst_minimize(&mut out)?;
        Ok(out)
    }

    fn shortest_path(fst: &RustFst, n: usize) -> Result<RustFst> {
        if n == 1 {
            Ok(rustfst_shortest_path(fst)?)
        } else {
            let config = ShortestPathConfig {
                nshortest: n,
                ..ShortestPathConfig::default()
            };
            Ok(shortest_path_with_config(fst, config)?)
        }
    }

    fn num_states(fst: &RustFst) -> usize {
        ExpandedFst::num_states(fst)
    }

    fn num_arcs(fst: &RustFst) -> usize {
        (0..u32::try_from(ExpandedFst::num_states(fst)).unwrap_or(u32::MAX))
            .map(|state| rustfst::fst_traits::CoreFst::num_trs(fst, state).unwrap_or(0))
            .sum()
    }

    fn path_weights(paths: &RustFst) -> Result<Vec<f32>> {
        path_weights_from_bytes(&Self::write_bytes(paths)?)
    }
}

impl Engine for CppEngine {
    const NAME: &'static str = "cpp_openfst";
    type Fst = RawVectorFst;
    type Linear = RawVectorFst;
    type Sorted = RawConstFst;
    type Paths = RawVectorFst;

    fn build_and_sort(spec: &FstSpec) -> Result<RawVectorFst> {
        RawVectorFst::build_and_sort(&spec.transitions, spec.num_states, spec.start, &spec.finals)
    }

    fn read_bytes(bytes: &[u8]) -> Result<RawVectorFst> {
        RawVectorFst::read_bytes(bytes)
    }

    fn write_bytes(fst: &RawVectorFst) -> Result<Vec<u8>> {
        fst.write_bytes()
    }

    fn linear(labels: &[u32]) -> Result<RawVectorFst> {
        RawVectorFst::linear(labels)
    }

    fn sorted_from_bytes(bytes: &[u8]) -> Result<RawConstFst> {
        let mut fst = RawVectorFst::read_bytes(bytes)?;
        fst.arc_sort_ilabel();
        fst.to_const()
    }

    fn compose(left: &RawVectorFst, right: &RawConstFst) -> Result<RawVectorFst> {
        left.compose(right)
    }

    fn rm_epsilon(fst: &mut RawVectorFst) -> Result<()> {
        fst.rm_epsilon()
    }

    fn determinize_and_minimize(fst: &RawVectorFst) -> Result<RawVectorFst> {
        let mut out = fst.determinize()?;
        out.minimize()?;
        Ok(out)
    }

    fn shortest_path(fst: &RawVectorFst, n: usize) -> Result<RawVectorFst> {
        fst.shortest_path(n)
    }

    fn num_states(fst: &RawVectorFst) -> usize {
        fst.num_states()
    }

    fn num_arcs(fst: &RawVectorFst) -> usize {
        fst.num_arcs()
    }

    fn path_weights(paths: &RawVectorFst) -> Result<Vec<f32>> {
        path_weights_from_bytes(&paths.write_bytes()?)
    }
}
