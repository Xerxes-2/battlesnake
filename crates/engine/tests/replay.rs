mod common;
use common::geo;
use serde_json::Value;
use snake_engine::*;
use std::path::PathBuf;

/// Loads a position saved from the engine API (fixtures/*.json); "me" goes to index 0.
fn load(name: &str) -> (std::sync::Arc<Geometry>, Board) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/Engine.Tests/fixtures").join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let r: Value = serde_json::from_str(&text).unwrap();
    let g = geo();
    let mut b = Board::new(g.clone(), 4);
    let cell = |v: &Value| -> i32 { g.cell(v[0].as_i64().unwrap() as i32, v[1].as_i64().unwrap() as i32) };
    let mut snakes: Vec<(bool, i32, Vec<i32>)> = r["snakes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["me"].as_bool().unwrap(),
                s["hp"].as_i64().unwrap() as i32,
                s["body"].as_array().unwrap().iter().map(cell).collect(),
            )
        })
        .collect();
    snakes.sort_by_key(|(me, _, _)| !*me);
    for (_, hp, body) in snakes {
        b.add_snake(hp, &body);
    }
    for f in r["food"].as_array().unwrap() {
        b.set_food(cell(f), true);
    }
    for h in r["hazards"].as_array().unwrap() {
        b.add_hazard(cell(h));
    }
    b.set_turn(r["turn"].as_i64().unwrap() as i32);
    (g, b)
}

/// Ladder game 60b3aa33 (lost at turn 501): from here 0.6.0 claimed a forced win in 19 plies and stopped
/// deepening, because the opponent, far from our head, was played by the one-step Default policy and
/// walked into a dead end. A proven score must only come from positions where every opponent was searched.
#[test]
fn no_fake_proven_win_when_the_duel_opponent_is_far_away() {
    let (g, b) = load("duel-fake-win-t479.json");
    let mut s = Searcher::new(g, 4, SearchConfig::make(Weights::duel()));
    let r = s.search(&b, 0, Limits::nodes(2_000_000));
    assert!(r.score < 500_000.0, "claimed a proven win: score {} at depth {}", r.score, r.depth);
}

/// Ladder game 7a8e3ab9 (died turn 88): the paranoid search saw only losses, the relaxed re-search kept just the
/// "nearest" opponent and moved right into (9,5), where a longer opponent also moved too.
#[test]
fn relaxed_search_with_relax_near_keeps_every_opponent_two_steps_away_adversarial() {
    let (g, b) = load("std-relaxed-tie-t87.json");
    let cfg = SearchConfig { relax_near: true, ..SearchConfig::make(Weights::standard()) };
    let mut s = Searcher::new(g, 4, cfg);
    let r = s.search(&b, 0, Limits::nodes(400_000));
    assert_ne!(r.move_dir, Dir::Right);
}

/// Ladder games e82c20e4 (turn 17) and baffa219 (turn 33), 0.7.8.
#[test]
fn the_timeout_guard_does_not_trade_a_later_loss_for_a_head_on() {
    for (name, head_on) in [("std-guard-headon-t17.json", Dir::Left), ("std-guard-headon-t33.json", Dir::Right)] {
        let (g, b) = load(name);
        let cfg = SearchConfig::make(Weights::standard());
        let search = |c: SearchConfig| -> Dir {
            let mut s = Searcher::new(g.clone(), 4, c);
            s.search(&b, 0, Limits::nodes(400_000)).move_dir
        };
        assert_ne!(search(cfg), head_on, "{name}");
        assert_eq!(search(SearchConfig { guard_proven: true, ..cfg }), head_on, "{name}");
    }
}

/// Ladder game 681b749b (turn 113), 0.7.8.
#[test]
fn the_timeout_guard_does_not_postpone_a_proven_win() {
    let (g, b) = load("duel-guard-stall-t113.json");
    let cfg = SearchConfig::make(Weights::duel());
    let search = |c: SearchConfig| -> Dir {
        let mut ps = ParallelSearcher::new(g.clone(), 4, c, 4);
        ps.search(&b, 0, Limits::for_ms(50.0), 3).move_dir
    };
    assert_eq!(search(cfg), Dir::Left);
    assert_eq!(search(SearchConfig { guard_proven: true, ..cfg }), Dir::Up);
}

/// Ladder game ebd19d06 (turn 312, lost at 528): Lazy SMP claimed a win in 2 plies at depth 4 and stopped deepening.
#[test]
fn a_win_proven_below_a_default_move_is_not_a_proof() {
    for _ in 0..4 {
        let mut ps = ParallelSearcher::new(
            std::sync::Arc::new(Geometry::new(11, 11)),
            4,
            SearchConfig::make(Weights::standard_prev()),
            4,
        );
        for t in 309..=312 {
            let (_, b) = load(&format!("std-fake-win-t{t}.json"));
            let r = ps.search(&b, 0, Limits::for_ms(100.0), 3);
            assert!(r.score < 500_000.0, "turn {t}: claimed a proven win, score {} at depth {}", r.score, r.depth);
        }
    }
}
