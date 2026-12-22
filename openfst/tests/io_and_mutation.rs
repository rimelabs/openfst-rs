//! Standalone `.fst` files, FAR writing and streaming (`sttable` and
//! `stlist`), the symbol table API and its I/O, FST mutation and inspection,
//! and the full property set: every round trip goes through OpenFST's own
//! serialization and back through the bounded readers.

use std::collections::BTreeSet;

use openfst::{
    Error, Far, FarIter, FarType, FarWriter, Fst, FstView, Label, LinearFst, Operation, Properties,
    SortOrder, SortedFst, StateId, SymbolTable, Tr, Weight,
};
use static_assertions::{assert_impl_all, assert_not_impl_any};

assert_impl_all!(FarWriter: Send, std::fmt::Debug);
assert_not_impl_any!(FarWriter: Sync);
assert_impl_all!(FarIter<'static>: Send, std::fmt::Debug, std::iter::FusedIterator);
assert_impl_all!(Properties: Copy, Eq, std::hash::Hash, std::fmt::Debug, Default);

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

/// A transducer with a cycle, an epsilon, unsorted arcs and a structural
/// label, carrying named symbol tables on both sides.
fn rich_transducer() -> Fst {
    let mut fst = Fst::new();
    let s0 = fst.add_state();
    let s1 = fst.add_state();
    let s2 = fst.add_state();
    fst.set_start(s0).unwrap();
    fst.set_final(s2, Weight::new(0.25)).unwrap();
    fst.add_arc(s0, tr(2, 0x1F_0000, 1.0, s1.raw())).unwrap();
    fst.add_arc(s0, tr(1, 20, 0.5, s1.raw())).unwrap();
    fst.add_arc(s1, tr(0, 3, 0.0, s2.raw())).unwrap();
    fst.add_arc(s2, tr(3, 3, 2.0, s0.raw())).unwrap();
    fst.set_input_symbols(Some(&input_table())).unwrap();
    fst.set_output_symbols(Some(&output_table())).unwrap();
    fst
}

fn input_table() -> SymbolTable {
    let mut table = SymbolTable::with_name("input");
    table.add_symbol_with_key("<eps>", label(0));
    table.add_symbol_with_key("one", label(1));
    table.add_symbol_with_key("two", label(2));
    table.add_symbol_with_key("three", label(3));
    table
}

fn output_table() -> SymbolTable {
    let mut table = SymbolTable::with_name("output");
    table.add_symbol_with_key("<eps>", label(0));
    table.add_symbol_with_key("three", label(3));
    table.add_symbol_with_key("twenty", label(20));
    table.add_symbol_with_key("OPEN(Quantity)", label(0x1F_0000));
    table
}

/// Start state, then every state's final weight and arcs in stored order.
type Shape = (Option<StateId>, Vec<(Weight, Vec<Tr>)>);

fn shape(fst: &(impl FstView + ?Sized)) -> Shape {
    let states = (0..fst.num_states())
        .map(|index| {
            let state = StateId::try_from(index).unwrap();
            (
                fst.final_weight(state).unwrap(),
                fst.arcs(state).unwrap().collect(),
            )
        })
        .collect();
    (fst.start(), states)
}

fn pairs(table: &SymbolTable) -> BTreeSet<(i32, String)> {
    table
        .iter()
        .map(|(label, name)| (label.raw(), name.to_owned()))
        .collect()
}

fn assert_same_tables(read: &(impl FstView + ?Sized), what: &str) {
    let input = read.input_symbols().unwrap().expect("input symbols");
    assert_eq!(input.table_name(), "input", "{what}");
    assert_eq!(pairs(&input), pairs(&input_table()), "{what}");
    let output = read.output_symbols().unwrap().expect("output symbols");
    assert_eq!(output.table_name(), "output", "{what}");
    assert_eq!(pairs(&output), pairs(&output_table()), "{what}");
}

// --- standalone .fst files ---------------------------------------------------------

#[test]
fn fst_round_trips_through_bytes_and_files() {
    let original = rich_transducer();
    assert_same_tables(&original, "before writing");

    let bytes = original.write_bytes().unwrap();
    let read = Fst::read_bytes(&bytes).unwrap();
    assert_eq!(read.type_name().unwrap(), "vector");
    assert_eq!(shape(&read), shape(&original));
    assert_same_tables(&read, "Fst::read_bytes");
    // The header stores the property bits known at write time, which the
    // bounded reader discards; the FST itself is stable.
    let again = Fst::read_bytes(&read.write_bytes().unwrap()).unwrap();
    assert_eq!(shape(&again), shape(&original));

    let directory = tempfile::TempDir::new().unwrap();
    let path = directory.path().join("rich.fst");
    original.write_file(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let read = Fst::read_file(&path).unwrap();
    assert_eq!(shape(&read), shape(&original));
    assert_same_tables(&read, "Fst::read_file");

    // A sorted FST writes as a `const` FST, with its tables, and reads back
    // either way.
    let sorted = original.to_sorted(SortOrder::InputLabel).unwrap();
    let const_bytes = sorted.write_bytes().unwrap();
    assert_ne!(const_bytes, bytes);
    let read = Fst::read_bytes(&const_bytes).unwrap();
    assert_eq!(read.type_name().unwrap(), "vector");
    assert_eq!(shape(&read), shape(&sorted));
    assert_same_tables(&read, "Fst::read_bytes of a const FST");
    let read = SortedFst::read_bytes(&const_bytes, SortOrder::InputLabel).unwrap();
    assert_eq!(read.type_name().unwrap(), "const");
    assert_eq!(read.sort_order(), SortOrder::InputLabel);
    assert_eq!(shape(&read), shape(&sorted));
    assert_same_tables(&read, "SortedFst::read_bytes");
    assert!(read.properties().is_input_label_sorted());

    // Read in the other order: sorted on the way in.
    let by_output = SortedFst::read_bytes(&const_bytes, SortOrder::OutputLabel).unwrap();
    assert!(by_output.properties().is_output_label_sorted());
    assert_eq!(by_output.sort_order(), SortOrder::OutputLabel);
    assert_eq!(by_output.num_arcs_total(), original.num_arcs_total());

    let sorted_path = directory.path().join("sorted.fst");
    sorted.write_file(&sorted_path).unwrap();
    let read = SortedFst::read_file(&sorted_path, SortOrder::InputLabel).unwrap();
    assert_eq!(shape(&read), shape(&sorted));
    let read = Fst::read_file(&sorted_path).unwrap();
    assert_eq!(shape(&read), shape(&sorted));
}

#[test]
fn fst_io_rejects_empty_paths_and_garbage() {
    for result in [
        Fst::read_file("").map(|_| ()),
        SortedFst::read_file("", SortOrder::InputLabel).map(|_| ()),
    ] {
        match result {
            Err(Error::Operation {
                operation: Operation::FstRead,
                message,
            }) => assert!(message.contains("empty"), "{message}"),
            other => panic!("expected an FstRead error for the empty path, got {other:?}"),
        }
    }
    match Fst::new().write_file("") {
        Err(Error::Operation {
            operation: Operation::FstWrite,
            message,
        }) => assert!(message.contains("empty"), "{message}"),
        other => panic!("expected an FstWrite error for the empty path, got {other:?}"),
    }
    let directory = tempfile::TempDir::new().unwrap();
    let missing = directory.path().join("missing.fst");
    assert!(matches!(
        Fst::read_file(&missing),
        Err(Error::Operation {
            operation: Operation::FstRead,
            ..
        })
    ));
    for garbage in [&[][..], &[0u8; 8], &[0xffu8; 64]] {
        assert!(
            matches!(
                Fst::read_bytes(garbage),
                Err(Error::Operation {
                    operation: Operation::FstRead,
                    ..
                })
            ),
            "{garbage:?}"
        );
        assert!(matches!(
            SortedFst::read_bytes(garbage, SortOrder::InputLabel),
            Err(Error::Operation {
                operation: Operation::FstRead,
                ..
            })
        ));
    }
    // A truncated file is refused by the bounds checks, not read past.
    let bytes = rich_transducer().write_bytes().unwrap();
    for cut in [bytes.len() - 1, bytes.len() / 2, 20] {
        assert!(
            matches!(
                Fst::read_bytes(&bytes[..cut]),
                Err(Error::Operation {
                    operation: Operation::FstRead,
                    ..
                })
            ),
            "truncated to {cut} bytes"
        );
    }
    // An FAR is not an FST.
    let far = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/toy_classify.far"),
    )
    .unwrap();
    assert!(matches!(
        Fst::read_bytes(&far),
        Err(Error::Operation {
            operation: Operation::FstRead,
            ..
        })
    ));
}

// --- standalone .fst files: the archive-entry invariants hold here too -------------
//
// Hand-built serialized layouts (`fst.h`, `vector-fst.h`, `const-fst.h`,
// `symbol-table.h`), as the safety suite builds them for archive entries.

const FST_MAGIC: i32 = 2_125_659_606;
const SYMBOL_TABLE_MAGIC: i32 = 2_125_658_996;
const HAS_ISYMBOLS: u32 = 0x1;
const K_EXPANDED: u64 = 0x1;
const K_MUTABLE: u64 = 0x2;
const K_ILABEL_SORTED: u64 = 0x0000_0000_1000_0000;
const K_ACYCLIC: u64 = 0x0000_0008_0000_0000;
const INF: f32 = f32::INFINITY;

/// `(ilabel, olabel, weight, nextstate)` as OpenFST stores an arc.
type RawArc = (i32, i32, f32, i32);

/// A length-prefixed string (`WriteType(std::ostream&, const std::string&)`).
fn put_str(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&i32::try_from(bytes.len()).unwrap().to_le_bytes());
    out.extend_from_slice(bytes);
}

fn put_arc(out: &mut Vec<u8>, (ilabel, olabel, weight, nextstate): RawArc) {
    out.extend_from_slice(&ilabel.to_le_bytes());
    out.extend_from_slice(&olabel.to_le_bytes());
    out.extend_from_slice(&weight.to_le_bytes());
    out.extend_from_slice(&nextstate.to_le_bytes());
}

/// `FstHeader` in its serialized order.
struct Header {
    fst_type: Vec<u8>,
    flags: u32,
    properties: u64,
    start: i64,
    num_states: i64,
    num_arcs: i64,
}

impl Header {
    /// The header `VectorFst::Write` produces (version 2, arc count 0).
    fn vector(num_states: i64, start: i64) -> Header {
        Header {
            fst_type: b"vector".to_vec(),
            flags: 0,
            properties: K_EXPANDED | K_MUTABLE,
            start,
            num_states,
            num_arcs: 0,
        }
    }

    /// The header `ConstFst::Write` produces without alignment (version 2).
    fn constant(num_states: i64, num_arcs: i64, start: i64) -> Header {
        Header {
            fst_type: b"const".to_vec(),
            flags: 0,
            properties: K_EXPANDED,
            start,
            num_states,
            num_arcs,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&FST_MAGIC.to_le_bytes());
        put_str(&mut out, &self.fst_type);
        put_str(&mut out, b"standard");
        out.extend_from_slice(&2i32.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&self.properties.to_le_bytes());
        out.extend_from_slice(&self.start.to_le_bytes());
        out.extend_from_slice(&self.num_states.to_le_bytes());
        out.extend_from_slice(&self.num_arcs.to_le_bytes());
        out
    }
}

/// The body of a `vector` FST: per state its final weight, arc count and
/// arcs.
fn vector_body(states: &[(f32, Vec<RawArc>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (final_weight, arcs) in states {
        out.extend_from_slice(&final_weight.to_le_bytes());
        out.extend_from_slice(&i64::try_from(arcs.len()).unwrap().to_le_bytes());
        for &arc in arcs {
            put_arc(&mut out, arc);
        }
    }
    out
}

fn vector_fst(start: i64, states: &[(f32, Vec<RawArc>)]) -> Vec<u8> {
    let header = Header::vector(i64::try_from(states.len()).unwrap(), start);
    [header.bytes(), vector_body(states)].concat()
}

/// One `ConstState`: final weight, arc position, arc count, epsilon counts.
fn put_const_state(out: &mut Vec<u8>, final_weight: f32, pos: u32, narcs: u32, eps: (u32, u32)) {
    out.extend_from_slice(&final_weight.to_le_bytes());
    out.extend_from_slice(&pos.to_le_bytes());
    out.extend_from_slice(&narcs.to_le_bytes());
    out.extend_from_slice(&eps.0.to_le_bytes());
    out.extend_from_slice(&eps.1.to_le_bytes());
}

/// A `const` FST with honest state tables.
fn const_fst(start: i64, states: &[(f32, Vec<RawArc>)]) -> Vec<u8> {
    let num_arcs: usize = states.iter().map(|(_, arcs)| arcs.len()).sum();
    let header = Header::constant(
        i64::try_from(states.len()).unwrap(),
        i64::try_from(num_arcs).unwrap(),
        start,
    );
    let mut out = header.bytes();
    let mut pos = 0u32;
    for (final_weight, arcs) in states {
        let narcs = u32::try_from(arcs.len()).unwrap();
        let niepsilons = u32::try_from(arcs.iter().filter(|arc| arc.0 == 0).count()).unwrap();
        let noepsilons = u32::try_from(arcs.iter().filter(|arc| arc.1 == 0).count()).unwrap();
        put_const_state(
            &mut out,
            *final_weight,
            pos,
            narcs,
            (niepsilons, noepsilons),
        );
        pos += narcs;
    }
    for (_, arcs) in states {
        for &arc in arcs {
            put_arc(&mut out, arc);
        }
    }
    out
}

/// A one-state final `const` FST holding `arcs` (all looping back to state
/// 0) whose state table claims `niepsilons` and `noepsilons` regardless of
/// the labels actually stored.
fn const_fst_with_epsilons(niepsilons: u32, noepsilons: u32, arcs: &[RawArc]) -> Vec<u8> {
    let narcs = u32::try_from(arcs.len()).unwrap();
    let mut out = Header::constant(1, i64::from(narcs), 0).bytes();
    put_const_state(&mut out, 0.0, 0, narcs, (niepsilons, noepsilons));
    for &arc in arcs {
        put_arc(&mut out, arc);
    }
    out
}

/// The length prefix stored at `at`.
fn len_at(bytes: &[u8], at: usize) -> usize {
    usize::try_from(i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())).unwrap()
}

/// `fst` (built by this file) with its header's property word replaced.
fn with_properties(fst: &[u8], properties: u64) -> Vec<u8> {
    // magic, two length-prefixed strings, version, flags, then properties.
    let arc_type_at = 8 + len_at(fst, 4);
    let properties_at = arc_type_at + 4 + len_at(fst, arc_type_at) + 4 + 4;
    let mut out = fst.to_vec();
    out[properties_at..properties_at + 8].copy_from_slice(&properties.to_le_bytes());
    out
}

/// A serialized `SymbolTable` claiming `size` entries and holding none.
fn symbol_table_claiming(size: i64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&SYMBOL_TABLE_MAGIC.to_le_bytes());
    put_str(&mut out, b"");
    out.extend_from_slice(&0i64.to_le_bytes()); // available key
    out.extend_from_slice(&size.to_le_bytes());
    out
}

/// Both standalone readers refuse `bytes` with an `FstRead` error.
fn assert_fst_read_rejects(what: &str, bytes: &[u8]) {
    match Fst::read_bytes(bytes) {
        Err(Error::Operation {
            operation: Operation::FstRead,
            ..
        }) => {}
        other => panic!("{what}: Fst::read_bytes returned {other:?}"),
    }
    for order in [SortOrder::InputLabel, SortOrder::OutputLabel] {
        match SortedFst::read_bytes(bytes, order) {
            Err(Error::Operation {
                operation: Operation::FstRead,
                ..
            }) => {}
            other => panic!("{what}: SortedFst::read_bytes({order:?}) returned {other:?}"),
        }
    }
}

#[test]
fn hand_built_fsts_are_what_openfst_writes() {
    // The layouts above must match OpenFST's, or the forgeries below would
    // be refused for the wrong reason.
    let honest = vector_fst(0, &[(INF, vec![(1, 2, 0.5, 1)]), (0.0, Vec::new())]);
    let read = Fst::read_bytes(&honest).unwrap();
    assert_eq!(
        read.arcs(state(0)).unwrap().collect::<Vec<_>>(),
        vec![tr(1, 2, 0.5, 1)]
    );
    assert!(read.is_final(state(1)).unwrap());
    let honest_const = const_fst(0, &[(INF, vec![(0, 2, 0.5, 1)]), (0.0, Vec::new())]);
    let read = SortedFst::read_bytes(&honest_const, SortOrder::InputLabel).unwrap();
    assert_eq!(read.type_name().unwrap(), "const");
    assert_eq!(read.num_input_epsilons(state(0)).unwrap(), 1);
    assert_eq!(read.num_output_epsilons(state(0)).unwrap(), 0);
}

#[test]
fn standalone_reads_reject_unknown_fst_types_without_loading_anything() {
    let body = vector_body(&[(0.0, Vec::new())]);
    for fst_type in [
        &b"evil_dlopen_type"[..],
        b"\xff\xfe\xfd\xfc",
        b"compact8_string",
        b"const64",
        b"",
    ] {
        let mut header = Header::vector(1, 0);
        header.fst_type = fst_type.to_vec();
        let bytes = [header.bytes(), body.clone()].concat();
        assert_fst_read_rejects(&format!("fst type {fst_type:?}"), &bytes);
    }
    // The arc type is checked the same way.
    let mut other_arcs = Header::vector(1, 0).bytes();
    let arc_type_at = 8 + len_at(&other_arcs, 4);
    other_arcs[arc_type_at + 4..arc_type_at + 12].copy_from_slice(b"log64\0\0\0");
    assert_fst_read_rejects("arc type log64", &[other_arcs, body].concat());
}

#[test]
fn standalone_reads_reject_allocation_bombs_instantly() {
    let started = std::time::Instant::now();
    let body = vector_body(&[(0.0, Vec::new())]);
    let with_header = |header: &Header| [header.bytes(), body.clone()].concat();

    assert_fst_read_rejects(
        "vector numstates = i32::MAX",
        &with_header(&Header::vector(i64::from(i32::MAX), 0)),
    );
    let mut huge_arcs = Header::vector(1, 0);
    huge_arcs.num_arcs = i64::MAX;
    assert_fst_read_rejects("vector numarcs = i64::MAX", &with_header(&huge_arcs));
    let mut wrapping_arcs = Header::vector(1, 0);
    wrapping_arcs.num_arcs = 0x1000_0000_0000_0001;
    assert_fst_read_rejects(
        "vector numarcs whose byte size wraps u64",
        &with_header(&wrapping_arcs),
    );
    let mut wrapping_states = Header::vector(0, 0);
    wrapping_states.num_states = 0x1555_5555_5555_5556;
    assert_fst_read_rejects(
        "vector numstates whose byte size wraps u64",
        &with_header(&wrapping_states),
    );
    assert_fst_read_rejects(
        "vector numstates = -1 (read until the stream ends)",
        &with_header(&Header::vector(-1, 0)),
    );
    assert_fst_read_rejects(
        "const numstates = i32::MAX",
        &with_header(&Header::constant(i64::from(i32::MAX), 0, 0)),
    );
    assert_fst_read_rejects(
        "const numarcs = u32::MAX",
        &with_header(&Header::constant(1, i64::from(u32::MAX), 0)),
    );
    let mut const_wrapping = Header::constant(1, 0, 0);
    const_wrapping.num_arcs = 0x1000_0000_0000_0001;
    assert_fst_read_rejects("const numarcs that wrap u64", &with_header(&const_wrapping));

    // A type-name length of i32::MAX: refused before the name is sized.
    let mut huge_type_name = FST_MAGIC.to_le_bytes().to_vec();
    huge_type_name.extend_from_slice(&i32::MAX.to_le_bytes());
    huge_type_name.extend_from_slice(b"vector");
    assert_fst_read_rejects("fst_type length = i32::MAX", &huge_type_name);

    // A per-state arc count in the body.
    for narcs in [i64::MAX, 0x1000_0000_0000_0001, i64::from(i32::MAX)] {
        let mut bytes = Header::vector(1, 0).bytes();
        bytes.extend_from_slice(&0.0f32.to_le_bytes());
        bytes.extend_from_slice(&narcs.to_le_bytes());
        assert_fst_read_rejects(&format!("per-state narcs = {narcs}"), &bytes);
    }

    // A symbol table claiming more entries than fit, with a size whose
    // byte count wraps u64.
    let mut with_symbols = Header::vector(1, 0);
    with_symbols.flags = HAS_ISYMBOLS;
    for size in [0x1555_5555_5555_5556, i64::MAX, i64::from(i32::MAX), -1] {
        let bytes = [
            with_symbols.bytes(),
            symbol_table_claiming(size),
            body.clone(),
        ]
        .concat();
        assert_fst_read_rejects(&format!("symbol table size = {size}"), &bytes);
    }

    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "rejecting bad counts must not allocate or loop: took {:?}",
        started.elapsed()
    );
}

#[test]
fn standalone_reads_strip_forged_header_properties() {
    // State 0 -> 1 on 1:1, state 1 -> 0 on 2:2, state 1 final: a cycle,
    // with the header swearing it is acyclic. OpenFST trusts a known bit
    // without testing it, so the bit must not survive the read.
    let cyclic = vector_fst(
        0,
        &[(INF, vec![(1, 1, 0.0, 1)]), (0.0, vec![(2, 2, 0.0, 0)])],
    );
    let forged = with_properties(&cyclic, K_EXPANDED | K_MUTABLE | K_ACYCLIC);
    let read = Fst::read_bytes(&forged).unwrap();
    assert_eq!(read.num_states(), 2);
    assert!(
        !read.known_properties().unwrap().is_acyclic(),
        "forged bit survived Fst::read_bytes"
    );
    assert!(read.properties().is_cyclic());
    assert!(matches!(
        openfst::enumerate_paths(&read, None),
        Err(Error::Operation {
            operation: Operation::EnumeratePaths,
            ..
        })
    ));
    let read = SortedFst::read_bytes(&forged, SortOrder::InputLabel).unwrap();
    assert!(
        !read.known_properties().unwrap().is_acyclic(),
        "forged bit survived SortedFst::read_bytes"
    );
    assert!(read.properties().is_cyclic());

    // State 0 -> 1 on 2:10 then 1:20 (not input-sorted), with the header
    // swearing the arcs are input-label sorted: a `const` FST that
    // `SortedFst::read_bytes` would otherwise use as stored.
    let unsorted = const_fst(
        0,
        &[
            (INF, vec![(2, 10, 0.5, 1), (1, 20, 1.0, 1)]),
            (0.0, Vec::new()),
        ],
    );
    let forged = with_properties(&unsorted, K_EXPANDED | K_ILABEL_SORTED);
    let read = Fst::read_bytes(&forged).unwrap();
    assert!(
        !read.known_properties().unwrap().is_input_label_sorted(),
        "forged bit survived Fst::read_bytes"
    );
    assert!(read
        .properties()
        .contains(Properties::NOT_INPUT_LABEL_SORTED));
    assert_eq!(
        read.arcs(state(0)).unwrap().collect::<Vec<_>>(),
        vec![tr(2, 10, 0.5, 1), tr(1, 20, 1.0, 1)],
        "stored order, untouched"
    );
    let sorted = SortedFst::read_bytes(&forged, SortOrder::InputLabel).unwrap();
    let arcs: Vec<Tr> = sorted.arcs(state(0)).unwrap().collect();
    assert_eq!(
        arcs,
        vec![tr(1, 20, 1.0, 1), tr(2, 10, 0.5, 1)],
        "the forged bit did not skip the sort"
    );
    assert!(sorted.properties().is_input_label_sorted());
    // Composition relies on the right side being genuinely sorted.
    let input = LinearFst::from_labels(&[label(2)])
        .unwrap()
        .to_fst()
        .unwrap();
    let lattice = openfst::compose(&input, &sorted).unwrap();
    let best = openfst::shortest_path(&lattice)
        .unwrap()
        .expect("label 2 is accepted");
    assert_eq!(best.output_labels().collect::<Vec<_>>(), vec![label(10)]);
    assert_eq!(best.weight(), Weight::new(0.5));

    // Honest `const` input that is sorted is used as stored.
    let honest = const_fst(
        0,
        &[
            (INF, vec![(1, 20, 1.0, 1), (2, 10, 0.5, 1)]),
            (0.0, Vec::new()),
        ],
    );
    let read = SortedFst::read_bytes(&honest, SortOrder::InputLabel).unwrap();
    assert_eq!(read.type_name().unwrap(), "const");
    assert!(read.properties().is_input_label_sorted());
}

#[test]
fn standalone_const_reads_check_epsilon_counts_against_the_arcs() {
    let cases = [
        (
            "niepsilons > narcs",
            const_fst_with_epsilons(2, 0, &[(1, 1, 0.0, 0)]),
        ),
        (
            "noepsilons > narcs",
            const_fst_with_epsilons(0, 2, &[(1, 1, 0.0, 0)]),
        ),
        (
            "niepsilons = 1 with a non-epsilon arc",
            const_fst_with_epsilons(1, 0, &[(1, 1, 0.0, 0)]),
        ),
        (
            "noepsilons = 1 with a non-epsilon arc",
            const_fst_with_epsilons(0, 1, &[(1, 1, 0.0, 0)]),
        ),
        (
            "niepsilons = 0 with an input-epsilon arc",
            const_fst_with_epsilons(0, 0, &[(0, 1, 0.0, 0)]),
        ),
        (
            "noepsilons = 0 with an output-epsilon arc",
            const_fst_with_epsilons(0, 0, &[(1, 0, 0.0, 0)]),
        ),
        (
            "niepsilons = u32::MAX",
            const_fst_with_epsilons(u32::MAX, 0, &[(0, 0, 0.0, 0)]),
        ),
    ];
    for (what, bytes) in cases {
        assert_fst_read_rejects(&format!("const {what}"), &bytes);
    }

    // The same state with honest counts reads fine, either way.
    let honest = const_fst_with_epsilons(1, 2, &[(0, 0, 0.0, 0), (1, 0, 0.0, 0)]);
    let read = Fst::read_bytes(&honest).unwrap();
    assert_eq!(read.num_arcs_total(), 2);
    assert_eq!(read.num_input_epsilons(state(0)).unwrap(), 1);
    assert_eq!(read.num_output_epsilons(state(0)).unwrap(), 2);
    let sorted = SortedFst::read_bytes(&honest, SortOrder::InputLabel).unwrap();
    assert_eq!(sorted.num_arcs_total(), 2);
    assert_eq!(sorted.num_input_epsilons(state(0)).unwrap(), 1);
    assert_eq!(sorted.num_output_epsilons(state(0)).unwrap(), 2);
}

#[test]
fn standalone_reads_range_check_states_labels_and_weights() {
    let two_states = |arc: RawArc| vector_fst(0, &[(INF, vec![arc]), (0.0, Vec::new())]);
    let cases = [
        (
            "start state out of range",
            vector_fst(5, &[(0.0, Vec::new())]),
        ),
        ("arc nextstate out of range", two_states((1, 1, 0.0, 9))),
        ("negative arc nextstate", two_states((1, 1, 0.0, -1))),
        ("negative ilabel", two_states((-1, 1, 0.0, 1))),
        ("negative olabel", two_states((1, -1, 0.0, 1))),
        ("NaN arc weight", two_states((1, 1, f32::NAN, 1))),
        ("-inf arc weight", two_states((1, 1, f32::NEG_INFINITY, 1))),
        ("NaN final weight", vector_fst(0, &[(f32::NAN, Vec::new())])),
        (
            "const start state out of range",
            const_fst(2, &[(0.0, Vec::new()), (0.0, Vec::new())]),
        ),
        (
            "const arc nextstate out of range",
            const_fst(0, &[(0.0, vec![(1, 1, 0.0, 7)])]),
        ),
        (
            "const -inf final weight",
            const_fst(0, &[(f32::NEG_INFINITY, Vec::new())]),
        ),
    ];
    for (what, bytes) in cases {
        assert_fst_read_rejects(what, &bytes);
    }
}

#[test]
fn symbol_table_read_bytes_rejects_allocation_bombs_instantly() {
    let started = std::time::Instant::now();
    for size in [
        0x1555_5555_5555_5556,
        i64::MAX,
        i64::from(i32::MAX),
        i64::from(u32::MAX),
        -1,
    ] {
        assert!(
            matches!(
                SymbolTable::read_bytes(&symbol_table_claiming(size)),
                Err(Error::Operation {
                    operation: Operation::SymbolTableRead,
                    ..
                })
            ),
            "symbol table size = {size}"
        );
    }
    // A name length of i32::MAX, and an entry whose name claims the same.
    let mut huge_name = SYMBOL_TABLE_MAGIC.to_le_bytes().to_vec();
    huge_name.extend_from_slice(&i32::MAX.to_le_bytes());
    huge_name.extend_from_slice(b"x");
    assert!(matches!(
        SymbolTable::read_bytes(&huge_name),
        Err(Error::Operation {
            operation: Operation::SymbolTableRead,
            ..
        })
    ));
    let mut huge_entry = symbol_table_claiming(1);
    huge_entry.extend_from_slice(&i32::MAX.to_le_bytes());
    huge_entry.extend_from_slice(b"x");
    assert!(matches!(
        SymbolTable::read_bytes(&huge_entry),
        Err(Error::Operation {
            operation: Operation::SymbolTableRead,
            ..
        })
    ));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "rejecting bad sizes must not allocate: took {:?}",
        started.elapsed()
    );
}

#[test]
fn empty_fst_round_trips() {
    let bytes = Fst::new().write_bytes().unwrap();
    let read = Fst::read_bytes(&bytes).unwrap();
    assert!(read.is_empty());
    assert_eq!(read.start(), None);
    assert!(read.input_symbols().unwrap().is_none());
    let sorted = SortedFst::read_bytes(&bytes, SortOrder::OutputLabel).unwrap();
    assert!(sorted.is_empty());
}

// --- FAR writing and streaming ---------------------------------------------------

/// Three entries in key order: a vector FST, a const FST sorted by input,
/// and a linear acceptor; written in `far_type` to a temporary file.
fn write_archive(far_type: FarType) -> (tempfile::TempDir, std::path::PathBuf) {
    let directory = tempfile::TempDir::new().unwrap();
    let path = directory.path().join(format!("archive.{far_type}"));
    let mut writer = FarWriter::create(&path, far_type).unwrap();
    assert_eq!(writer.far_type(), far_type);
    assert_eq!(writer.path(), path.as_path());
    assert!(writer.is_empty());
    writer.add("a_rich", &rich_transducer()).unwrap();
    let sorted = rich_transducer()
        .into_sorted(SortOrder::InputLabel)
        .unwrap();
    writer.add("b_sorted", &sorted).unwrap();
    let linear = LinearFst::from_bytes(b"xyz").unwrap().to_fst().unwrap();
    writer.add("c_linear", &linear).unwrap();
    assert_eq!(writer.len(), 3);
    let rendered = format!("{writer:?}");
    assert!(rendered.contains("FarWriter"), "{rendered}");
    assert!(rendered.contains("entries: 3"), "{rendered}");
    writer.finish().unwrap();
    (directory, path)
}

fn assert_entries(entries: Vec<(String, Fst)>, how: &str) {
    assert_eq!(
        entries
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        vec!["a_rich", "b_sorted", "c_linear"],
        "{how}"
    );
    let rich = rich_transducer();
    assert_eq!(shape(&entries[0].1), shape(&rich), "{how}");
    assert_same_tables(&entries[0].1, how);
    let sorted = rich_transducer()
        .into_sorted(SortOrder::InputLabel)
        .unwrap();
    assert_eq!(entries[1].1.type_name().unwrap(), "vector", "{how}");
    assert_eq!(shape(&entries[1].1), shape(&sorted), "{how}");
    assert_same_tables(&entries[1].1, how);
    let linear = LinearFst::from_bytes(b"xyz").unwrap().to_fst().unwrap();
    assert_eq!(shape(&entries[2].1), shape(&linear), "{how}");
    assert!(entries[2].1.input_symbols().unwrap().is_none(), "{how}");
}

#[test]
fn sttable_round_trips_through_far_writer() {
    let (_directory, path) = write_archive(FarType::StTable);
    let bytes = std::fs::read(&path).unwrap();
    let from_file = Far::open(&path).unwrap();
    let from_bytes = Far::from_bytes(&bytes).unwrap();
    for (how, far) in [("Far::open", &from_file), ("Far::from_bytes", &from_bytes)] {
        assert_eq!(far.far_type(), FarType::StTable, "{how}");
        assert_eq!(
            far.entry_names().unwrap(),
            vec!["a_rich", "b_sorted", "c_linear"],
            "{how}"
        );
        assert!(far.contains("b_sorted").unwrap(), "{how}");
        assert!(!far.contains("").unwrap(), "{how}");
        assert_same_tables(&far.get("a_rich").unwrap(), how);
        let stored_const = far.get_sorted("b_sorted", SortOrder::InputLabel).unwrap();
        assert_eq!(stored_const.type_name().unwrap(), "const", "{how}");
        assert_same_tables(&stored_const, how);
        let entries: Vec<(String, Fst)> = far.iter().collect::<Result<_, _>>().unwrap();
        assert_entries(entries, how);
        let via_into_iter: Vec<(String, Fst)> = far.into_iter().collect::<Result<_, _>>().unwrap();
        assert_entries(via_into_iter, how);
    }
}

#[test]
fn stlist_round_trips_through_far_writer_and_streams_only() {
    let (_directory, path) = write_archive(FarType::StList);
    let bytes = std::fs::read(&path).unwrap();
    let from_file = Far::open(&path).unwrap();
    let from_bytes = Far::from_bytes(&bytes).unwrap();
    for (how, far) in [("Far::open", &from_file), ("Far::from_bytes", &from_bytes)] {
        assert_eq!(far.far_type(), FarType::StList, "{how}");
        let rendered = format!("{far:?}");
        assert!(rendered.contains("StList"), "{rendered}");
        for (what, result) in [
            ("entry_names", far.entry_names().map(|_| ())),
            ("contains", far.contains("a_rich").map(|_| ())),
            ("get", far.get("a_rich").map(|_| ())),
            (
                "get_sorted",
                far.get_sorted("a_rich", SortOrder::InputLabel).map(|_| ()),
            ),
        ] {
            match result {
                Err(Error::Operation { message, .. }) => {
                    assert!(message.contains("sttable"), "{what} via {how}: {message}");
                    assert!(message.contains("Far::iter"), "{what} via {how}: {message}");
                }
                other => panic!("{what} via {how}: expected an operation error, got {other:?}"),
            }
        }
        // Refused random access leaves the archive readable.
        let entries: Vec<(String, Fst)> = far.iter().collect::<Result<_, _>>().unwrap();
        assert_entries(entries, how);
    }
}

#[test]
fn far_iterators_are_independent_and_fused() {
    for far_type in [FarType::StTable, FarType::StList] {
        let (_directory, path) = write_archive(far_type);
        let far = Far::open(&path).unwrap();
        let mut first = far.iter();
        let mut second = far.iter();
        let (key, _) = first.next().unwrap().unwrap();
        assert_eq!(key, "a_rich", "{far_type}");
        let (key, _) = second.next().unwrap().unwrap();
        assert_eq!(key, "a_rich", "{far_type}");
        let (key, _) = first.next().unwrap().unwrap();
        assert_eq!(key, "b_sorted", "{far_type}");
        let (key, _) = first.next().unwrap().unwrap();
        assert_eq!(key, "c_linear", "{far_type}");
        assert!(first.next().is_none(), "{far_type}");
        assert!(first.next().is_none(), "{far_type}: fused");
        let (key, _) = second.next().unwrap().unwrap();
        assert_eq!(key, "b_sorted", "{far_type}");
        assert!(std::ptr::eq(second.far(), &far));
        let rendered = format!("{second:?}");
        assert!(rendered.contains("FarIter"), "{rendered}");

        // From several threads at once, each with its own cursor.
        let far = std::sync::Arc::new(far);
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let far = std::sync::Arc::clone(&far);
                std::thread::spawn(move || {
                    far.iter()
                        .map(|entry| entry.unwrap().0)
                        .collect::<Vec<String>>()
                })
            })
            .collect();
        for worker in workers {
            assert_eq!(
                worker.join().unwrap(),
                vec!["a_rich", "b_sorted", "c_linear"],
                "{far_type}"
            );
        }
    }
}

#[test]
fn truncated_and_corrupt_stlists_end_the_iteration_with_an_error() {
    let (_directory, path) = write_archive(FarType::StList);
    let bytes = std::fs::read(&path).unwrap();
    // Without its end marker (4 zero bytes) the list is truncated: the
    // three entries come out, then an error, then nothing.
    let without_marker = &bytes[..bytes.len() - 4];
    let far = Far::from_bytes(without_marker).unwrap();
    let mut iter = far.iter();
    for expected in ["a_rich", "b_sorted", "c_linear"] {
        assert_eq!(iter.next().unwrap().unwrap().0, expected);
    }
    assert!(matches!(
        iter.next(),
        Some(Err(Error::Operation {
            operation: Operation::FarIter,
            ..
        }))
    ));
    assert!(iter.next().is_none());

    // Cut inside the last entry: two entries, an error, nothing.
    let cut = &bytes[..bytes.len() - 20];
    let far = Far::from_bytes(cut).unwrap();
    let mut iter = far.iter();
    assert_eq!(iter.next().unwrap().unwrap().0, "a_rich");
    assert_eq!(iter.next().unwrap().unwrap().0, "b_sorted");
    assert!(matches!(
        iter.next(),
        Some(Err(Error::Operation {
            operation: Operation::FarIter,
            ..
        }))
    ));
    assert!(iter.next().is_none());
    assert_eq!(
        far.iter().filter_map(Result::ok).count(),
        2,
        "a fresh iterator starts over"
    );

    // Keys out of order: the second entry's key rewritten to sort before
    // the first one's.
    let needle = b"\x08\x00\x00\x00b_sorted";
    let at = bytes
        .windows(needle.len())
        .position(|window| window == needle)
        .expect("the second key");
    let mut disordered = bytes.clone();
    disordered[at + 4..at + 12].copy_from_slice(b"0_sorted");
    let far = Far::from_bytes(&disordered).unwrap();
    let mut iter = far.iter();
    assert_eq!(iter.next().unwrap().unwrap().0, "a_rich");
    match iter.next() {
        Some(Err(Error::Operation {
            operation: Operation::FarIter,
            message,
        })) => assert!(message.contains("out of order"), "{message}"),
        other => panic!("expected an ordering error, got {other:?}"),
    }
    assert!(iter.next().is_none());
}

#[test]
fn far_writer_checks_keys_paths_and_formats() {
    let directory = tempfile::TempDir::new().unwrap();
    assert!(matches!(
        FarWriter::create(directory.path().join("x.far"), FarType::Fst),
        Err(Error::Operation {
            operation: Operation::FarWrite,
            ..
        })
    ));
    match FarWriter::create("", FarType::StTable) {
        Err(Error::Operation {
            operation: Operation::FarWrite,
            message,
        }) => assert!(message.contains("empty"), "{message}"),
        other => panic!("expected a FarWrite error for the empty path, got {other:?}"),
    }
    assert!(matches!(
        FarWriter::create(directory.path().join("missing/dir/x.far"), FarType::StTable),
        Err(Error::Operation {
            operation: Operation::FarWrite,
            ..
        })
    ));

    let linear = LinearFst::from_bytes(b"a").unwrap().to_fst().unwrap();
    let path = directory.path().join("keys.far");
    let mut table = FarWriter::create(&path, FarType::StTable).unwrap();
    match table.add("", &linear) {
        Err(Error::Operation {
            operation: Operation::FarWrite,
            message,
        }) => assert!(message.contains("empty"), "{message}"),
        other => panic!("expected a FarWrite error for the empty key, got {other:?}"),
    }
    table.add("m", &linear).unwrap();
    for bad in ["m", "l"] {
        match table.add(bad, &linear) {
            Err(Error::Operation {
                operation: Operation::FarWrite,
                message,
            }) => assert!(message.contains("out of order"), "{bad}: {message}"),
            other => panic!("expected a FarWrite error for key {bad:?}, got {other:?}"),
        }
    }
    table.add("n", &linear).unwrap();
    assert_eq!(table.len(), 2, "rejected keys are not counted");
    table.finish().unwrap();
    assert_eq!(
        Far::open(&path).unwrap().entry_names().unwrap(),
        vec!["m", "n"],
        "rejected keys are not written"
    );

    // An stlist takes equal keys, but not descending ones.
    let path = directory.path().join("keys.stlist");
    let mut list = FarWriter::create(&path, FarType::StList).unwrap();
    list.add("m", &linear).unwrap();
    list.add("m", &linear).unwrap();
    assert!(matches!(
        list.add("l", &linear),
        Err(Error::Operation {
            operation: Operation::FarWrite,
            ..
        })
    ));
    list.finish().unwrap();
    let keys: Vec<String> = Far::open(&path)
        .unwrap()
        .iter()
        .map(|entry| entry.unwrap().0)
        .collect();
    assert_eq!(keys, vec!["m", "m"]);

    // Dropping a writer finishes the archive.
    let path = directory.path().join("dropped.far");
    {
        let mut writer = FarWriter::create(&path, FarType::StTable).unwrap();
        writer.add("only", &linear).unwrap();
    }
    assert_eq!(
        Far::open(&path).unwrap().entry_names().unwrap(),
        vec!["only"]
    );

    // An empty archive of either format is valid.
    for far_type in [FarType::StTable, FarType::StList] {
        let path = directory.path().join(format!("empty.{far_type}"));
        FarWriter::create(&path, far_type)
            .unwrap()
            .finish()
            .unwrap();
        let far = Far::open(&path).unwrap();
        assert_eq!(far.far_type(), far_type);
        assert_eq!(far.iter().count(), 0);
    }
}

// --- symbol tables ---------------------------------------------------------------

#[test]
fn symbol_tables_round_trip_through_binary_and_text() {
    let table = output_table();
    let binary = table.write_bytes().unwrap();
    let read = SymbolTable::read_bytes(&binary).unwrap();
    assert_eq!(read.table_name(), "output");
    assert_eq!(pairs(&read), pairs(&table));
    assert_eq!(read.available_key().unwrap(), label(0x1F_0001));
    assert_eq!(
        read.labeled_checksum().unwrap(),
        table.labeled_checksum().unwrap()
    );
    let again = SymbolTable::read_bytes(&read.write_bytes().unwrap()).unwrap();
    assert_eq!(pairs(&again), pairs(&table));
    assert_eq!(again.table_name(), "output");

    let text = table.write_text().unwrap();
    assert!(text.contains("OPEN(Quantity)\t2031616\n"), "{text:?}");
    let read = SymbolTable::read_text(&text).unwrap();
    assert_eq!(read.table_name(), "", "text carries no name");
    assert_eq!(read, {
        let mut unnamed = table.clone();
        unnamed.set_table_name("");
        unnamed
    });
    assert_eq!(read.available_key().unwrap(), label(0x1F_0001));

    let directory = tempfile::TempDir::new().unwrap();
    let binary_path = directory.path().join("output.syms");
    table.write_file(&binary_path).unwrap();
    assert_eq!(std::fs::read(&binary_path).unwrap(), binary);
    let read = SymbolTable::read_file(&binary_path).unwrap();
    assert_eq!(read.table_name(), "output");
    assert_eq!(pairs(&read), pairs(&table));

    let text_path = directory.path().join("output.txt");
    table.write_text_file(&text_path).unwrap();
    assert_eq!(std::fs::read_to_string(&text_path).unwrap(), text);
    let read = SymbolTable::read_text_file(&text_path).unwrap();
    assert_eq!(
        read.table_name(),
        text_path.to_str().unwrap(),
        "named after the file, as OpenFST names it"
    );
    assert_eq!(pairs(&read), pairs(&table));

    // Whitespace-separated text with blank lines, as hand-written tables are.
    let read = SymbolTable::read_text("<eps> 0\n\nfoo   7\nbar\t9\n").unwrap();
    assert_eq!(
        pairs(&read),
        BTreeSet::from([
            (0, "<eps>".to_owned()),
            (7, "foo".to_owned()),
            (9, "bar".to_owned())
        ])
    );
    assert_eq!(read.available_key().unwrap(), label(10));
}

#[test]
fn symbol_table_checksums_match_across_equal_tables_only() {
    let table = input_table();
    let same = input_table();
    assert_eq!(
        table.labeled_checksum().unwrap(),
        same.labeled_checksum().unwrap()
    );
    let checksum = table.labeled_checksum().unwrap();
    assert!(!checksum.is_empty());
    assert!(checksum.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let mut relabeled = input_table();
    assert!(relabeled.remove_symbol(label(3)));
    relabeled.add_symbol_with_key("three", label(4));
    assert_ne!(relabeled.labeled_checksum().unwrap(), checksum);
    let mut renamed = input_table();
    renamed.set_table_name("other");
    assert_eq!(
        renamed.labeled_checksum().unwrap(),
        checksum,
        "the name is not part of the checksum"
    );
}

#[test]
fn symbol_table_io_rejects_bad_input() {
    for garbage in [&[][..], &[0u8; 16], &[0xffu8; 64]] {
        assert!(
            matches!(
                SymbolTable::read_bytes(garbage),
                Err(Error::Operation {
                    operation: Operation::SymbolTableRead,
                    ..
                })
            ),
            "{garbage:?}"
        );
    }
    // A forged entry count is caught by the bounds check, not allocated.
    let mut forged = output_table().write_bytes().unwrap();
    // Layout: magic (4), name (4 + 6), available key (8), then the size.
    forged[22..30].copy_from_slice(&i64::MAX.to_le_bytes());
    assert!(matches!(
        SymbolTable::read_bytes(&forged),
        Err(Error::Operation {
            operation: Operation::SymbolTableRead,
            ..
        })
    ));
    // A negative key is OpenFST's "no symbol"; one past i32::MAX is not a
    // label.
    let mut big = SymbolTable::new().write_bytes().unwrap();
    big.truncate(big.len() - 8);
    big.extend_from_slice(&1i64.to_le_bytes());
    big.extend_from_slice(&1i32.to_le_bytes());
    big.push(b'x');
    big.extend_from_slice(&(i64::from(i32::MAX) + 1).to_le_bytes());
    assert!(matches!(
        SymbolTable::read_bytes(&big),
        Err(Error::InvalidLabel { label }) if label == i64::from(i32::MAX) + 1
    ));

    for bad_text in ["a", "a b c", "a notanumber"] {
        assert!(
            matches!(
                SymbolTable::read_text(bad_text),
                Err(Error::Operation {
                    operation: Operation::SymbolTableRead,
                    ..
                })
            ),
            "{bad_text:?}"
        );
    }
    assert!(matches!(
        SymbolTable::read_text("a -5"),
        Err(Error::InvalidLabel { label: -5 })
    ));

    for result in [
        SymbolTable::read_file("").map(|_| ()),
        SymbolTable::read_text_file("").map(|_| ()),
        SymbolTable::new().write_file("").map(|_| ()),
        SymbolTable::new().write_text_file("").map(|_| ()),
    ] {
        match result {
            Err(Error::Operation { message, .. }) => {
                assert!(message.contains("empty"), "{message}");
            }
            other => panic!("expected an error for the empty path, got {other:?}"),
        }
    }
    let directory = tempfile::TempDir::new().unwrap();
    assert!(matches!(
        SymbolTable::read_file(directory.path().join("missing.syms")),
        Err(Error::Operation {
            operation: Operation::SymbolTableRead,
            ..
        })
    ));
}

#[test]
fn symbol_tables_attach_to_fsts_and_survive_archives() {
    let mut fst = LinearFst::from_bytes(b"ab").unwrap().to_fst().unwrap();
    assert!(fst.input_symbols().unwrap().is_none());
    fst.set_input_symbols(Some(&input_table())).unwrap();
    fst.set_output_symbols(Some(&output_table())).unwrap();
    assert_same_tables(&fst, "after attaching");
    assert_eq!(
        fst.input_symbols()
            .unwrap()
            .unwrap()
            .available_key()
            .unwrap(),
        label(4)
    );

    let through_bytes = Fst::read_bytes(&fst.write_bytes().unwrap()).unwrap();
    assert_same_tables(&through_bytes, "through write_bytes");
    let frozen = fst.clone().into_sorted(SortOrder::OutputLabel).unwrap();
    assert_same_tables(&frozen, "frozen");

    let directory = tempfile::TempDir::new().unwrap();
    let path = directory.path().join("symbols.far");
    let mut writer = FarWriter::create(&path, FarType::StTable).unwrap();
    writer.add("mutable", &fst).unwrap();
    writer.add("sorted", &frozen).unwrap();
    writer.finish().unwrap();
    let far = Far::open(&path).unwrap();
    assert_same_tables(&far.get("mutable").unwrap(), "FAR entry (vector)");
    assert_same_tables(&far.get("sorted").unwrap(), "FAR entry (const)");
    assert_same_tables(
        &far.get_sorted("sorted", SortOrder::OutputLabel).unwrap(),
        "FAR entry (const, as stored)",
    );

    fst.set_input_symbols(None).unwrap();
    assert!(fst.input_symbols().unwrap().is_none());
    assert!(fst.output_symbols().unwrap().is_some());
    fst.set_output_symbols(None).unwrap();
    assert!(fst.output_symbols().unwrap().is_none());
    let bytes = fst.write_bytes().unwrap();
    assert!(Fst::read_bytes(&bytes)
        .unwrap()
        .output_symbols()
        .unwrap()
        .is_none());

    // The table name and an empty table both round-trip.
    let mut empty = SymbolTable::with_name("nothing here");
    fst.set_input_symbols(Some(&empty)).unwrap();
    let read = fst.input_symbols().unwrap().unwrap();
    assert_eq!(read.table_name(), "nothing here");
    assert!(read.is_empty());
    assert_eq!(read.available_key().unwrap(), label(0));
    assert_eq!(empty.add_symbol("first").unwrap(), label(0));
}

// --- mutation and inspection -----------------------------------------------------------

#[test]
fn states_and_arcs_can_be_added_deleted_and_replaced() {
    let mut fst = Fst::new();
    fst.reserve_states(10).unwrap();
    fst.add_states(4).unwrap();
    assert_eq!(fst.num_states(), 4);
    fst.set_start(state(0)).unwrap();
    fst.set_final(state(3), Weight::ONE).unwrap();
    fst.reserve_arcs(state(0), 3).unwrap();
    fst.add_arc(state(0), tr(1, 1, 0.0, 1)).unwrap();
    fst.add_arc(state(0), tr(0, 2, 0.5, 2)).unwrap();
    fst.add_arc(state(0), tr(3, 0, 1.0, 3)).unwrap();
    fst.add_arc(state(1), tr(4, 4, 0.0, 3)).unwrap();
    fst.add_arc(state(2), tr(5, 5, 0.0, 3)).unwrap();
    assert_eq!(fst.num_input_epsilons(state(0)).unwrap(), 1);
    assert_eq!(fst.num_output_epsilons(state(0)).unwrap(), 1);
    assert_eq!(fst.num_input_epsilons(state(1)).unwrap(), 0);
    assert!(fst.verify().unwrap());

    // Replacing an arc keeps the epsilon counts right.
    fst.set_arc(state(0), 1, tr(0, 0, 0.5, 2)).unwrap();
    assert_eq!(fst.num_output_epsilons(state(0)).unwrap(), 2);
    assert_eq!(fst.arcs(state(0)).unwrap().nth(1), Some(tr(0, 0, 0.5, 2)));
    assert!(fst.properties().has_epsilons());
    fst.set_arc(state(0), 1, tr(2, 2, 0.5, 2)).unwrap();
    assert_eq!(fst.num_input_epsilons(state(0)).unwrap(), 0);
    assert_eq!(fst.num_output_epsilons(state(0)).unwrap(), 1);

    assert!(matches!(
        fst.set_arc(state(0), 3, tr(1, 1, 0.0, 1)),
        Err(Error::Operation {
            operation: Operation::SetArc,
            ..
        })
    ));
    assert!(matches!(
        fst.set_arc(state(9), 0, tr(1, 1, 0.0, 1)),
        Err(Error::InvalidState { state }) if state.raw() == 9
    ));
    assert!(matches!(
        fst.set_arc(state(0), 0, tr(1, 1, 0.0, 9)),
        Err(Error::InvalidState { state }) if state.raw() == 9
    ));
    assert_eq!(
        fst.set_arc(state(0), 0, tr(1, 1, f32::NAN, 1)),
        Err(Error::InvalidWeight)
    );

    // Deleting the last arcs, then all of them.
    fst.delete_arcs_count(state(0), 1).unwrap();
    assert_eq!(fst.num_arcs(state(0)).unwrap(), 2);
    assert_eq!(fst.num_output_epsilons(state(0)).unwrap(), 0);
    assert!(matches!(
        fst.delete_arcs_count(state(0), 3),
        Err(Error::Operation {
            operation: Operation::DeleteArcs,
            ..
        })
    ));
    assert!(matches!(
        fst.delete_arcs_count(state(7), 0),
        Err(Error::InvalidState { .. })
    ));
    fst.delete_arcs_count(state(0), 0).unwrap();
    assert_eq!(fst.num_arcs(state(0)).unwrap(), 2);
    fst.delete_arcs(state(2)).unwrap();
    assert_eq!(fst.num_arcs(state(2)).unwrap(), 0);
    assert!(matches!(
        fst.delete_arcs(state(4)),
        Err(Error::InvalidState { .. })
    ));

    // Deleting a state renumbers the rest and drops arcs into it.
    assert!(matches!(
        fst.delete_states(&[state(1), state(4)]),
        Err(Error::InvalidState { state }) if state.raw() == 4
    ));
    assert_eq!(fst.num_states(), 4, "nothing deleted on a bad id");
    fst.delete_states(&[state(2)]).unwrap();
    assert_eq!(fst.num_states(), 3);
    assert_eq!(fst.start(), Some(state(0)));
    assert!(fst.is_final(state(2)).unwrap(), "state 3 became state 2");
    assert_eq!(
        fst.arcs(state(0)).unwrap().collect::<Vec<_>>(),
        vec![tr(1, 1, 0.0, 1)],
        "the arc into the deleted state is gone"
    );
    assert_eq!(
        fst.arcs(state(1)).unwrap().collect::<Vec<_>>(),
        vec![tr(4, 4, 0.0, 2)]
    );
    fst.delete_states(&[state(0)]).unwrap();
    assert_eq!(fst.start(), None);
    assert!(!fst.verify().unwrap(), "no start state");
    fst.delete_states(&[]).unwrap();
    assert_eq!(fst.num_states(), 2);

    fst.set_input_symbols(Some(&input_table())).unwrap();
    fst.delete_all_states().unwrap();
    assert!(fst.is_empty());
    assert_eq!(fst.start(), None);
    assert!(
        fst.input_symbols().unwrap().is_some(),
        "symbols outlive the states"
    );
    fst.delete_all_states().unwrap();

    assert!(matches!(
        fst.reserve_states(usize::MAX),
        Err(Error::Operation {
            operation: Operation::ReserveStates,
            ..
        })
    ));
    assert!(matches!(
        fst.add_states(usize::MAX),
        Err(Error::Operation {
            operation: Operation::AddState,
            ..
        })
    ));
    fst.add_states(1).unwrap();
    assert!(matches!(
        fst.add_states(usize::try_from(i32::MAX).unwrap()),
        Err(Error::Operation {
            operation: Operation::AddState,
            ..
        })
    ));
    assert!(matches!(
        fst.reserve_arcs(state(0), usize::MAX),
        Err(Error::Operation {
            operation: Operation::ReserveArcs,
            ..
        })
    ));
    assert!(matches!(
        fst.reserve_arcs(state(1), 1),
        Err(Error::InvalidState { .. })
    ));
    assert_eq!(fst.add_states(0), Ok(()));
}

#[test]
fn verify_and_epsilon_counts_on_sorted_fsts() {
    let sorted = rich_transducer()
        .into_sorted(SortOrder::OutputLabel)
        .unwrap();
    assert!(sorted.verify().unwrap());
    assert_eq!(sorted.num_input_epsilons(state(1)).unwrap(), 1);
    assert_eq!(sorted.num_output_epsilons(state(1)).unwrap(), 0);
    assert!(matches!(
        sorted.num_input_epsilons(state(3)),
        Err(Error::InvalidState { .. })
    ));
    assert!(matches!(
        sorted.num_output_epsilons(state(3)),
        Err(Error::InvalidState { .. })
    ));
    let view: &dyn FstView = &sorted;
    assert!(view.verify().unwrap());
    assert!(!view.write_bytes().unwrap().is_empty());
}

// --- properties -------------------------------------------------------------------

#[test]
fn property_bits_match_openfst() {
    assert_eq!(Properties::ALL.bits(), 0x0000_FFFF_FFFF_0007);
    assert_eq!(Properties::EMPTY.bits(), 0);
    assert!(Properties::EMPTY.is_empty());
    assert!(!Properties::ALL.is_empty());
    assert_eq!(Properties::default(), Properties::EMPTY);
    assert_eq!(Properties::ERROR.bits(), 0x4);
    assert_eq!(Properties::ACCEPTOR.bits(), 0x1_0000);
    assert_eq!(Properties::NOT_ACCEPTOR.bits(), 0x2_0000);
    assert_eq!(Properties::UNWEIGHTED_CYCLES.bits(), 0x8000_0000_0000);
    let all = [
        Properties::EXPANDED,
        Properties::MUTABLE,
        Properties::ERROR,
        Properties::ACCEPTOR,
        Properties::NOT_ACCEPTOR,
        Properties::INPUT_DETERMINISTIC,
        Properties::NON_INPUT_DETERMINISTIC,
        Properties::OUTPUT_DETERMINISTIC,
        Properties::NON_OUTPUT_DETERMINISTIC,
        Properties::EPSILONS,
        Properties::NO_EPSILONS,
        Properties::INPUT_EPSILONS,
        Properties::NO_INPUT_EPSILONS,
        Properties::OUTPUT_EPSILONS,
        Properties::NO_OUTPUT_EPSILONS,
        Properties::INPUT_LABEL_SORTED,
        Properties::NOT_INPUT_LABEL_SORTED,
        Properties::OUTPUT_LABEL_SORTED,
        Properties::NOT_OUTPUT_LABEL_SORTED,
        Properties::WEIGHTED,
        Properties::UNWEIGHTED,
        Properties::CYCLIC,
        Properties::ACYCLIC,
        Properties::INITIAL_CYCLIC,
        Properties::INITIAL_ACYCLIC,
        Properties::TOP_SORTED,
        Properties::NOT_TOP_SORTED,
        Properties::ACCESSIBLE,
        Properties::NOT_ACCESSIBLE,
        Properties::COACCESSIBLE,
        Properties::NOT_COACCESSIBLE,
        Properties::STRING,
        Properties::NOT_STRING,
        Properties::WEIGHTED_CYCLES,
        Properties::UNWEIGHTED_CYCLES,
    ];
    assert_eq!(all.len(), 35);
    let mut union = Properties::EMPTY;
    let mut seen = std::collections::HashSet::new();
    for bit in all {
        assert_eq!(bit.bits().count_ones(), 1, "{bit:?}");
        assert!(seen.insert(bit), "{bit:?} listed twice");
        assert!(!union.intersects(bit), "{bit:?} overlaps");
        union |= bit;
        assert!(Properties::ALL.contains(bit), "{bit:?}");
        let rendered = format!("{bit:?}");
        assert!(!rendered.contains('|'), "{rendered}");
        assert!(!rendered.contains("NONE"), "{rendered}");
    }
    assert_eq!(union, Properties::ALL);

    let some = Properties::ACCEPTOR | Properties::ACYCLIC;
    assert!(some.contains(Properties::ACCEPTOR));
    assert!(!some.contains(Properties::ACCEPTOR | Properties::ERROR));
    assert!(some.intersects(Properties::ACCEPTOR | Properties::ERROR));
    assert_eq!(some & Properties::ACYCLIC, Properties::ACYCLIC);
    assert_eq!(some ^ Properties::ACYCLIC, Properties::ACCEPTOR);
    assert_eq!(some.difference(Properties::ACYCLIC), Properties::ACCEPTOR);
    assert_eq!(!Properties::ALL, Properties::EMPTY);
    assert!((!some).contains(Properties::ERROR));
    assert!(!(!some).contains(Properties::ACYCLIC));
    let mut mutated = some;
    mutated &= Properties::ACCEPTOR;
    assert_eq!(mutated, Properties::ACCEPTOR);
    mutated ^= Properties::ACCEPTOR;
    assert!(mutated.is_empty());
    mutated |= Properties::STRING;
    assert!(mutated.is_string());
    assert_eq!(Properties::from_bits(0x8).bits(), 0x8);
    assert_eq!(Properties::from_bits_truncate(0x8 | 0x4), Properties::ERROR);
    assert_eq!(
        format!("{:?}", Properties::from_bits(0x8 | 0x4)),
        "Properties(ERROR | 0x8)"
    );
    assert_eq!(some.union(Properties::ERROR), some | Properties::ERROR);
    assert_eq!(some.intersection(Properties::ERROR), Properties::EMPTY);
}

#[test]
fn properties_are_computed_known_or_asked_for() {
    let fst = rich_transducer();
    let known = fst.known_properties().unwrap();
    assert!(known.is_expanded());
    assert!(known.is_mutable());
    assert!(!known.has_error());
    assert!(
        !known.is_cyclic() && !known.is_acyclic(),
        "not computed yet: {known:?}"
    );
    let asked = fst
        .properties_with(Properties::CYCLIC | Properties::ACYCLIC, true)
        .unwrap();
    assert_eq!(asked, Properties::CYCLIC);
    assert!(fst.known_properties().unwrap().is_cyclic(), "now cached");
    assert_eq!(
        fst.properties_with(Properties::CYCLIC | Properties::ACYCLIC, false)
            .unwrap(),
        Properties::CYCLIC
    );

    let all = fst.properties();
    assert!(all.is_not_acceptor());
    assert!(!all.is_acceptor());
    assert!(!all.has_epsilons(), "no arc is epsilon on both sides");
    assert!(all.has_no_epsilons());
    assert!(all.has_input_epsilons());
    assert!(!all.has_no_input_epsilons());
    assert!(!all.has_output_epsilons());
    assert!(all.has_no_output_epsilons());
    assert!(all.is_weighted());
    assert!(all.is_cyclic());
    assert!(all.is_initial_cyclic());
    assert!(!all.is_top_sorted());
    assert!(all.is_accessible());
    assert!(all.is_coaccessible());
    assert!(!all.is_string());
    assert!(all.has_weighted_cycles());
    assert!(!all.is_input_label_sorted());
    assert!(!all.is_output_label_sorted());
    assert!(all.is_input_deterministic(), "the epsilon arc is alone");
    assert!(all.is_output_deterministic());
    assert_eq!(fst.known_properties().unwrap(), all, "everything cached");

    let linear = LinearFst::from_bytes(b"ab").unwrap().to_fst().unwrap();
    let all = linear.properties();
    assert!(all.is_acceptor());
    assert!(all.is_string());
    assert!(all.is_unweighted());
    assert!(all.has_unweighted_cycles());
    assert!(all.is_acyclic());
    assert!(all.is_initial_acyclic());
    assert!(all.is_top_sorted());
    assert!(all.has_no_input_epsilons());
    assert!(all.has_no_output_epsilons());
    assert!(all.is_input_label_sorted());
    assert!(all.is_output_label_sorted());
    assert!(all.contains(Properties::EXPANDED | Properties::MUTABLE));

    let sorted = linear.into_sorted(SortOrder::InputLabel).unwrap();
    let known = sorted.known_properties().unwrap();
    assert!(known.is_expanded());
    assert!(!known.is_mutable());
    let view: &dyn FstView = &sorted;
    assert!(view.properties().is_acyclic());
    assert!(view.known_properties().unwrap().is_acyclic());

    // Mutation invalidates what was cached.
    let mut fst = rich_transducer();
    assert!(fst.properties().is_cyclic());
    fst.delete_arcs(state(2)).unwrap();
    let known = fst.known_properties().unwrap();
    assert!(!known.is_cyclic(), "{known:?}");
    assert!(fst.properties().is_acyclic());
}
