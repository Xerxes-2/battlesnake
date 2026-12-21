mod common;
use common::*;
use snake_engine::*;

#[test]
fn move_shifts_body_and_costs_one_health() {
    let mut b = board(&[(90, &[(5, 5), (5, 4), (5, 3)])], &[]);
    step(&mut b, &[Dir::Up]);
    assert_eq!(body(&b, 0), vec![(5, 6), (5, 5), (5, 4)]);
    assert_eq!(b.health(0), 89);
    assert_eq!(b.turn(), 1);
    assert_eq!(alive_len(&b), total_occ(&b));
}

#[test]
fn stacked_start_body_unstacks() {
    let mut b = board(&[(100, &[(1, 1), (1, 1), (1, 1)])], &[]);
    step(&mut b, &[Dir::Right]);
    assert_eq!(body(&b, 0), vec![(2, 1), (1, 1), (1, 1)]);
    assert!(b.alive(0));
}

#[test]
fn eating_restores_health_grows_by_duplicating_tail_removes_food() {
    let mut b = board(&[(10, &[(5, 5), (5, 4), (5, 3)])], &[(5, 6)]);
    step(&mut b, &[Dir::Up]);
    assert_eq!(b.health(0), 100);
    assert_eq!(body(&b, 0), vec![(5, 6), (5, 5), (5, 4), (5, 4)]);
    assert!(!b.is_food(c(5, 6)));
    assert_eq!(alive_len(&b), total_occ(&b));
}

#[test]
fn moving_off_the_board_eliminates() {
    let mut b = board(&[(100, &[(0, 5), (1, 5), (2, 5)])], &[]);
    step(&mut b, &[Dir::Left]);
    assert!(!b.alive(0));
    assert_eq!(total_occ(&b), 0);
}

#[test]
fn starvation_at_zero_health_unless_eating_on_that_turn() {
    let mut starve = board(&[(1, &[(5, 5), (5, 4), (5, 3)])], &[]);
    step(&mut starve, &[Dir::Up]);
    assert!(!starve.alive(0));
    let mut saved = board(&[(1, &[(5, 5), (5, 4), (5, 3)])], &[(5, 6)]);
    step(&mut saved, &[Dir::Up]);
    assert!(saved.alive(0));
}

#[test]
fn moving_into_own_neck_is_self_collision() {
    let mut b = board(&[(100, &[(5, 5), (5, 4), (5, 3)])], &[]);
    step(&mut b, &[Dir::Down]);
    assert!(!b.alive(0));
}

#[test]
fn chasing_own_tail_is_allowed() {
    let mut b = board(&[(100, &[(5, 5), (6, 5), (6, 4), (5, 4)])], &[]);
    step(&mut b, &[Dir::Down]);
    assert!(b.alive(0));
}

#[test]
fn tail_does_not_move_the_turn_after_eating() {
    let mut b = board(&[(100, &[(5, 5), (6, 5), (6, 4), (5, 4), (5, 4)])], &[]);
    step(&mut b, &[Dir::Down]);
    assert!(!b.alive(0));
}

#[test]
fn head_into_other_snake_body_is_elimination_for_the_mover_only() {
    let mut b = board(&[(100, &[(5, 5), (4, 5), (3, 5)]), (100, &[(7, 6), (6, 6), (5, 6), (4, 6)])], &[]);
    step(&mut b, &[Dir::Up, Dir::Right]);
    assert!(!b.alive(0));
    assert!(b.alive(1));
}

#[test]
fn following_another_snakes_tail_is_allowed() {
    let mut b = board(&[(100, &[(5, 5), (4, 5), (3, 5)]), (100, &[(6, 7), (6, 6), (5, 6)])], &[]);
    step(&mut b, &[Dir::Up, Dir::Up]);
    assert!(b.alive(0));
    assert!(b.alive(1));
}

#[test]
fn head_to_head_shorter_loses() {
    let mut b = board(&[(100, &[(4, 5), (3, 5), (2, 5)]), (100, &[(6, 5), (7, 5), (8, 5), (9, 5)])], &[]);
    step(&mut b, &[Dir::Right, Dir::Left]);
    assert!(!b.alive(0));
    assert!(b.alive(1));
    assert_eq!(alive_len(&b), total_occ(&b));
}

#[test]
fn head_to_head_equal_length_both_die() {
    let mut b = board(&[(100, &[(4, 5), (3, 5), (2, 5)]), (100, &[(6, 5), (7, 5), (8, 5)])], &[]);
    step(&mut b, &[Dir::Right, Dir::Left]);
    assert!(!b.alive(0));
    assert!(!b.alive(1));
}

#[test]
fn head_to_head_length_counts_food_eaten_this_turn() {
    let mut b = board(&[(100, &[(4, 5), (3, 5), (2, 5)]), (100, &[(6, 5), (7, 5), (8, 5)])], &[(5, 5)]);
    step(&mut b, &[Dir::Right, Dir::Left]);
    assert!(!b.alive(0));
    assert!(!b.alive(1));
}

#[test]
fn body_of_a_snake_eliminated_out_of_bounds_is_not_an_obstacle() {
    let mut b = board(&[(100, &[(1, 4), (2, 4), (3, 4)]), (100, &[(0, 6), (0, 5), (1, 5), (2, 5)])], &[]);
    step(&mut b, &[Dir::Up, Dir::Left]);
    assert!(!b.alive(1));
    assert!(b.alive(0));
}

#[test]
fn two_snakes_can_share_a_food() {
    let mut b = board(&[(50, &[(4, 5), (3, 5), (2, 5)]), (50, &[(6, 6), (7, 6), (8, 6)])], &[(5, 5)]);
    step(&mut b, &[Dir::Right, Dir::Left]);
    assert_eq!(b.health(0), 100);
    assert_eq!(b.health(1), 49);
}

#[test]
fn hazard_damage_applies_unless_standing_on_food() {
    let mut b = board(&[(100, &[(5, 5), (5, 4), (5, 3)])], &[]);
    b.set_hazard_damage(14);
    b.add_hazard(c(5, 6));
    step(&mut b, &[Dir::Up]);
    assert_eq!(b.health(0), 85);
}

#[test]
fn copy_is_independent() {
    let b = board(&[(100, &[(5, 5), (5, 4), (5, 3)])], &[(5, 6)]);
    let mut k = b.clone_board();
    step(&mut k, &[Dir::Up]);
    assert_eq!(b.length(0), 3);
    assert!(b.is_food(c(5, 6)));
    assert_eq!(k.length(0), 4);
}

#[test]
fn incremental_hash_matches_a_from_scratch_hash() {
    let g = geo();
    let mut rng = Rng::new(11);
    let mut steps = 0;
    for gg in 1..=400 {
        let mut b = Board::new(g.clone(), 4);
        for (x, y) in [(1, 1), (9, 9), (1, 9), (9, 1)] {
            let cell = g.cell(x, y);
            let body: Vec<i32> = if rng.next_usize(3) == 0 { vec![cell] } else { vec![cell, cell, cell] };
            b.add_snake(30 + rng.next_usize(70) as i32, &body);
        }
        if gg % 3 == 0 {
            b.set_hazard_damage(14);
            for _ in 0..20 {
                b.add_hazard(rng.next_usize(g.cells() as usize) as i32);
            }
        }
        for _ in 0..10 {
            b.set_food(rng.next_usize(g.cells() as usize) as i32, true);
        }
        assert_eq!(b.compute_hash(), b.hash());
        let mut moves = vec![Dir::Up; 4];
        while b.alive_count() >= 1 && b.turn() < 200 {
            for s in 0..4 {
                moves[s] = Dir::from_index(rng.next_usize(4));
                if rng.next_usize(10) > 0 {
                    for _ in 0..3 {
                        let nb = g.neighbor(b.head(s), moves[s]);
                        if nb < 0 || b.occupancy(nb) > 0 {
                            moves[s] = Dir::from_index(rng.next_usize(4));
                        }
                    }
                }
            }
            b.step(&moves);
            if rng.next_usize(100) < 30 {
                b.set_food(rng.next_usize(g.cells() as usize) as i32, true);
            }
            if rng.next_usize(100) < 5 {
                b.set_food(rng.next_usize(g.cells() as usize) as i32, false);
            }
            assert_eq!(b.compute_hash(), b.hash());
            assert_eq!(b.hash(), b.clone_board().hash());

            let mut occ_lo = 0u64;
            let mut occ_hi = 0u64;
            let mut food_lo = 0u64;
            let mut food_hi = 0u64;
            for cell in 0..g.cells() as i32 {
                let bit_lo = if cell < 64 { 1u64 << cell } else { 0 };
                let bit_hi = if (64..128).contains(&cell) { 1u64 << (cell - 64) } else { 0 };
                if b.occupancy(cell) > 0 {
                    occ_lo |= bit_lo;
                    occ_hi |= bit_hi;
                }
                if b.is_food(cell) {
                    food_lo |= bit_lo;
                    food_hi |= bit_hi;
                }
            }
            assert_eq!((b.occ_lo(), b.occ_hi()), (occ_lo, occ_hi));
            assert_eq!((b.food_lo(), b.food_hi()), (food_lo, food_hi));
            steps += 1;
        }
    }
    assert!(steps > 10_000);
}
