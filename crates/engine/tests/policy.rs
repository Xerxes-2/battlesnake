mod common;
use common::*;
use snake_engine::*;

fn decide(b: &Board) -> Dir {
    let mut p = Policy::create(geo(), 4);
    p.decide(b, 0)
}

fn search(b: &Board) -> SearchInfo {
    let mut s = Searcher::new(geo(), 4, SearchConfig::make(Weights::defaults()));
    s.search(b, 0, Limits::for_ms(50.0))
}

#[test]
fn voronoi_splits_an_empty_board_symmetrically() {
    let b = board(&[(100, &[(1, 5), (0, 5), (0, 5)]), (100, &[(9, 5), (10, 5), (10, 5)])], &[]);
    let mut a = Territory::new(geo(), 4);
    a.voronoi(&b);
    assert_eq!(a.area(0), a.area(1));
    assert!(a.area(0) > 40);
}

#[test]
fn bitboard_voronoi_matches_the_scalar_one() {
    let g = geo();
    let mut rng = Rng::new(5);
    let mut a = Territory::new(g.clone(), 4);
    let mut checked = 0;
    for _ in 0..300 {
        let mut b = Board::new(g.clone(), 4);
        for (x, y) in [(1, 1), (9, 9), (1, 9), (9, 1)] {
            let cell = g.cell(x, y);
            b.add_snake(100, &[cell, cell, cell]);
        }
        b.set_food(g.cell(5, 5), true);
        let mut moves = vec![Dir::Up; 4];
        while b.alive_count() >= 2 && b.turn() < 150 {
            for (s, mv) in moves.iter_mut().enumerate().take(4) {
                *mv = Dir::from_index(rng.next_usize(4));
                for _ in 0..3 {
                    let nb = g.neighbor(b.head(s), *mv);
                    if nb < 0 || (b.occupancy(nb) > 0 && b.alive(s)) {
                        *mv = Dir::from_index(rng.next_usize(4));
                    }
                }
            }
            b.step(&moves);
            if rng.next_usize(100) < 20 {
                b.set_food(rng.next_usize(g.cells()) as i32, true);
            }
            a.voronoi_scalar(&b);
            let reference: Vec<(i32, i32)> = (0..4).map(|s| (a.area(s), a.nearest_food(s))).collect();
            a.voronoi_bits(&b);
            let got: Vec<(i32, i32)> = (0..4).map(|s| (a.area(s), a.nearest_food(s))).collect();
            assert_eq!(reference, got);
            checked += 1;
        }
    }
    assert!(checked > 3000);
}

#[test]
fn does_not_walk_into_a_wall() {
    let b = board(&[(100, &[(0, 10), (1, 10), (2, 10)])], &[]);
    assert_eq!(decide(&b), Dir::Down);
}

#[test]
fn avoids_head_to_head_with_a_longer_snake() {
    let b = board(&[(100, &[(4, 5), (3, 5), (2, 5)]), (100, &[(6, 5), (7, 5), (8, 5), (9, 5)])], &[]);
    assert_ne!(decide(&b), Dir::Right);
}

#[test]
fn avoids_a_dead_end_pocket() {
    let b = board(
        &[(
            100,
            &[(5, 5), (5, 4), (4, 4), (3, 4), (2, 4), (2, 5), (2, 6), (3, 6), (4, 6), (4, 7), (4, 8), (4, 9), (4, 10)],
        )],
        &[],
    );
    assert_ne!(decide(&b), Dir::Left);
}

#[test]
fn goes_for_adjacent_food_when_starving() {
    let b = board(&[(2, &[(5, 5), (5, 4), (5, 3)])], &[(4, 5)]);
    assert_eq!(decide(&b), Dir::Left);
}

#[test]
fn search_does_not_walk_into_a_wall() {
    let b = board(&[(100, &[(0, 10), (1, 10), (2, 10)])], &[]);
    assert_eq!(search(&b).move_dir, Dir::Down);
}

#[test]
fn search_avoids_head_to_head_with_a_longer_snake() {
    let b = board(&[(100, &[(4, 5), (3, 5), (2, 5)]), (100, &[(6, 5), (7, 5), (8, 5), (9, 5)])], &[]);
    assert_ne!(search(&b).move_dir, Dir::Right);
}

#[test]
fn search_avoids_a_dead_end_pocket() {
    let b = board(
        &[(
            100,
            &[(5, 5), (5, 4), (4, 4), (3, 4), (2, 4), (2, 5), (2, 6), (3, 6), (4, 6), (4, 7), (4, 8), (4, 9), (4, 10)],
        )],
        &[],
    );
    assert_ne!(search(&b).move_dir, Dir::Left);
}

#[test]
fn search_takes_a_head_to_head_it_wins() {
    let b = board(&[(100, &[(2, 0), (3, 0), (4, 0), (5, 0)]), (100, &[(0, 0), (0, 1), (0, 2)])], &[]);
    let r = search(&b);
    assert_eq!(r.move_dir, Dir::Left);
    assert!(r.score > 1e5);
}

#[test]
fn search_completes_several_plies_in_a_duel() {
    let b = board(&[(100, &[(1, 1), (1, 1), (1, 1)]), (100, &[(9, 9), (9, 9), (9, 9)])], &[(5, 5)]);
    let r = search(&b);
    assert!(r.depth >= 3, "depth {}, nodes {}", r.depth, r.nodes);
}

#[test]
fn search_returns_a_move_with_no_time_left() {
    let b = board(&[(100, &[(5, 5), (5, 4), (5, 3)]), (100, &[(1, 1), (1, 2), (1, 3)])], &[]);
    let mut s = Searcher::new(geo(), 4, SearchConfig::make(Weights::defaults()));
    let r = s.search(&b, 0, Limits::until(0));
    assert!([Dir::Up, Dir::Left, Dir::Right].contains(&r.move_dir));
}
