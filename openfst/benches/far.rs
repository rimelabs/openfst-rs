//! Criterion benchmarks over a classifier FAR: loading, composition,
//! epsilon removal, one-best and encoded n-best.
//!
//! By default the toy FAR from `testdata/` is used, so `cargo bench` works
//! from a clean checkout. Point `OPENFST_RS_BENCH_FAR` at a real
//! `tokenize_and_classify.far` (and optionally set `OPENFST_RS_BENCH_ENTRY`
//! and `OPENFST_RS_BENCH_SENTENCE`) to measure a production grammar;
//! `OPENFST_RS_BENCH_TOY_FAR` overrides the location of the toy archive.

use std::path::Path;

use criterion::{criterion_group, criterion_main, Criterion};
use openfst::{
    compose, n_best, shortest_path, Far, LinearFst, NBestOptions, SortOrder, SortedFst, Weight,
};

struct Setup {
    path: String,
    entry: String,
    sentence: Vec<u8>,
}

fn setup() -> Setup {
    let toy = std::env::var("OPENFST_RS_BENCH_TOY_FAR").unwrap_or_else(|_| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/toy_classify.far")
            .to_string_lossy()
            .into_owned()
    });
    let path = std::env::var("OPENFST_RS_BENCH_FAR").unwrap_or_else(|_| toy.clone());
    let is_toy = path == toy;
    let entry = std::env::var("OPENFST_RS_BENCH_ENTRY")
        .unwrap_or_else(|_| "TOKENIZE_AND_CLASSIFY".to_owned());
    let sentence = std::env::var("OPENFST_RS_BENCH_SENTENCE")
        .map(String::into_bytes)
        .unwrap_or_else(|_| {
            if is_toy {
                b"I have 42 apples and 7 pears and 100 plums".to_vec()
            } else {
                b"The meeting is at 4:30 on May 12, 2024 and costs $4.20.".to_vec()
            }
        });
    Setup {
        path,
        entry,
        sentence,
    }
}

fn load(setup: &Setup) -> SortedFst {
    Far::open(&setup.path)
        .unwrap()
        .get_sorted(&setup.entry, SortOrder::InputLabel)
        .unwrap()
}

fn bench_load(criterion: &mut Criterion) {
    let setup = setup();
    let mut group = criterion.benchmark_group("load");
    group.bench_function("open_and_get", |bencher| {
        bencher.iter(|| Far::open(&setup.path).unwrap().get(&setup.entry).unwrap())
    });
    group.bench_function("open_and_get_sorted", |bencher| {
        bencher.iter(|| load(&setup))
    });
    group.bench_function("into_sorted", |bencher| {
        bencher.iter_batched(
            || Far::open(&setup.path).unwrap().get(&setup.entry).unwrap(),
            |grammar| grammar.into_sorted(SortOrder::InputLabel).unwrap(),
            criterion::BatchSize::SmallInput,
        )
    });
    group.finish();
}

fn bench_search(criterion: &mut Criterion) {
    let setup = setup();
    let grammar = load(&setup);
    let input = LinearFst::from_bytes(&setup.sentence)
        .unwrap()
        .to_fst()
        .unwrap();
    let lattice = {
        let mut lattice = compose(&input, &grammar).unwrap();
        lattice.rm_epsilon().unwrap();
        lattice
    };
    let options = NBestOptions::new().with_prune_threshold(Weight::new(210.0));

    let mut group = criterion.benchmark_group("search");
    group.bench_function("compose", |bencher| {
        bencher.iter(|| compose(&input, &grammar).unwrap())
    });
    group.bench_function("compose_and_rm_epsilon", |bencher| {
        bencher.iter(|| {
            let mut lattice = compose(&input, &grammar).unwrap();
            lattice.rm_epsilon().unwrap();
            lattice
        })
    });
    group.bench_function("shortest_path", |bencher| {
        bencher.iter(|| shortest_path(&lattice).unwrap())
    });
    group.bench_function("n_best_8", |bencher| {
        bencher.iter(|| n_best(&lattice, 8, &options).unwrap())
    });
    group.finish();
}

criterion_group!(benches, bench_load, bench_search);
criterion_main!(benches);
