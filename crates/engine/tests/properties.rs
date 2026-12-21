use std::sync::{Arc, LazyLock};

use proptest::prelude::*;
use snake_engine::*;

fn geo() -> Arc<Geometry> {
    static G: LazyLock<Arc<Geometry>> = LazyLock::new(|| Arc::new(Geometry::new(11, 11)));
    G.clone()
}

fn arb_board() -> impl Strategy<Value = Board> {
    (
        proptest::collection::vec((1i32..=100, proptest::collection::vec(0i32..121, 1..=8usize)), 1..=4usize),
        proptest::collection::vec(0i32..121, 0..10usize),
        0i32..=20,
        proptest::collection::vec(0i32..121, 0..=5usize),
    )
        .prop_filter_map("distinct body cells", |(snakes, food, hazard_damage, hazards)| {
            let mut seen = [false; 121];
            for (_, body) in &snakes {
                for &c in body {
                    if seen[c as usize] {
                        return None;
                    }
                    seen[c as usize] = true;
                }
            }
            let g = geo();
            let mut b = Board::new(g, snakes.len());
            for (hp, body) in snakes {
                b.add_snake(hp, &body);
            }
            for f in food {
                b.set_food(f, true);
            }
            b.set_hazard_damage(hazard_damage);
            for h in hazards {
                b.add_hazard(h);
            }
            Some(b)
        })
}

fn check_board(b: &Board) {
    assert_eq!(b.hash(), b.compute_hash());
    assert_eq!(b.hash(), b.clone_board().hash());

    let cells = b.geometry().cells() as i32;
    let (mut occ_lo, mut occ_hi, mut food_lo, mut food_hi) = (0u64, 0u64, 0u64, 0u64);
    let mut occ_sum = 0i32;
    for c in 0..cells {
        let lo = if c < 64 { 1u64 << c } else { 0 };
        let hi = if (64..128).contains(&c) { 1u64 << (c - 64) } else { 0 };
        if b.occupancy(c) > 0 {
            occ_lo |= lo;
            occ_hi |= hi;
        }
        if b.is_food(c) {
            food_lo |= lo;
            food_hi |= hi;
        }
        occ_sum += b.occupancy(c);
    }
    let alive_len: i32 = (0..b.num_snakes()).filter(|&s| b.alive(s)).map(|s| b.length(s) as i32).sum();
    assert_eq!((b.occ_lo(), b.occ_hi()), (occ_lo, occ_hi));
    assert_eq!((b.food_lo(), b.food_hi()), (food_lo, food_hi));
    assert_eq!(occ_sum, alive_len);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn incremental_state_stays_consistent(
        mut board in arb_board(),
        moves_seq in proptest::collection::vec(proptest::collection::vec(0u8..4, 1..=4usize), 0..30usize),
        food_events in proptest::collection::vec((0i32..121, any::<bool>()), 0..15usize),
    ) {
        check_board(&board);
        let max_snakes = board.max_snakes();
        let mut moves = vec![Dir::Up; max_snakes];
        for (turn, mv) in moves_seq.iter().enumerate() {
            for (s, d) in mv.iter().enumerate().take(max_snakes) {
                moves[s] = Dir::from_index(*d as usize);
            }
            if let Some((f, v)) = food_events.get(turn) {
                board.set_food(*f, *v);
            }
            board.step(&moves);
            check_board(&board);
        }
    }

    #[test]
    fn bitboard_voronoi_matches_scalar(board in arb_board()) {
        let max_snakes = board.max_snakes();
        let mut scalar = Territory::new(geo(), max_snakes);
        scalar.voronoi_scalar(&board);
        let expected: Vec<(i32, i32)> =
            (0..board.num_snakes()).map(|s| (scalar.area(s), scalar.nearest_food(s))).collect();

        let mut bits = Territory::new(geo(), max_snakes);
        bits.voronoi_bits(&board);
        let got: Vec<(i32, i32)> =
            (0..board.num_snakes()).map(|s| (bits.area(s), bits.nearest_food(s))).collect();
        prop_assert_eq!(expected, got);
    }
}
