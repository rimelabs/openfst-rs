//! The raw-pointer accessors for C++ interop: every pointer to a live FST
//! is non-null, and taking ownership of a null `VectorFst` is an error
//! rather than a crash.

use openfst::{Error, Fst, FstView, Label, Operation, SortOrder, Tr, Weight};

fn two_state_fst() -> Fst {
    let mut fst = Fst::new();
    let start = fst.add_state();
    let end = fst.add_state();
    fst.set_start(start).unwrap();
    fst.set_final(end, Weight::ONE).unwrap();
    let tr = Tr::new(Label::from(1u8), Label::from(2u8), Weight::new(0.5), end);
    fst.add_arc(start, tr).unwrap();
    fst
}

#[test]
fn expanded_fst_pointers_are_non_null() {
    let fst = two_state_fst();
    assert!(!fst.as_raw_expanded_fst().is_null());
    let sorted = fst.into_sorted(SortOrder::InputLabel).unwrap();
    assert!(!sorted.as_raw_expanded_fst().is_null());
}

#[test]
fn vector_fst_pointer_is_non_null_for_a_mutable_fst() {
    let mut fst = two_state_fst();
    let expanded = fst.as_raw_expanded_fst();
    let vector = fst.as_raw_vector_fst_mut();
    assert!(!expanded.is_null());
    assert!(!vector.is_null());
    // Taking the pointers changes nothing about the FST.
    assert_eq!(fst.num_states(), 2);
    assert_eq!(fst.num_arcs_total(), 1);
}

#[test]
fn handle_pointers_are_non_null_and_stable() {
    let mut fst = two_state_fst();
    let shared = fst.as_raw_handle();
    let exclusive = fst.as_raw_handle_mut();
    assert!(!shared.is_null());
    assert!(!exclusive.is_null());
    assert_eq!(
        shared.cast_mut(),
        exclusive,
        "both point at the same handle"
    );
    let sorted = fst.into_sorted(SortOrder::InputLabel).unwrap();
    assert!(!sorted.as_raw_handle().is_null());
}

#[test]
fn taking_ownership_of_a_null_vector_fst_is_an_error() {
    // SAFETY: a null pointer is explicitly allowed by the contract.
    let outcome = unsafe { Fst::from_raw_vector_fst(std::ptr::null_mut()) };
    match outcome {
        Err(Error::Operation { operation, .. }) => {
            assert_eq!(operation, Operation::RawInterop);
        }
        other => panic!("expected an operation error, got {other:?}"),
    }
}
