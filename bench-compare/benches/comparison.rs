//! Criterion comparison of `openfst`, `rustfst` and raw OpenFST C++ on the
//! fixtures of `bench_compare`: every group runs the same operation on the
//! same automaton through each engine, with identical warmup and timing.

#![warn(clippy::pedantic)]

use std::hint::black_box;

use bench_compare::engines::{CppEngine, OpenFstEngine, RustFstEngine};
use bench_compare::{Engine, Fixtures};
use criterion::measurement::WallTime;
use criterion::{criterion_group, criterion_main, BatchSize, BenchmarkGroup, Criterion};

type Group<'a> = BenchmarkGroup<'a, WallTime>;

/// Runs `$bench::<E>` for each of the three engines.
macro_rules! three_way {
    ($bench:ident, $group:expr, $fixtures:expr) => {
        $bench::<OpenFstEngine>($group, $fixtures);
        $bench::<RustFstEngine>($group, $fixtures);
        $bench::<CppEngine>($group, $fixtures);
    };
}

fn construct<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::build_and_sort(black_box(&fixtures.transducer)).expect("build"));
    });
}

fn read_bytes<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::read_bytes(black_box(&fixtures.transducer_bytes)).expect("read"));
    });
}

fn write_bytes<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    let fst = E::read_bytes(&fixtures.transducer_bytes).expect("read");
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::write_bytes(black_box(&fst)).expect("write"));
    });
}

fn compose_synthetic<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    let left = E::linear(&fixtures.synthetic_input).expect("linear");
    let right = E::sorted_from_bytes(&fixtures.transducer_bytes).expect("sorted");
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::compose(black_box(&left), black_box(&right)).expect("compose"));
    });
}

fn compose_toy_grammar<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    let left = E::linear(&fixtures.toy_input).expect("linear");
    let right = E::sorted_from_bytes(&fixtures.toy_grammar_bytes).expect("sorted");
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::compose(black_box(&left), black_box(&right)).expect("compose"));
    });
}

fn rm_epsilon<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    let fst = E::read_bytes(&fixtures.epsilon_bytes).expect("read");
    group.bench_function(E::NAME, |bencher| {
        bencher.iter_batched(
            || fst.clone(),
            |mut fst| {
                E::rm_epsilon(&mut fst).expect("rm_epsilon");
                fst
            },
            BatchSize::SmallInput,
        );
    });
}

fn determinize_and_minimize<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    let fst = E::read_bytes(&fixtures.nondeterministic_bytes).expect("read");
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::determinize_and_minimize(black_box(&fst)).expect("determinize"));
    });
}

fn shortest_path_1best<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    let fst = E::read_bytes(&fixtures.lattice_bytes).expect("read");
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::shortest_path(black_box(&fst), 1).expect("shortest path"));
    });
}

fn shortest_path_8best<E: Engine>(group: &mut Group<'_>, fixtures: &Fixtures) {
    let fst = E::read_bytes(&fixtures.lattice_bytes).expect("read");
    group.bench_function(E::NAME, |bencher| {
        bencher.iter(|| E::shortest_path(black_box(&fst), 8).expect("shortest paths"));
    });
}

fn bench_construct_and_arc_sort(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("construct_and_arc_sort");
    three_way!(construct, &mut group, fixtures);
    group.finish();
}

fn bench_fst_read_bytes(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("fst_read_bytes");
    three_way!(read_bytes, &mut group, fixtures);
    group.finish();
}

fn bench_fst_write_bytes(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("fst_write_bytes");
    three_way!(write_bytes, &mut group, fixtures);
    group.finish();
}

fn bench_compose_synthetic(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("compose_synthetic");
    three_way!(compose_synthetic, &mut group, fixtures);
    group.finish();
}

fn bench_compose_toy_grammar(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("compose_toy_grammar");
    three_way!(compose_toy_grammar, &mut group, fixtures);
    group.finish();
}

fn bench_rm_epsilon(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("rm_epsilon");
    three_way!(rm_epsilon, &mut group, fixtures);
    group.finish();
}

fn bench_determinize_and_minimize(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("determinize_and_minimize");
    three_way!(determinize_and_minimize, &mut group, fixtures);
    group.finish();
}

fn bench_shortest_path_1best(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("shortest_path_1best");
    three_way!(shortest_path_1best, &mut group, fixtures);
    group.finish();
}

fn bench_shortest_path_8best(criterion: &mut Criterion) {
    let fixtures = Fixtures::get();
    let mut group = criterion.benchmark_group("shortest_path_8best");
    three_way!(shortest_path_8best, &mut group, fixtures);
    group.finish();
}

criterion_group!(
    benches,
    bench_construct_and_arc_sort,
    bench_fst_read_bytes,
    bench_fst_write_bytes,
    bench_compose_synthetic,
    bench_compose_toy_grammar,
    bench_rm_epsilon,
    bench_determinize_and_minimize,
    bench_shortest_path_1best,
    bench_shortest_path_8best,
);
criterion_main!(benches);
