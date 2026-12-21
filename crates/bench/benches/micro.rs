//! Divan microbenchmarks for the engine hot paths.
//! Run with: cargo bench -p snake-bench --bench micro

use std::sync::{Arc, LazyLock};

use divan::counter::ItemsCount;
use snake_engine::*;

fn geo() -> Arc<Geometry> {
    static G: LazyLock<Arc<Geometry>> = LazyLock::new(|| Arc::new(Geometry::new(11, 11)));
    G.clone()
}

/// Standard 4-player opening.
fn start() -> Board {
    let g = geo();
    let mut b = Board::new(g.clone(), 4);
    for (x, y) in [(1, 1), (9, 9), (1, 9), (9, 1)] {
        let c = g.cell(x, y);
        b.add_snake(100, &[c, c, c]);
    }
    for (x, y) in [(5, 5), (2, 0), (8, 10), (0, 8), (10, 2)] {
        b.set_food(g.cell(x, y), true);
    }
    b
}

/// Mid-game positions with 4 snakes from semi-random play.
fn sample_positions(count: usize) -> Vec<Board> {
    let g = geo();
    let mut rng = DotNetRandom::new(9);
    let mut res = Vec::new();
    let starts = [(1, 1), (9, 9), (1, 9), (9, 1)];
    while res.len() < count {
        let mut b = Board::new(g.clone(), 4);
        for &(x, y) in &starts {
            let c = g.cell(x, y);
            b.add_snake(100, &[c, c, c]);
        }
        b.set_food(g.cell(5, 5), true);
        let mut moves = vec![Dir::Up; 4];
        while b.alive_count() >= 2 && b.turn() < 90 && res.len() < count {
            for (s, mv) in moves.iter_mut().enumerate().take(4) {
                *mv = Dir::from_index(rng.next_usize(4));
                for _ in 0..4 {
                    let nb = g.neighbor(b.head(s), *mv);
                    if nb < 0 || b.occupancy(nb) > 0 {
                        *mv = Dir::from_index(rng.next_usize(4));
                    }
                }
            }
            b.step(&moves);
            if rng.next_usize(100) < 20 {
                b.set_food(rng.next_usize(g.cells()) as i32, true);
            }
            if b.turn() >= 15 && b.turn() % 12 == 0 && b.alive(0) && b.alive_count() >= 2 {
                res.push(b.clone_board());
            }
        }
    }
    res
}

/// A scripted opening playout for stepping/copy_from.
fn playout() -> (Board, Vec<Vec<Dir>>) {
    let g = geo();
    let init = start();
    let mut rng = DotNetRandom::new(12345);
    let mut b = init.clone_board();
    let mut moves = vec![Dir::Up; 4];
    let mut seq = Vec::new();
    while b.alive_count() >= 2 && b.turn() < 80 {
        for (s, mv) in moves.iter_mut().enumerate().take(4) {
            *mv = Dir::from_index(rng.next_usize(4));
            for _ in 0..4 {
                let nb = g.neighbor(b.head(s), *mv);
                if nb < 0 || b.occupancy(nb) > 0 {
                    *mv = Dir::from_index(rng.next_usize(4));
                }
            }
        }
        seq.push(moves.clone());
        b.step(&moves);
        if rng.next_usize(100) < 15 {
            let c = rng.next_usize(g.cells()) as i32;
            if b.occupancy(c) == 0 {
                b.set_food(c, true);
            }
        }
    }
    (init, seq)
}

#[divan::bench]
fn copy_and_step(bencher: divan::Bencher) {
    let (init, seq) = playout();
    let mut b = Board::new(geo(), 4);
    bencher.counter(ItemsCount::new(seq.len())).bench_local(|| {
        b.copy_from(&init);
        for moves in &seq {
            b.step(moves);
        }
        std::hint::black_box(&b);
    });
}

#[divan::bench]
fn evaluate(bencher: divan::Bencher) {
    let positions = sample_positions(24);
    let mut t = Territory::new(geo(), 4);
    let mut i = 0usize;
    bencher.bench_local(|| {
        i = (i + 1) % positions.len();
        std::hint::black_box(Eval::evaluate(&Weights::defaults(), &mut t, &positions[i], 0));
    });
}

#[divan::bench]
fn voronoi_scalar(bencher: divan::Bencher) {
    let positions = sample_positions(24);
    let mut t = Territory::new(geo(), 4);
    let mut i = 0usize;
    bencher.bench_local(|| {
        i = (i + 1) % positions.len();
        t.voronoi_scalar(&positions[i]);
        std::hint::black_box((t.area(0), t.nearest_food(0)));
    });
}

#[divan::bench]
fn voronoi_bits(bencher: divan::Bencher) {
    let positions = sample_positions(24);
    let mut t = Territory::new(geo(), 4);
    let mut i = 0usize;
    bencher.bench_local(|| {
        i = (i + 1) % positions.len();
        t.voronoi_bits(&positions[i]);
        std::hint::black_box((t.area(0), t.nearest_food(0)));
    });
}

#[divan::bench]
fn policy_decide(bencher: divan::Bencher) {
    let positions = sample_positions(24);
    let mut policy = Policy::create(geo(), 4);
    let mut i = 0usize;
    bencher.bench_local(|| {
        i = (i + 1) % positions.len();
        let p = &positions[i];
        let me = (0..p.num_snakes()).find(|&s| p.alive(s)).unwrap();
        std::hint::black_box(policy.decide(p, me));
    });
}

fn main() {
    divan::main();
}
