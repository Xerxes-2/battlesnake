#![allow(dead_code)]

use std::sync::{Arc, LazyLock};

use snake_engine::*;

pub fn geo() -> Arc<Geometry> {
    static G: LazyLock<Arc<Geometry>> = LazyLock::new(|| Arc::new(Geometry::new(11, 11)));
    G.clone()
}

pub fn c(x: i32, y: i32) -> i32 {
    y * 11 + x
}

/// Snakes are given as (health, [head; ...; tail]) in xy coordinates.
pub fn board(snakes: &[(i32, &[(i32, i32)])], food: &[(i32, i32)]) -> Board {
    let g = geo();
    let mut b = Board::new(g, 4);
    for (hp, body) in snakes {
        let cells: Vec<i32> = body.iter().map(|&(x, y)| c(x, y)).collect();
        b.add_snake(*hp, &cells);
    }
    for &(x, y) in food {
        b.set_food(c(x, y), true);
    }
    b
}

pub fn body(b: &Board, s: usize) -> Vec<(i32, i32)> {
    let g = b.geometry();
    (0..b.length(s))
        .map(|k| {
            let cell = b.body(s, k);
            (g.x(cell), g.y(cell))
        })
        .collect()
}

pub fn step(b: &mut Board, moves: &[Dir]) {
    b.step(moves);
}

pub fn total_occ(b: &Board) -> i32 {
    let g = b.geometry();
    (0..g.cells() as i32).map(|i| b.occupancy(i)).sum()
}

pub fn alive_len(b: &Board) -> i32 {
    (0..b.num_snakes()).filter(|&s| b.alive(s)).map(|s| b.length(s) as i32).sum()
}

#[allow(unused_imports)]
pub use snake_engine::DotNetRandom as Rng;
