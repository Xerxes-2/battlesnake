mod common;
use common::*;
use snake_engine::*;

/// Mid-game positions from semi-random play (avoids instant suicide so bodies get long and twisted).
fn positions(seed: i32, count: usize) -> Vec<Board> {
    let g = geo();
    let mut rng = Rng::new(seed);
    let mut res = Vec::new();
    while res.len() < count {
        let mut b = Board::new(g.clone(), 4);
        for (x, y) in [(1, 1), (9, 9), (1, 9), (9, 1)] {
            let cell = g.cell(x, y);
            b.add_snake(100, &[cell, cell, cell]);
        }
        b.set_food(g.cell(5, 5), true);
        let mut moves = vec![Dir::Up; 4];
        while b.alive_count() >= 2 && b.turn() < 80 && res.len() < count {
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
            if rng.next_usize(100) < 25 {
                b.set_food(rng.next_usize(g.cells()) as i32, true);
            }
            if b.turn() % 15 == 0 && b.alive(0) && b.alive_count() >= 2 {
                res.push(b.clone_board());
            }
        }
    }
    res
}

fn fixed_depth(ordering: bool, depth: usize, b: &Board) -> SearchInfo {
    let cfg = SearchConfig {
        ordering,
        timeout_guard: 0.0,
        exact_depth_only: true,
        ..SearchConfig::make(Weights::standard())
    };
    let mut s = Searcher::new(geo(), 4, cfg);
    s.search(b, 0, Limits::depth(depth))
}

#[test]
fn move_ordering_does_not_change_the_fixed_depth_result() {
    for b in positions(3, 40) {
        for depth in [1, 2, 3, 4] {
            let plain = fixed_depth(false, depth, &b);
            let ordered = fixed_depth(true, depth, &b);
            assert_eq!(plain.depth, ordered.depth);
            assert_eq!(plain.score, ordered.score);
        }
    }
}

#[test]
fn move_ordering_cuts_the_tree() {
    let ps = positions(4, 30);
    let total = |o: bool| -> i64 { ps.iter().map(|b| fixed_depth(o, 5, b).nodes).sum() };
    let plain = total(false);
    let ordered = total(true);
    assert!(ordered < plain, "ordered {ordered} vs plain {plain}");
}

#[test]
fn reusing_a_persistent_table_keeps_the_result_at_least_as_deep() {
    for b in positions(5, 15) {
        let mut s = Searcher::new(geo(), 4, SearchConfig::make(Weights::standard()));
        let first = s.search(&b, 0, Limits::depth(5));
        let second = s.search(&b, 0, Limits::depth(5));
        assert_eq!(first.depth, second.depth);
        assert_eq!(first.score, second.score);
        assert!(second.nodes * 2 <= first.nodes + 50, "second {} vs first {}", second.nodes, first.nodes);
    }
}

#[test]
fn parallel_searcher_stops_on_time_and_plays_legal_moves() {
    let g = geo();
    let mut ps = ParallelSearcher::new(g.clone(), 4, SearchConfig::make(Weights::standard()), 4);
    for b in positions(21, 20) {
        let t0 = Time::now();
        let r = ps.search(&b, 0, Limits::for_ms(30.0), 3);
        assert!(Time::since(t0) < 80.0, "took {} ms", Time::since(t0));
        assert!(g.neighbor(b.head(0), r.move_dir) >= 0);
    }

    let mut b = Board::new(g.clone(), 4);
    b.add_snake(100, &[g.cell(0, 0), g.cell(1, 0), g.cell(2, 0)]);
    b.add_snake(100, &[g.cell(9, 9), g.cell(9, 8), g.cell(9, 7)]);
    let t0 = Time::now();
    let r = ps.search(&b, 0, Limits::for_ms(2000.0), 3);
    assert_eq!(r.move_dir, Dir::Up);
    assert!(Time::since(t0) < 500.0, "forced move took {} ms", Time::since(t0));
}

#[test]
fn the_timeout_guard_keeps_the_head_from_pointing_at_a_wall() {
    let g = geo();
    let mut b = Board::new(g.clone(), 2);
    b.add_snake(5, &[g.cell(1, 9), g.cell(0, 9), g.cell(0, 8)]);
    b.set_food(g.cell(1, 10), true);
    b.add_snake(100, &[g.cell(9, 1), g.cell(9, 0), g.cell(10, 0)]);

    let search = |guard: f64| -> Dir {
        let cfg = SearchConfig { timeout_guard: guard, ..SearchConfig::make(Weights::duel()) };
        let mut s = Searcher::new(g.clone(), 2, cfg);
        s.search(&b, 0, Limits::depth(1)).move_dir
    };
    assert_eq!(search(0.0), Dir::Up);
    assert_ne!(search(1e5), Dir::Up);
}
