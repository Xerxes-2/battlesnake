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

/// .NET Random(int seed) compatible generator, so the ported tests sample the same positions.
pub struct Rng {
    seed_array: [i32; 56],
    inext: i32,
    inextp: i32,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        let seed = seed as i32;
        const MBIG: i32 = i32::MAX;
        let mut seed_array = [0i32; 56];
        let subtraction = if seed == i32::MIN { i32::MAX } else { seed.abs() };
        let mut mj = 161803398 - subtraction;
        seed_array[55] = mj;
        let mut mk = 1i32;
        for i in 1..55usize {
            let ii = (21 * i) % 55;
            seed_array[ii] = mk;
            mk = mj - mk;
            if mk < 0 {
                mk += MBIG;
            }
            mj = seed_array[ii];
        }
        for _ in 1..5 {
            for i in 1..56usize {
                seed_array[i] -= seed_array[1 + (i + 30) % 55];
                if seed_array[i] < 0 {
                    seed_array[i] += MBIG;
                }
            }
        }
        Rng { seed_array, inext: 0, inextp: 21 }
    }

    pub fn next(&mut self) -> u64 {
        self.internal_sample() as u64
    }

    fn internal_sample(&mut self) -> i32 {
        const MBIG: i32 = i32::MAX;
        self.inext += 1;
        if self.inext >= 56 {
            self.inext = 1;
        }
        self.inextp += 1;
        if self.inextp >= 56 {
            self.inextp = 1;
        }
        let mut ret = self.seed_array[self.inext as usize] - self.seed_array[self.inextp as usize];
        if ret == MBIG {
            ret -= 1;
        }
        if ret < 0 {
            ret += MBIG;
        }
        self.seed_array[self.inext as usize] = ret;
        ret
    }

    pub fn next_usize(&mut self, n: usize) -> usize {
        let n = n as i32;
        let mut result = (self.sample() * n as f64) as usize;
        if result >= n as usize {
            result = n as usize - 1;
        }
        result
    }

    fn sample(&mut self) -> f64 {
        self.internal_sample() as f64 * (1.0 / i32::MAX as f64)
    }

    pub fn next_f64(&mut self) -> f64 {
        self.sample()
    }
}
