//! Safety, boundary, and API contract tests: adversarial archives (hand-built
//! from OpenFST's serialized layouts, opened both from a file and from
//! bytes), non-member weights, out-of-range labels, overflowing counts,
//! shortest-distance failures, captured diagnostics, and the trait surface
//! of the public types.

use std::collections::HashSet;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use openfst::{
    compose, enumerate_paths, n_best, shortest_path, shortest_paths, ArcType, Error, Far, FarType,
    Fst, FstView, Label, LinearFst, NBestOptions, NBestSearch, Operation, Properties, SortOrder,
    StateId, SymbolTable, Tr, Weight,
};

mod common;

use common::testdata;

// --- serialized layouts (fst.h, vector-fst.h, const-fst.h, sttable.h) -------

const STTABLE_MAGIC: i32 = 2_125_656_924;
const STTABLE_VERSION: i32 = 1;
const STLIST_MAGIC: i32 = 5_656_924;
const FST_MAGIC: i32 = 2_125_659_606;
const SYMBOL_TABLE_MAGIC: i32 = 2_125_658_996;
const HAS_OSYMBOLS: u32 = 0x2;
const K_EXPANDED: u64 = 0x1;
const K_MUTABLE: u64 = 0x2;
const K_ILABEL_SORTED: u64 = 0x0000_0000_1000_0000;
const K_ACYCLIC: u64 = 0x0000_0008_0000_0000;
const INF: f32 = f32::INFINITY;

/// `(ilabel, olabel, weight, nextstate)` as OpenFST stores an arc.
type RawArc = (i32, i32, f32, i32);

/// `(final weight, arcs)` of one state.
type RawState = (f32, Vec<RawArc>);

fn put_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// A length-prefixed string (`WriteType(std::ostream&, const std::string&)`).
fn put_str(out: &mut Vec<u8>, bytes: &[u8]) {
    put_i32(out, i32::try_from(bytes.len()).unwrap());
    out.extend_from_slice(bytes);
}

fn put_arc(out: &mut Vec<u8>, arc: RawArc) {
    put_i32(out, arc.0);
    put_i32(out, arc.1);
    put_f32(out, arc.2);
    put_i32(out, arc.3);
}

/// `FstHeader` in its serialized order.
#[derive(Clone, Debug)]
struct Header {
    fst_type: Vec<u8>,
    arc_type: Vec<u8>,
    version: i32,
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
            arc_type: b"standard".to_vec(),
            version: 2,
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
            arc_type: b"standard".to_vec(),
            version: 2,
            flags: 0,
            properties: K_EXPANDED,
            start,
            num_states,
            num_arcs,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put_i32(&mut out, FST_MAGIC);
        put_str(&mut out, &self.fst_type);
        put_str(&mut out, &self.arc_type);
        put_i32(&mut out, self.version);
        put_u32(&mut out, self.flags);
        put_u64(&mut out, self.properties);
        put_i64(&mut out, self.start);
        put_i64(&mut out, self.num_states);
        put_i64(&mut out, self.num_arcs);
        out
    }
}

/// The body of a `vector` FST: per state its final weight, arc count and
/// arcs.
fn vector_body(states: &[RawState]) -> Vec<u8> {
    let mut out = Vec::new();
    for (final_weight, arcs) in states {
        put_f32(&mut out, *final_weight);
        put_i64(&mut out, i64::try_from(arcs.len()).unwrap());
        for &arc in arcs {
            put_arc(&mut out, arc);
        }
    }
    out
}

fn vector_fst(start: i64, states: &[RawState]) -> Vec<u8> {
    let header = Header::vector(i64::try_from(states.len()).unwrap(), start);
    [header.bytes(), vector_body(states)].concat()
}

/// One `ConstState` (final weight, arc position, arc count, epsilon
/// counts).
fn put_const_state(out: &mut Vec<u8>, final_weight: f32, pos: u32, narcs: u32) {
    put_const_state_with_epsilons(out, final_weight, pos, narcs, 0, 0);
}

/// One `ConstState` with explicit `niepsilons` and `noepsilons` counts.
fn put_const_state_with_epsilons(
    out: &mut Vec<u8>,
    final_weight: f32,
    pos: u32,
    narcs: u32,
    niepsilons: u32,
    noepsilons: u32,
) {
    put_f32(out, final_weight);
    put_u32(out, pos);
    put_u32(out, narcs);
    put_u32(out, niepsilons);
    put_u32(out, noepsilons);
}

fn const_fst(start: i64, states: &[RawState]) -> Vec<u8> {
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
        put_const_state(&mut out, *final_weight, pos, narcs);
        pos += narcs;
    }
    for (_, arcs) in states {
        for &arc in arcs {
            put_arc(&mut out, arc);
        }
    }
    out
}

/// A one-state `const` FST whose state table claims `pos` and `narcs`
/// regardless of the arcs actually stored.
fn const_fst_with_state(final_weight: f32, pos: u32, narcs: u32, arcs: &[RawArc]) -> Vec<u8> {
    let header = Header::constant(1, i64::try_from(arcs.len()).unwrap(), 0);
    let mut out = header.bytes();
    put_const_state(&mut out, final_weight, pos, narcs);
    for &arc in arcs {
        put_arc(&mut out, arc);
    }
    out
}

/// A one-state final `const` FST holding `arcs` (all looping back to state
/// 0) whose state table claims `niepsilons` and `noepsilons` regardless of
/// the labels actually stored.
fn const_fst_with_epsilons(niepsilons: u32, noepsilons: u32, arcs: &[RawArc]) -> Vec<u8> {
    let narcs = u32::try_from(arcs.len()).unwrap();
    let header = Header::constant(1, i64::from(narcs), 0);
    let mut out = header.bytes();
    put_const_state_with_epsilons(&mut out, 0.0, 0, narcs, niepsilons, noepsilons);
    for &arc in arcs {
        put_arc(&mut out, arc);
    }
    out
}

/// The length prefix stored at `at`.
fn len_at(bytes: &[u8], at: usize) -> usize {
    usize::try_from(i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())).unwrap()
}

/// `fst` (a `vector` or `const` entry built by this file) with its header's
/// property word replaced by `properties`.
fn with_properties(fst: &[u8], properties: u64) -> Vec<u8> {
    // magic, two length-prefixed strings, version, flags, then properties.
    let arc_type_at = 8 + len_at(fst, 4);
    let properties_at = arc_type_at + 4 + len_at(fst, arc_type_at) + 4 + 4;
    let mut out = fst.to_vec();
    out[properties_at..properties_at + 8].copy_from_slice(&properties.to_le_bytes());
    out
}

/// A serialized `SymbolTable` claiming `size` entries and holding
/// `entries`.
fn symbol_table(size: i64, entries: &[(&str, i64)]) -> Vec<u8> {
    let mut out = Vec::new();
    put_i32(&mut out, SYMBOL_TABLE_MAGIC);
    put_str(&mut out, b"");
    put_i64(&mut out, 0); // available key
    put_i64(&mut out, size);
    for (name, key) in entries {
        put_str(&mut out, name.as_bytes());
        put_i64(&mut out, *key);
    }
    out
}

/// An `sttable` archive of `entries` (keys must be ascending), laid out as
/// `STTableWriter` lays it out: magic, version, `[key, FST]` entries, the
/// offset vector (with its own count prefix), and the entry count.
fn sttable_with_version(version: i32, entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    put_i32(&mut out, STTABLE_MAGIC);
    put_i32(&mut out, version);
    let mut positions = Vec::new();
    for (key, fst) in entries {
        positions.push(i64::try_from(out.len()).unwrap());
        put_str(&mut out, key.as_bytes());
        out.extend_from_slice(fst);
    }
    let count = i64::try_from(positions.len()).unwrap();
    put_i64(&mut out, count);
    for position in positions {
        put_i64(&mut out, position);
    }
    put_i64(&mut out, count);
    out
}

fn sttable(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    sttable_with_version(STTABLE_VERSION, entries)
}

/// The same bytes opened both ways. The directory outlives the file-backed
/// archive, which keeps its file open.
struct Opened {
    _directory: tempfile::TempDir,
    file: openfst::Result<Far>,
    memory: openfst::Result<Far>,
}

impl Opened {
    fn each(&self) -> [(&'static str, &openfst::Result<Far>); 2] {
        [("Far::open", &self.file), ("Far::from_bytes", &self.memory)]
    }

    /// Both archives, which must have opened.
    fn both(&self) -> [(&'static str, &Far); 2] {
        self.each().map(|(how, far)| {
            let far = far
                .as_ref()
                .unwrap_or_else(|error| panic!("{how}: {error}"));
            (how, far)
        })
    }
}

fn open_both(bytes: &[u8]) -> Opened {
    let directory = tempfile::TempDir::new().unwrap();
    let path = directory.path().join("archive.far");
    std::fs::write(&path, bytes).unwrap();
    Opened {
        file: Far::open(&path),
        memory: Far::from_bytes(bytes),
        _directory: directory,
    }
}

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

/// Opening must fail both ways with `Error::Open`.
fn assert_open_rejects(what: &str, bytes: &[u8]) {
    let opened = open_both(bytes);
    for (how, far) in opened.each() {
        assert!(
            matches!(far, Err(Error::Open { .. })),
            "{what} via {how}: {far:?}"
        );
    }
}

/// Opening succeeds both ways (the index is sound) but reading `key`, as a
/// mutable or as a sorted FST, fails with `Operation::FarRead`.
fn assert_read_rejects(what: &str, key: &str, bytes: &[u8]) {
    let opened = open_both(bytes);
    for (how, far) in opened.both() {
        let read = far.get(key);
        assert!(
            matches!(
                read,
                Err(Error::Operation {
                    operation: Operation::FarRead,
                    ..
                })
            ),
            "{what} via {how}: get returned {read:?}"
        );
        let sorted = far.get_sorted(key, SortOrder::InputLabel).map(|_| ());
        assert!(
            matches!(
                sorted,
                Err(Error::Operation {
                    operation: Operation::FarRead,
                    ..
                })
            ),
            "{what} via {how}: get_sorted returned {sorted:?}"
        );
    }
}

/// A valid one-state `vector` entry: start state final, no arcs.
fn trivial_vector_entry() -> Vec<u8> {
    vector_fst(0, &[(0.0, Vec::new())])
}

// --- archives ------------------------------------------------------------------

#[test]
fn empty_path_is_an_open_error_not_a_read_of_stdin() {
    let started = Instant::now();
    match Far::open("") {
        Err(Error::Open {
            path: Some(path),
            message,
        }) => {
            assert_eq!(path, PathBuf::new());
            assert!(message.contains("empty"), "{message}");
        }
        other => panic!("expected an open error for the empty path, got {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn unknown_fst_types_are_rejected_without_loading_anything() {
    for fst_type in [
        &b"evil_dlopen_type"[..],
        b"\xff\xfe\xfd\xfc",
        b"compact8_string",
        b"const64",
    ] {
        let mut header = Header::vector(1, 0);
        header.fst_type = fst_type.to_vec();
        let entry = [header.bytes(), vector_body(&[(0.0, Vec::new())])].concat();
        let what = format!("fst type {fst_type:?}");

        // As the first entry its header is checked when the archive opens.
        assert_open_rejects(&what, &sttable(&[("a", entry.clone())]));

        // Behind a valid entry it is refused when read; the archive and
        // the valid entry stay usable.
        let archive = sttable(&[("a", trivial_vector_entry()), ("b", entry)]);
        assert_read_rejects(&what, "b", &archive);
        for (how, far) in open_both(&archive).both() {
            assert!(far.get("a").is_ok(), "{what} via {how}");
            assert_eq!(far.entry_names().unwrap(), vec!["a", "b"], "{how}");
        }
    }
}

#[test]
fn allocation_bombs_in_headers_are_rejected_instantly() {
    let started = Instant::now();
    let body = vector_body(&[(0.0, Vec::new())]);
    let with_header = |header: &Header| sttable(&[("a", [header.bytes(), body.clone()].concat())]);

    let huge_states = Header::vector(i64::from(i32::MAX), 0);
    assert_open_rejects("vector numstates = i32::MAX", &with_header(&huge_states));

    let mut huge_arcs = Header::vector(1, 0);
    huge_arcs.num_arcs = i64::MAX;
    assert_open_rejects("vector numarcs = i64::MAX", &with_header(&huge_arcs));

    let mut wrapping_arcs = Header::vector(1, 0);
    wrapping_arcs.num_arcs = 0x1000_0000_0000_0001;
    assert_open_rejects(
        "vector numarcs whose byte size wraps u64",
        &with_header(&wrapping_arcs),
    );

    let mut wrapping_states = Header::vector(0x1555_5555, 0);
    wrapping_states.num_states = 0x1555_5555_5555_5556;
    assert_open_rejects(
        "vector numstates whose byte size wraps u64",
        &with_header(&wrapping_states),
    );

    let huge_const_states = Header::constant(i64::from(i32::MAX), 0, 0);
    assert_open_rejects(
        "const numstates = i32::MAX",
        &with_header(&huge_const_states),
    );
    let huge_const_arcs = Header::constant(1, i64::from(u32::MAX), 0);
    assert_open_rejects("const numarcs = u32::MAX", &with_header(&huge_const_arcs));

    // A type-name length of i32::MAX: refused before the name is sized.
    let mut huge_type_name = Vec::new();
    put_i32(&mut huge_type_name, FST_MAGIC);
    put_i32(&mut huge_type_name, i32::MAX);
    huge_type_name.extend_from_slice(b"vector");
    assert_open_rejects(
        "fst_type length = i32::MAX",
        &sttable(&[("a", huge_type_name)]),
    );

    // Per-state arc counts live in the body, which is checked when the
    // entry is read.
    for narcs in [i64::MAX, 0x1000_0000_0000_0001, i64::from(i32::MAX)] {
        let mut entry = Header::vector(1, 0).bytes();
        put_f32(&mut entry, 0.0);
        put_i64(&mut entry, narcs);
        let archive = sttable(&[("a", entry)]);
        assert_read_rejects(&format!("per-state narcs = {narcs}"), "a", &archive);
    }

    // A symbol table claiming more entries than fit, with a size whose
    // byte count wraps u64.
    let mut with_symbols = Header::vector(1, 0);
    with_symbols.flags = HAS_OSYMBOLS;
    for size in [0x1555_5555_5555_5556, i64::MAX, i64::from(i32::MAX)] {
        let entry = [with_symbols.bytes(), symbol_table(size, &[]), body.clone()].concat();
        let archive = sttable(&[("a", entry)]);
        assert_read_rejects(&format!("symbol table size = {size}"), "a", &archive);
    }

    assert!(
        started.elapsed() < Duration::from_secs(10),
        "rejecting bad counts must not allocate or loop: took {:?}",
        started.elapsed()
    );
}

#[test]
fn vector_fst_without_a_state_count_is_rejected() {
    // `numstates = -1` tells OpenFST's reader to read states until the
    // stream ends, which inside an archive means into the next entry.
    let entry = [
        Header::vector(-1, 0).bytes(),
        vector_body(&[(0.0, Vec::new())]),
    ]
    .concat();
    assert_read_rejects("vector numstates = -1", "a", &sttable(&[("a", entry)]));
}

#[test]
fn out_of_range_states_labels_and_weights_are_rejected() {
    // The start state is in the header: refused on open.
    let header = Header::vector(2, 5);
    let entry = [
        header.bytes(),
        vector_body(&[(INF, Vec::new()), (0.0, Vec::new())]),
    ]
    .concat();
    assert_open_rejects("start state out of range", &sttable(&[("a", entry)]));
    let header = Header::constant(2, 0, 2);
    let mut entry = header.bytes();
    put_const_state(&mut entry, INF, 0, 0);
    put_const_state(&mut entry, 0.0, 0, 0);
    assert_open_rejects("const start state out of range", &sttable(&[("a", entry)]));

    // Everything else is in the body: refused when the entry is read.
    let two_states = |arc: RawArc| vector_fst(0, &[(INF, vec![arc]), (0.0, Vec::new())]);
    let cases: [(&str, Vec<u8>); 15] = [
        ("arc nextstate out of range", two_states((1, 1, 0.0, 9))),
        ("negative arc nextstate", two_states((1, 1, 0.0, -1))),
        ("negative ilabel", two_states((-1, 1, 0.0, 1))),
        ("negative olabel", two_states((1, -1, 0.0, 1))),
        ("NaN arc weight", two_states((1, 1, f32::NAN, 1))),
        ("-inf arc weight", two_states((1, 1, f32::NEG_INFINITY, 1))),
        (
            "NaN final weight",
            vector_fst(0, &[(f32::NAN, Vec::new()), (0.0, Vec::new())]),
        ),
        (
            "-inf final weight",
            vector_fst(0, &[(f32::NEG_INFINITY, Vec::new()), (0.0, Vec::new())]),
        ),
        (
            "const state with pos + narcs > numarcs",
            const_fst_with_state(0.0, 0, 5, &[(1, 1, 0.0, 0)]),
        ),
        (
            "const state with pos past numarcs",
            const_fst_with_state(0.0, 4, 0, &[(1, 1, 0.0, 0)]),
        ),
        (
            "const NaN final weight",
            const_fst_with_state(f32::NAN, 0, 1, &[(1, 1, 0.0, 0)]),
        ),
        (
            "const -inf final weight",
            const_fst_with_state(f32::NEG_INFINITY, 0, 1, &[(1, 1, 0.0, 0)]),
        ),
        (
            "const arc nextstate out of range",
            const_fst_with_state(0.0, 0, 1, &[(1, 1, 0.0, 7)]),
        ),
        (
            "const negative label",
            const_fst_with_state(0.0, 0, 1, &[(-2, 1, 0.0, 0)]),
        ),
        (
            "const NaN arc weight",
            const_fst_with_state(0.0, 0, 1, &[(1, 1, f32::NAN, 0)]),
        ),
    ];
    for (what, entry) in cases {
        assert_read_rejects(what, "a", &sttable(&[("a", entry)]));
    }
}

#[test]
fn const_epsilon_counts_must_match_the_arcs() {
    // The arc count bounds the epsilon counts: refused by the body check.
    let cases = [
        (
            "const niepsilons > narcs",
            const_fst_with_epsilons(2, 0, &[(1, 1, 0.0, 0)]),
        ),
        (
            "const noepsilons > narcs",
            const_fst_with_epsilons(0, 2, &[(1, 1, 0.0, 0)]),
        ),
        // In range, but not what the labels say: refused after the read.
        (
            "const niepsilons = 1 with a non-epsilon arc",
            const_fst_with_epsilons(1, 0, &[(1, 1, 0.0, 0)]),
        ),
        (
            "const noepsilons = 1 with a non-epsilon arc",
            const_fst_with_epsilons(0, 1, &[(1, 1, 0.0, 0)]),
        ),
        (
            "const niepsilons = 0 with an input-epsilon arc",
            const_fst_with_epsilons(0, 0, &[(0, 1, 0.0, 0)]),
        ),
        (
            "const noepsilons = 0 with an output-epsilon arc",
            const_fst_with_epsilons(0, 0, &[(1, 0, 0.0, 0)]),
        ),
    ];
    for (what, entry) in cases {
        assert_read_rejects(what, "a", &sttable(&[("a", entry)]));
    }

    // The same state with honest counts reads fine.
    let honest = const_fst_with_epsilons(1, 2, &[(0, 0, 0.0, 0), (1, 0, 0.0, 0)]);
    let opened = open_both(&sttable(&[("a", honest)]));
    for (how, far) in opened.both() {
        let fst = far
            .get("a")
            .unwrap_or_else(|error| panic!("{how}: {error}"));
        assert_eq!(fst.num_arcs_total(), 2, "{how}");
        let sorted = far
            .get_sorted("a", SortOrder::InputLabel)
            .unwrap_or_else(|error| panic!("{how}: {error}"));
        assert_eq!(sorted.num_arcs_total(), 2, "{how}");
    }
}

#[test]
fn forged_acyclic_property_does_not_send_path_enumeration_into_a_cycle() {
    // State 0 -> 1 on 1:1, state 1 -> 0 on 2:2, state 1 final: a cycle,
    // with the header swearing it is acyclic. OpenFST trusts a known
    // property bit without testing it, so the bit must not survive the read.
    let cyclic = vector_fst(
        0,
        &[(INF, vec![(1, 1, 0.0, 1)]), (0.0, vec![(2, 2, 0.0, 0)])],
    );
    let forged = with_properties(&cyclic, K_EXPANDED | K_MUTABLE | K_ACYCLIC);
    let opened = open_both(&sttable(&[("a", forged)]));
    for (how, far) in opened.both() {
        let fst = far
            .get("a")
            .unwrap_or_else(|error| panic!("{how}: {error}"));
        assert_eq!(fst.num_states(), 2, "{how}");
        assert!(!fst.properties().is_acyclic(), "{how}: forged bit survived");
        let paths = enumerate_paths(&fst, None).map(|paths| paths.len());
        assert!(
            matches!(
                paths,
                Err(Error::Operation {
                    operation: Operation::EnumeratePaths,
                    ..
                })
            ),
            "{how}: enumerate_paths on a cyclic FST returned {paths:?}"
        );
    }
}

#[test]
fn forged_sorted_property_does_not_skip_the_arc_sort() {
    // State 0 -> 1 on 2:10 then 1:20 (not input-sorted), state 1 final, with
    // the header swearing the arcs are input-label sorted.
    let unsorted_const = const_fst(
        0,
        &[
            (INF, vec![(2, 10, 0.5, 1), (1, 20, 1.0, 1)]),
            (0.0, Vec::new()),
        ],
    );
    let forged = with_properties(&unsorted_const, K_EXPANDED | K_ILABEL_SORTED);
    let opened = open_both(&sttable(&[("a", forged)]));
    for (how, far) in opened.both() {
        let stored = far
            .get("a")
            .unwrap_or_else(|error| panic!("{how}: {error}"));
        assert!(
            !stored.properties().is_input_label_sorted(),
            "{how}: forged bit survived"
        );

        let sorted = far
            .get_sorted("a", SortOrder::InputLabel)
            .unwrap_or_else(|error| panic!("{how}: {error}"));
        assert!(sorted.properties().is_input_label_sorted(), "{how}");
        let arcs: Vec<Tr> = sorted.arcs(state(0)).unwrap().collect();
        assert_eq!(arcs, vec![tr(1, 20, 1.0, 1), tr(2, 10, 0.5, 1)], "{how}");
        assert!(
            arcs.windows(2).all(|pair| pair[0].ilabel < pair[1].ilabel),
            "{how}: arcs not strictly ascending by input label: {arcs:?}"
        );

        // Composition needs the right side genuinely sorted.
        let input = LinearFst::from_labels(&[label(2)])
            .unwrap()
            .to_fst()
            .unwrap();
        let lattice = compose(&input, &sorted).unwrap_or_else(|error| panic!("{how}: {error}"));
        let best = shortest_path(&lattice)
            .unwrap()
            .expect("label 2 is accepted");
        assert_eq!(best.output_labels().collect::<Vec<_>>(), vec![label(10)]);
        assert_eq!(best.weight(), Weight::new(0.5), "{how}");
    }
}

#[test]
fn empty_sttable_opens_identically_from_a_file_and_from_bytes() {
    let opened = open_both(&sttable(&[]));
    for (how, far) in opened.both() {
        assert!(far.entry_names().unwrap().is_empty(), "{how}");
        assert!(!far.contains("x").unwrap(), "{how}");
        assert!(!far.contains("").unwrap(), "{how}");
        assert_eq!(far.far_type(), FarType::StTable, "{how}");
        assert_eq!(far.arc_type(), ArcType::Standard, "{how}");
        assert!(
            matches!(far.get("x"), Err(Error::EntryNotFound { key }) if key == "x"),
            "{how}"
        );
        assert!(
            matches!(
                far.get_sorted("x", SortOrder::InputLabel),
                Err(Error::EntryNotFound { key }) if key == "x"
            ),
            "{how}"
        );
    }
    assert!(opened.file.as_ref().unwrap().path().is_some());
    assert!(opened.memory.as_ref().unwrap().path().is_none());

    // The minimal form, without the offset vector's own count prefix, is
    // accepted too: OpenFST's reader only looks at the trailing count.
    let mut minimal = Vec::new();
    put_i32(&mut minimal, STTABLE_MAGIC);
    put_i32(&mut minimal, STTABLE_VERSION);
    put_i64(&mut minimal, 0);
    for (how, far) in open_both(&minimal).both() {
        assert!(far.entry_names().unwrap().is_empty(), "{how}");
    }

    // Only `kSTTableFileVersion` (1) is an sttable.
    assert_open_rejects("sttable version 2", &sttable_with_version(2, &[]));
    assert_open_rejects("sttable version 0", &sttable_with_version(0, &[]));
}

#[test]
fn other_archive_formats_are_rejected_by_name() {
    // A bare FST is not an archive: the error names the format and points
    // at the standalone readers.
    let mut bytes = Vec::new();
    put_i32(&mut bytes, FST_MAGIC);
    put_i32(&mut bytes, 1);
    put_i64(&mut bytes, 0);
    put_i64(&mut bytes, 0);
    let opened = open_both(&bytes);
    for (how, far) in opened.each() {
        match far {
            Err(Error::Open { message, .. }) => {
                assert!(message.contains("single-FST"), "{how}: {message}");
                assert!(message.contains("Fst::read_file"), "{how}: {message}");
                assert!(message.contains("Fst::read_bytes"), "{how}: {message}");
            }
            other => panic!("single-FST via {how}: expected an open error, got {other:?}"),
        }
    }

    // An stlist opens as a streaming archive: the same bytes after its
    // header read as an empty key, the end marker, so this one is empty.
    let mut bytes = Vec::new();
    put_i32(&mut bytes, STLIST_MAGIC);
    put_i32(&mut bytes, 1);
    put_i64(&mut bytes, 0);
    put_i64(&mut bytes, 0);
    let opened = open_both(&bytes);
    for (how, far) in opened.both() {
        assert_eq!(far.far_type(), FarType::StList, "{how}");
        assert_eq!(far.arc_type(), ArcType::Standard, "{how}");
        assert_eq!(far.iter().count(), 0, "{how}");
        for (what, result) in [
            ("entry_names", far.entry_names().map(|_| ())),
            ("contains", far.contains("x").map(|_| ())),
            ("get", far.get("x").map(|_| ())),
            (
                "get_sorted",
                far.get_sorted("x", SortOrder::InputLabel).map(|_| ()),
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
    }

    // Only `kSTListFileVersion` (1) is an stlist; a header with nothing
    // after it has no end marker, so it is truncated rather than empty.
    let mut bad_version = Vec::new();
    put_i32(&mut bad_version, STLIST_MAGIC);
    put_i32(&mut bad_version, 2);
    put_i32(&mut bad_version, 0);
    assert_open_rejects("stlist version 2", &bad_version);
    let mut truncated = Vec::new();
    put_i32(&mut truncated, STLIST_MAGIC);
    put_i32(&mut truncated, 1);
    assert_open_rejects("stlist without an end marker", &truncated);

    assert_open_rejects("bad magic", &[0u8; 32]);
    assert_open_rejects("too short", &[0u8; 15]);
}

#[test]
fn const_entries_are_read_sorted_and_unsorted() {
    // State 0 -> 1 on 2:10 (weight 0.5) and 1:20 (weight 1.0); state 1
    // final. Stored once sorted by input label, once not.
    let input_sorted = const_fst(
        0,
        &[
            (INF, vec![(1, 20, 1.0, 1), (2, 10, 0.5, 1)]),
            (0.0, Vec::new()),
        ],
    );
    let output_sorted = const_fst(
        0,
        &[
            (INF, vec![(2, 10, 0.5, 1), (1, 20, 1.0, 1)]),
            (0.0, Vec::new()),
        ],
    );
    let archive = sttable(&[("by_input", input_sorted), ("by_output", output_sorted)]);
    let opened = open_both(&archive);
    for (how, far) in opened.both() {
        assert_eq!(
            far.entry_names().unwrap(),
            vec!["by_input", "by_output"],
            "{how}"
        );
        assert_eq!(far.arc_type(), ArcType::Standard);
        for key in ["by_input", "by_output"] {
            let what = format!("{key} via {how}");

            let mutable = far.get(key).unwrap();
            assert_eq!(mutable.type_name().unwrap(), "vector", "{what}");
            assert_eq!(mutable.num_states(), 2, "{what}");
            assert_eq!(mutable.num_arcs_total(), 2, "{what}");
            assert_eq!(mutable.start(), Some(state(0)), "{what}");
            assert!(mutable.is_final(state(1)).unwrap(), "{what}");
            assert!(!mutable.is_final(state(0)).unwrap(), "{what}");
            let stored: Vec<Tr> = mutable.arcs(state(0)).unwrap().collect();
            let expected = if key == "by_input" {
                vec![tr(1, 20, 1.0, 1), tr(2, 10, 0.5, 1)]
            } else {
                vec![tr(2, 10, 0.5, 1), tr(1, 20, 1.0, 1)]
            };
            assert_eq!(stored, expected, "{what}: stored arc order");

            let by_input = far.get_sorted(key, SortOrder::InputLabel).unwrap();
            assert_eq!(by_input.type_name().unwrap(), "const", "{what}");
            assert_eq!(by_input.sort_order(), SortOrder::InputLabel);
            assert!(by_input.properties().is_input_label_sorted(), "{what}");
            assert_eq!(
                by_input.arcs(state(0)).unwrap().collect::<Vec<_>>(),
                vec![tr(1, 20, 1.0, 1), tr(2, 10, 0.5, 1)],
                "{what}"
            );

            let by_output = far.get_sorted(key, SortOrder::OutputLabel).unwrap();
            assert_eq!(by_output.type_name().unwrap(), "const", "{what}");
            assert_eq!(by_output.sort_order(), SortOrder::OutputLabel);
            assert!(by_output.properties().is_output_label_sorted(), "{what}");
            assert_eq!(
                by_output.arcs(state(0)).unwrap().collect::<Vec<_>>(),
                vec![tr(2, 10, 0.5, 1), tr(1, 20, 1.0, 1)],
                "{what}"
            );

            // Exact paths, in arc order, and the best of them.
            let paths = enumerate_paths(&by_input, None).unwrap();
            assert_eq!(paths.len(), 2, "{what}");
            assert_eq!(
                paths[0].triples().collect::<Vec<_>>(),
                vec![(label(1), label(20), Weight::new(1.0))],
                "{what}"
            );
            assert_eq!(
                paths[1].triples().collect::<Vec<_>>(),
                vec![(label(2), label(10), Weight::new(0.5))],
                "{what}"
            );
            let best = shortest_path(&by_output).unwrap().expect("two paths");
            assert_eq!(best.weight(), Weight::new(0.5), "{what}");
            assert_eq!(best.output_labels().collect::<Vec<_>>(), vec![label(10)]);

            // Composition against the input-sorted copy.
            let input = LinearFst::from_labels(&[label(2)])
                .unwrap()
                .to_fst()
                .unwrap();
            let lattice = compose(&input, &by_input).unwrap();
            let best = shortest_path(&lattice)
                .unwrap()
                .expect("label 2 is accepted");
            assert_eq!(best.output_labels().collect::<Vec<_>>(), vec![label(10)]);
            assert_eq!(best.weight(), Weight::new(0.5), "{what}");
            let input = LinearFst::from_labels(&[label(3)])
                .unwrap()
                .to_fst()
                .unwrap();
            assert_eq!(
                shortest_path(&compose(&input, &by_input).unwrap()).unwrap(),
                None
            );
        }
    }
}

/// Everything an archive offers, without panicking on anything.
fn exercise(bytes: &[u8]) -> bool {
    let Ok(far) = Far::from_bytes(bytes) else {
        return false;
    };
    let _ = far.far_type();
    let _ = far.arc_type();
    let _ = far.contains("TOKENIZE_AND_CLASSIFY");
    let Ok(names) = far.entry_names() else {
        return false;
    };
    for name in &names {
        let _ = far.contains(name);
        if let Ok(fst) = far.get(name) {
            let _ = fst.properties();
            let _ = fst.num_arcs_total();
            let _ = fst.input_symbols();
            let _ = fst.output_symbols();
            if let Some(start) = fst.start() {
                let _ = fst.arcs(start);
            }
        }
        let _ = far.get_sorted(name, SortOrder::InputLabel);
    }
    true
}

#[test]
fn mutated_toy_archives_never_panic() {
    let original = std::fs::read(testdata("toy_classify.far")).unwrap();
    assert!(exercise(&original), "the fixture itself must open");
    let len = original.len();
    // xorshift64: the same mutations on every run.
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let patterns: [[u8; 4]; 4] = [
        [0xff, 0xff, 0xff, 0xff],
        [0xff, 0xff, 0xff, 0x7f],
        [0x00, 0x00, 0x00, 0x80],
        [0x01, 0x00, 0x00, 0x10],
    ];
    let mut opened = 0usize;
    let directory = tempfile::TempDir::new().unwrap();
    for round in 0..200u64 {
        let mut mutated = original.clone();
        let offset = usize::try_from(next() % u64::try_from(len).unwrap()).unwrap();
        match round % 7 {
            0 => mutated[offset] ^= 0xff,
            1 => mutated[offset] = 0,
            2 | 3 => {
                let pattern = patterns[usize::try_from(next() % 4).unwrap()];
                let at = offset.min(len - 4);
                mutated[at..at + 4].copy_from_slice(&pattern);
            }
            4 => mutated.truncate(offset),
            5 => {
                // The archive header and the first entry's FST header.
                let at = usize::try_from(next() % 100).unwrap();
                mutated[at] ^= 0x55;
            }
            _ => {
                // The offset table and entry count at the end.
                let at = len - 1 - usize::try_from(next() % 24).unwrap();
                mutated[at] ^= 0x55;
            }
        }
        if exercise(&mutated) {
            opened += 1;
        }
        // A sample of the same mutations through the file-backed reader.
        if round % 20 == 0 {
            let path = directory.path().join(format!("mutated-{round}.far"));
            std::fs::write(&path, mutated.as_slice()).unwrap();
            if let Ok(far) = Far::open(&path) {
                let _ = far.entry_names();
                let _ = far.get("TOKENIZE_AND_CLASSIFY");
                let _ = far.get_sorted("TOKENIZE_AND_CLASSIFY", SortOrder::InputLabel);
            }
        }
    }
    println!("{opened} of 200 mutated archives still opened");
}

// --- weights, labels, deltas, counts -----------------------------------------------

/// A two-state transducer with one arc, for operations that need a lattice.
fn one_arc() -> Fst {
    let mut fst = Fst::new();
    let start = fst.add_state();
    let end = fst.add_state();
    fst.set_start(start).unwrap();
    fst.set_final(end, Weight::ONE).unwrap();
    fst.add_arc(start, tr(1, 2, 0.5, 1)).unwrap();
    fst
}

#[test]
fn non_member_weights_are_rejected_everywhere() {
    for bad in [Weight::NO_WEIGHT, Weight::new(f32::NEG_INFINITY)] {
        assert!(!bad.is_member());
        let mut fst = one_arc();
        assert_eq!(fst.set_final(state(1), bad), Err(Error::InvalidWeight));
        assert_eq!(
            fst.add_arc(state(0), Tr::new(label(1), label(1), bad, state(1))),
            Err(Error::InvalidWeight)
        );
        assert_eq!(fst.prune(bad), Err(Error::InvalidWeight));
        // The rejected calls changed nothing.
        assert_eq!(fst.num_arcs_total(), 1);
        assert_eq!(fst.final_weight(state(1)).unwrap(), Weight::ONE);

        let options = NBestOptions::new().with_prune_threshold(bad);
        assert!(options
            .prune_threshold()
            .is_some_and(|threshold| !threshold.is_member()));
        // A non-member threshold is refused outright: NaN never compares
        // as "no pruning".
        assert_eq!(n_best(&fst, 2, &options), Err(Error::InvalidWeight));
        assert!(matches!(
            NBestSearch::try_new(&fst, &options),
            Err(Error::InvalidWeight)
        ));
    }
    // A member threshold on the same lattice works, so the rejections
    // above are about the weight, not the lattice.
    let options = NBestOptions::new().with_prune_threshold(Weight::new(1.0));
    assert_eq!(n_best(&one_arc(), 2, &options).unwrap().len(), 1);
    let mut fst = one_arc();
    fst.prune(Weight::new(1.0)).unwrap();
    assert_eq!(fst.num_arcs_total(), 1);
}

#[test]
fn labels_and_state_ids_reject_values_openfst_cannot_hold() {
    assert_eq!(
        Label::try_from(-1i32),
        Err(Error::InvalidLabel { label: -1 })
    );
    assert_eq!(
        Label::try_from(-1i64),
        Err(Error::InvalidLabel { label: -1 })
    );
    let beyond = i64::from(i32::MAX) + 1;
    assert_eq!(
        Label::try_from(beyond),
        Err(Error::InvalidLabel { label: beyond })
    );
    assert_eq!(
        Label::try_from(u32::MAX),
        Err(Error::InvalidLabel {
            label: i64::from(u32::MAX)
        })
    );
    assert_eq!(Label::try_from(7i64), Ok(label(7)));
    assert_eq!(Label::try_from(0u32), Ok(Label::EPSILON));
    assert_eq!(
        StateId::try_from(-1i32),
        Err(Error::InvalidStateId { raw: -1 })
    );
    assert_eq!(
        StateId::try_from(u32::MAX),
        Err(Error::InvalidStateId {
            raw: i64::from(u32::MAX)
        })
    );
    assert_eq!(StateId::try_from(5usize), Ok(state(5)));
    assert_eq!(Label::from_raw(-7), None);
    assert_eq!(StateId::from_raw(-7), None);
}

#[test]
fn deltas_must_be_positive_and_finite() {
    let fst = one_arc();
    assert_eq!(
        NBestSearch::try_new(&fst, &NBestOptions::new().with_delta(1e-6))
            .unwrap()
            .paths(2)
            .unwrap()
            .len(),
        1
    );
    for delta in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let options = NBestOptions::new().with_delta(delta);
        let search = NBestSearch::try_new(&fst, &options).map(|_| ());
        assert!(
            matches!(
                search,
                Err(Error::Operation {
                    operation: Operation::NBest,
                    ..
                })
            ),
            "delta {delta}: {search:?}"
        );
        let paths = n_best(&fst, 2, &options);
        assert!(
            matches!(
                paths,
                Err(Error::Operation {
                    operation: Operation::NBest,
                    ..
                })
            ),
            "delta {delta}: {paths:?}"
        );
    }
}

#[cfg(target_pointer_width = "64")]
#[test]
fn counts_beyond_i32_are_rejected_before_crossing_the_bridge() {
    let fst = one_arc();
    let beyond = usize::try_from(i32::MAX).unwrap() + 1;
    for count in [beyond, usize::MAX] {
        assert!(matches!(
            shortest_paths(&fst, count),
            Err(Error::Operation {
                operation: Operation::ShortestPath,
                ..
            })
        ));
        assert!(matches!(
            enumerate_paths(&fst, Some(count)),
            Err(Error::Operation {
                operation: Operation::EnumeratePaths,
                ..
            })
        ));
        let capped = NBestOptions::new().with_state_cap(count);
        assert!(matches!(
            NBestSearch::try_new(&fst, &capped).map(|_| ()),
            Err(Error::Operation {
                operation: Operation::NBest,
                ..
            })
        ));
        assert!(matches!(
            n_best(&fst, 1, &capped),
            Err(Error::Operation {
                operation: Operation::NBest,
                ..
            })
        ));
        let search = NBestSearch::try_new(&fst, &NBestOptions::new()).unwrap();
        assert!(matches!(
            search.paths(count),
            Err(Error::Operation {
                operation: Operation::NBest,
                ..
            })
        ));
        assert!(matches!(
            n_best(&fst, count, &NBestOptions::new()),
            Err(Error::Operation {
                operation: Operation::NBest,
                ..
            })
        ));
    }
    // The largest count that fits still works.
    let largest = usize::try_from(i32::MAX).unwrap();
    assert_eq!(shortest_paths(&fst, largest).unwrap().len(), 1);
    assert_eq!(enumerate_paths(&fst, Some(largest)).unwrap().len(), 1);
}

#[test]
fn diverging_shortest_distances_are_an_error_not_a_crash() {
    // A self-loop of weight -1e38 drives the shortest distance to -inf,
    // which OpenFST reports as NoWeight; pruning must notice.
    let mut fst = Fst::new();
    let start = fst.add_state();
    let end = fst.add_state();
    fst.set_start(start).unwrap();
    fst.set_final(end, Weight::ONE).unwrap();
    fst.add_arc(
        start,
        Tr::new(label(1), label(1), Weight::new(-1e38), start),
    )
    .unwrap();
    fst.add_arc(start, Tr::new(label(2), label(2), Weight::ONE, end))
        .unwrap();

    let mut pruned = fst.clone();
    let outcome = pruned.prune(Weight::new(1.0));
    assert!(
        matches!(
            outcome,
            Err(Error::Operation {
                operation: Operation::Prune,
                ..
            })
        ),
        "{outcome:?}"
    );
    let options = NBestOptions::new().with_prune_threshold(Weight::new(1.0));
    let outcome = n_best(&fst, 2, &options);
    assert!(
        matches!(
            outcome,
            Err(Error::Operation {
                operation: Operation::NBest,
                ..
            })
        ),
        "{outcome:?}"
    );
}

// --- diagnostics ---------------------------------------------------------------

/// Two FSTs neither of which is sorted on the labels composition matches.
fn unsorted_pair() -> (Fst, Fst) {
    fn two_arcs(on_output: bool) -> Fst {
        let mut fst = Fst::new();
        let start = fst.add_state();
        let end = fst.add_state();
        fst.set_start(start).unwrap();
        fst.set_final(end, Weight::ONE).unwrap();
        for raw in [9, 5] {
            let arc = if on_output {
                tr(1, raw, 0.0, 1)
            } else {
                tr(raw, 1, 0.0, 1)
            };
            fst.add_arc(start, arc).unwrap();
        }
        fst
    }
    (two_arcs(true), two_arcs(false))
}

fn compose_diagnostic() -> String {
    let (left, right) = unsorted_pair();
    match compose(&left, &right) {
        Err(Error::Operation { operation, message }) => {
            assert_eq!(operation, Operation::Compose);
            message
        }
        other => panic!("expected a compose error, got {other:?}"),
    }
}

#[test]
fn compose_errors_carry_openfst_diagnostics() {
    let message = compose_diagnostic();
    assert!(message.contains("ComposeFst"), "{message}");
    assert!(
        message.contains("cannot match on output labels"),
        "{message}"
    );
    assert!(message.contains("sort?"), "{message}");
    assert!(!message.contains("went to stderr"), "{message}");
}

#[test]
fn diagnostics_are_captured_per_thread() {
    let workers: Vec<_> = (0..8)
        .map(|index| {
            thread::spawn(move || {
                for round in 0..25 {
                    let message = compose_diagnostic();
                    assert_eq!(
                        message.matches("cannot match on output labels").count(),
                        1,
                        "thread {index} round {round}: {message}"
                    );
                    assert!(!message.contains("went to stderr"), "{message}");
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
}

// --- idiomatic API ---------------------------------------------------------------

#[test]
fn fst_view_is_object_safe() {
    let rule = one_arc();
    let sorted = rule.clone().into_sorted(SortOrder::InputLabel).unwrap();
    let input = LinearFst::from_labels(&[label(1)])
        .unwrap()
        .to_fst()
        .unwrap();
    let input_view: &dyn FstView = &input;
    let rule_view: &dyn FstView = &rule;
    let sorted_view: &dyn FstView = &sorted;

    assert_eq!(rule_view.num_states(), 2);
    assert_eq!(sorted_view.type_name().unwrap(), "const");
    let lattice = compose(input_view, sorted_view).unwrap();
    let lattice_view: &dyn FstView = &lattice;
    let best = shortest_path(lattice_view).unwrap().expect("accepted");
    assert_eq!(best.weight(), Weight::new(0.5));
    assert_eq!(shortest_paths(lattice_view, 4).unwrap().len(), 1);
    assert_eq!(enumerate_paths(lattice_view, None).unwrap().len(), 1);
    assert_eq!(
        n_best(lattice_view, 4, &NBestOptions::new()).unwrap().len(),
        1
    );
    let search = NBestSearch::try_new(lattice_view, &NBestOptions::new()).unwrap();
    assert_eq!(search.paths(4).unwrap().len(), 1);
    assert_eq!(
        n_best(sorted_view, 4, &NBestOptions::new()).unwrap().len(),
        1
    );
    assert!(!lattice_view.is_empty());
    assert!(Fst::new().is_empty());
    assert_eq!(lattice_view.num_arcs_total(), 1);
    let last = StateId::try_from(lattice.num_states() - 1).unwrap();
    assert!(lattice_view.is_final(last).unwrap());
    assert!(!lattice_view.is_final(state(0)).unwrap());
    assert!(matches!(
        lattice_view.is_final(state(99)),
        Err(Error::InvalidState { .. })
    ));
}

#[test]
fn arcs_iterator_traits() {
    let mut fst = one_arc();
    fst.add_arc(state(0), tr(3, 4, 0.25, 1)).unwrap();
    fst.add_arc(state(0), tr(5, 6, 0.75, 0)).unwrap();
    let forward: Vec<Tr> = fst.arcs(state(0)).unwrap().collect();
    assert_eq!(
        forward,
        vec![tr(1, 2, 0.5, 1), tr(3, 4, 0.25, 1), tr(5, 6, 0.75, 0)]
    );

    let arcs = fst.arcs(state(0)).unwrap();
    assert_eq!(arcs.len(), 3);
    assert_eq!(arcs.size_hint(), (3, Some(3)));
    assert!(format!("{arcs:?}").contains("Arcs"));
    let cloned = arcs.clone();
    assert_eq!(cloned.count(), 3);
    assert_eq!(
        arcs.clone().rev().collect::<Vec<_>>(),
        forward.iter().rev().copied().collect::<Vec<_>>()
    );
    assert_eq!(arcs.clone().nth(1), Some(forward[1]));
    assert_eq!(arcs.clone().last(), Some(forward[2]));
    let mut back = arcs.clone();
    assert_eq!(back.next_back(), Some(forward[2]));
    assert_eq!(back.len(), 2);
    assert_eq!(back.next(), Some(forward[0]));
    assert_eq!(back.next(), Some(forward[1]));
    assert_eq!(back.next(), None);
    assert_eq!(back.next(), None, "fused");
    assert_eq!(back.next_back(), None, "fused");
    let mut fused = arcs;
    assert_eq!(fused.by_ref().count(), 3);
    assert_eq!(fused.len(), 0);
    assert_eq!(fused.next(), None);
}

#[test]
fn properties_hash_and_debug() {
    let acceptor = LinearFst::from_bytes(b"ab").unwrap().to_fst().unwrap();
    let transducer = one_arc();
    let mut seen = HashSet::new();
    assert!(seen.insert(acceptor.properties()));
    assert!(!seen.insert(acceptor.properties()), "same bits, same hash");
    assert!(seen.insert(transducer.properties()));
    let rendered = format!("{:?}", acceptor.properties());
    assert!(rendered.starts_with("Properties("), "{rendered}");
    assert!(rendered.contains("EXPANDED | MUTABLE"), "{rendered}");
    assert!(rendered.contains(" | ACCEPTOR | "), "{rendered}");
    assert!(!rendered.contains("NOT_ACCEPTOR"), "{rendered}");
    assert!(rendered.contains(" | ACYCLIC | "), "{rendered}");
    assert!(!rendered.contains("CYCLIC | ACYCLIC"), "{rendered}");
    assert!(rendered.contains(" | NO_EPSILONS | "), "{rendered}");
    assert!(rendered.contains("STRING"), "{rendered}");
    assert!(!rendered.contains("NOT_STRING"), "{rendered}");
    assert!(!rendered.contains("ERROR"), "{rendered}");
    let rendered = format!("{:?}", transducer.properties());
    assert!(!rendered.contains(" ACCEPTOR"), "{rendered}");
    assert!(rendered.contains("NOT_ACCEPTOR"), "{rendered}");
    assert!(rendered.contains(" | INPUT_LABEL_SORTED | "), "{rendered}");
    assert!(!rendered.contains("NOT_INPUT_LABEL_SORTED"), "{rendered}");
    assert_eq!(acceptor.properties().bits(), acceptor.properties().bits());
    assert_eq!(format!("{:?}", Properties::EMPTY), "Properties(NONE)");
    assert_eq!(
        format!("{:?}", Properties::ERROR | Properties::ACYCLIC),
        "Properties(ERROR | ACYCLIC)"
    );
}

#[test]
fn path_conversions() {
    let mut fst = one_arc();
    let next = fst.add_state();
    fst.set_final(next, Weight::new(0.25)).unwrap();
    fst.set_final(state(1), Weight::ZERO).unwrap();
    fst.add_arc(state(1), tr(3, 4, 1.0, 2)).unwrap();
    let path = shortest_path(&fst).unwrap().expect("one path");
    assert_eq!(path.len(), 2);
    assert_eq!(path.final_weight(), Weight::new(0.25));
    assert_eq!(path.weight(), Weight::new(1.75));

    let slice: &[Tr] = path.as_ref();
    assert_eq!(slice, path.trs());
    assert_eq!(path.iter().count(), 2);
    assert_eq!(path.iter().copied().collect::<Vec<_>>(), path.trs());
    let mut by_ref = Vec::new();
    for tr in &path {
        by_ref.push(*tr);
    }
    assert_eq!(by_ref, path.trs());
    let mut by_value = Vec::new();
    for tr in path.clone() {
        by_value.push(tr);
    }
    assert_eq!(by_value, path.trs());
    assert_eq!(path.clone().into_trs(), by_value);
    assert_eq!(
        path.triples().collect::<Vec<_>>(),
        vec![
            (label(1), label(2), Weight::new(0.5)),
            (label(3), label(4), Weight::new(1.0))
        ]
    );
    assert_eq!(
        openfst::Path::new(by_ref, Weight::new(0.25)),
        path,
        "a path rebuilt from its parts"
    );
}

#[test]
fn symbol_table_conversions() {
    let table: SymbolTable = [
        (label(1), "a".to_owned()),
        (label(2), "b".to_owned()),
        (label(1), "c".to_owned()),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        table,
        SymbolTable::from_pairs([(label(1), "c"), (label(2), "b")])
    );
    assert_ne!(table, SymbolTable::default());
    assert_eq!(table.len(), 2);
    assert_eq!(table.name(label(1)), Some("c"));
    assert_eq!(table.label("a"), None);
    let mut by_ref = Vec::new();
    for (key, name) in &table {
        by_ref.push((key, name.to_owned()));
    }
    let by_value: Vec<(Label, String)> = table.clone().into_iter().collect();
    assert_eq!(by_ref, by_value);
    assert_eq!(
        by_value,
        vec![(label(1), "c".to_owned()), (label(2), "b".to_owned())]
    );
    let roundtrip: SymbolTable = by_value.into_iter().collect();
    assert_eq!(roundtrip, table);
}

#[test]
fn error_traits() {
    let invalid = vec![0xffu8];
    let source = std::str::from_utf8(&invalid).unwrap_err();
    let invalid = Error::InvalidUtf8 {
        what: "symbol table name for label 97".to_owned(),
        bytes: vec![0xff],
        source,
    };
    assert_eq!(invalid.clone(), invalid);
    assert!(std::error::Error::source(&invalid).is_some());
    assert!(invalid.to_string().contains("not valid UTF-8"));
    for other in [
        Error::InvalidWeight,
        Error::InvalidLabel { label: -1 },
        Error::InvalidStateId { raw: -1 },
        Error::InvalidState { state: state(3) },
        Error::EntryNotFound {
            key: "x".to_owned(),
        },
        Error::StateCapExceeded { cap: 1, reached: 2 },
        Error::Open {
            path: None,
            message: "bad".to_owned(),
        },
        Error::Operation {
            operation: Operation::Compose,
            message: "bad".to_owned(),
        },
    ] {
        assert!(std::error::Error::source(&other).is_none(), "{other:?}");
        assert_eq!(other.clone(), other);
        assert!(!other.to_string().is_empty());
    }
    assert_eq!(Operation::Compose.name(), "compose");
    assert_eq!(Operation::FarRead.to_string(), "FAR read");
}

#[test]
fn n_best_search_debug_and_send() {
    let lattice = one_arc();
    let search = NBestSearch::try_new(&lattice, &NBestOptions::new()).unwrap();
    let rendered = format!("{search:?}");
    assert!(rendered.contains("NBestSearch"), "{rendered}");
    assert!(rendered.contains("state_cap"), "{rendered}");
    let paths = thread::spawn(move || search.paths(2))
        .join()
        .unwrap()
        .unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].weight(), Weight::new(0.5));
}
