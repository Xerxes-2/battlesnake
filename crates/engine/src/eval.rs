use std::sync::Arc;

use crate::board::{Board, Dir, Geometry};
use crate::weights::Weights;

/// The raw evaluation features of one snake. Kept separate from the weights so the Texel tuner can compute them once
/// and re-weigh them many times.
#[derive(Clone, Copy, Debug, Default)]
pub struct Features {
    pub my_area: i32,
    pub max_opp_area: i32,
    pub my_len: i32,
    pub max_opp_len: i32,
    /// Living opponents
    pub others: i32,
    pub hp: i32,
    /// Distance to the nearest food in my territory, i32::MAX when there is none
    pub nearest_food: i32,
}

/// Board analysis: Voronoi territory that accounts for when bodies vacate.
/// The body segment at index k (counting from the head) on a snake of length L leaves after L-k turns.
/// So a cell is only passable once the arrival distance d >= its vacate time.
/// All buffers are preallocated, so it does not allocate.
pub struct Territory {
    geo: Arc<Geometry>,
    dist: Vec<i32>,
    /// -1 unreached, -2 reached by several snakes at the same time (contested), otherwise the snake index
    owner: Vec<i32>,
    vacate: Vec<i32>,
    queue: Vec<i32>,
    area: Vec<i32>,
    nearest_food: Vec<i32>,
    owned_lo: Vec<u64>,
    owned_hi: Vec<u64>,
    bits_ok: bool,
    fr_lo: Vec<u64>,
    fr_hi: Vec<u64>,
    rel_lo: Vec<u64>,
    rel_hi: Vec<u64>,
    full_lo: u64,
    full_hi: u64,
    nc0_lo: u64,
    nc0_hi: u64,
    ncl_lo: u64,
    ncl_hi: u64,
    w1: i32,
}

impl Territory {
    pub fn new(geo: Arc<Geometry>, max_snakes: usize) -> Self {
        let cells = geo.cells();
        let bits_ok = cells <= 128 && geo.width() < 64;
        let mask_of = |geo: &Geometry, f: fn(&Geometry, i32) -> bool, half: usize| -> u64 {
            let mut m = 0u64;
            if bits_ok {
                let lo = half * 64;
                let hi = ((half * 64 + 64) as i32).min(cells as i32);
                for c in lo as i32..hi {
                    if f(geo, c) {
                        m |= 1u64 << (c - lo as i32);
                    }
                }
            }
            m
        };
        let full_lo = mask_of(&geo, |_, _| true, 0);
        let full_hi = mask_of(&geo, |_, _| true, 1);
        let nc0_lo = mask_of(&geo, |g, c| g.x(c) != 0, 0);
        let nc0_hi = mask_of(&geo, |g, c| g.x(c) != 0, 1);
        let ncl_lo = mask_of(&geo, |g, c| g.x(c) != g.width() - 1, 0);
        let ncl_hi = mask_of(&geo, |g, c| g.x(c) != g.width() - 1, 1);
        let w1 = geo.width();

        Territory {
            geo,
            dist: vec![0; cells],
            owner: vec![0; cells],
            vacate: vec![0; cells],
            queue: vec![0; cells],
            area: vec![0; max_snakes],
            nearest_food: vec![i32::MAX; max_snakes],
            owned_lo: vec![0; max_snakes],
            owned_hi: vec![0; max_snakes],
            bits_ok,
            fr_lo: vec![0; max_snakes + 1],
            fr_hi: vec![0; max_snakes + 1],
            rel_lo: vec![0; cells + 2],
            rel_hi: vec![0; cells + 2],
            full_lo,
            full_hi,
            nc0_lo,
            nc0_hi,
            ncl_lo,
            ncl_hi,
            w1,
        }
    }

    pub fn area(&self, s: usize) -> i32 {
        self.area[s]
    }

    /// Distance to the nearest food inside the snake's own territory; i32::MAX when there is none.
    pub fn nearest_food(&self, s: usize) -> i32 {
        self.nearest_food[s]
    }

    /// Only filled by `voronoi_scalar` (the bitboard version computes areas and food distances only).
    pub fn owner(&self, c: i32) -> i32 {
        self.owner[c as usize]
    }

    pub fn dist(&self, c: i32) -> i32 {
        self.dist[c as usize]
    }

    /// Fills Area and NearestFood. Uses the bitboard version when the board fits in 128 cells.
    pub fn voronoi(&mut self, b: &Board) {
        if self.bits_ok {
            self.voronoi_bits(b);
        } else {
            self.voronoi_scalar(b);
        }
    }

    /// Same result as `voronoi_scalar` for Area/NearestFood, one BFS level per iteration over whole bitboards.
    pub fn voronoi_bits(&mut self, b: &Board) {
        let w = self.w1;
        if w == 11 {
            self.voronoi_bits_w::<11>(b, w);
        } else {
            self.voronoi_bits_w::<0>(b, w);
        }
    }

    #[inline]
    fn voronoi_bits_w<const W: i32>(&mut self, b: &Board, runtime_w: i32) {
        let n = b.num_snakes();
        let mut on_lo = 0u64;
        let mut on_hi = 0u64;
        let mut tw_lo = 0u64;
        let mut tw_hi = 0u64;
        let mut max_len = 0usize;

        let mut bl_lo = b.occ_lo();
        let mut bl_hi = b.occ_hi();

        for s in 0..n {
            self.area[s] = 0;
            self.nearest_food[s] = i32::MAX;
            self.owned_lo[s] = 0;
            self.owned_hi[s] = 0;
            self.fr_lo[s] = 0;
            self.fr_hi[s] = 0;
            if b.alive(s) {
                let len = b.length(s);
                if len > max_len {
                    max_len = len;
                }
                let h = b.head(s);
                let hl = if h < 64 { 1u64 << h } else { 0 };
                let hh = if h < 64 { 0 } else { 1u64 << (h - 64) };
                tw_lo |= on_lo & hl;
                tw_hi |= on_hi & hh;
                on_lo |= hl;
                on_hi |= hh;
                self.fr_lo[s] = hl;
                self.fr_hi[s] = hh;
            }
        }

        // Two heads on one cell: contested from the start
        for s in 0..n {
            self.fr_lo[s] &= !tw_lo;
            self.fr_hi[s] &= !tw_hi;
        }
        self.fr_lo[n] = tw_lo;
        self.fr_hi[n] = tw_hi;

        if max_len > self.rel_lo.len() {
            self.rel_lo = vec![0; max_len];
            self.rel_hi = vec![0; max_len];
        }
        self.rel_lo[..max_len].fill(0);
        self.rel_hi[..max_len].fill(0);

        {
            let rl = &mut self.rel_lo[..max_len];
            let rh = &mut self.rel_hi[..max_len];
            let ring = b.ring_arr();
            let rs = b.ring_size();

            for s in 0..n {
                if b.alive(s) {
                    let len = b.length(s);
                    let bs = s * rs;
                    let hp = b.head_pos_arr()[s];
                    let mut prev = ring[bs + hp];
                    let mut k = 1usize;
                    let start = hp + 1;
                    let count = len - 1;
                    let first = count.min(rs - start);
                    for &c in &ring[bs + start..bs + start + first] {
                        if c != prev {
                            let d = len - k;
                            if c < 64 {
                                rl[d] |= 1u64 << c;
                            } else {
                                rh[d] |= 1u64 << (c - 64);
                            }
                        }
                        prev = c;
                        k += 1;
                    }
                    for &c in &ring[bs..bs + count - first] {
                        if c != prev {
                            let d = len - k;
                            if c < 64 {
                                rl[d] |= 1u64 << c;
                            } else {
                                rh[d] |= 1u64 << (c - 64);
                            }
                        }
                        prev = c;
                        k += 1;
                    }
                }
            }
        }

        let mut r_lo = on_lo;
        let mut r_hi = on_hi;
        let fd_lo = b.food_lo();
        let fd_hi = b.food_hi();
        let w = if W == 0 { runtime_w } else { W };
        let iw = 64 - w;
        let full_lo = self.full_lo;
        let full_hi = self.full_hi;
        let nc0_lo = self.nc0_lo;
        let nc0_hi = self.nc0_hi;
        let ncl_lo = self.ncl_lo;
        let ncl_hi = self.ncl_hi;
        let rel_lo = &self.rel_lo;
        let rel_hi = &self.rel_hi;
        let fr_lo = &mut self.fr_lo[..=n];
        let fr_hi = &mut self.fr_hi[..=n];
        let area = &mut self.area[..n];
        let nearest_food = &mut self.nearest_food[..n];
        let owned_lo = &mut self.owned_lo[..n];
        let owned_hi = &mut self.owned_hi[..n];
        let mut d = 0i32;
        let mut active = true;

        while active {
            d += 1;
            if (d as usize) < max_len {
                let dd = d as usize;
                bl_lo &= !rel_lo[dd];
                bl_hi &= !rel_hi[dd];
            }

            let free_lo = full_lo & !(r_lo | bl_lo);
            let free_hi = full_hi & !(r_hi | bl_hi);
            on_lo = 0;
            on_hi = 0;
            tw_lo = 0;
            tw_hi = 0;

            for (lo_slot, hi_slot) in fr_lo.iter_mut().zip(fr_hi.iter_mut()) {
                let lo = *lo_slot;
                let hi = *hi_slot;
                if (lo | hi) != 0 {
                    let e_lo = (((lo << 1) & nc0_lo)
                        | (((lo >> 1) | (hi << 63)) & ncl_lo)
                        | (lo << w)
                        | ((lo >> w) | (hi << iw)))
                        & free_lo;
                    let e_hi = ((((hi << 1) | (lo >> 63)) & nc0_hi)
                        | ((hi >> 1) & ncl_hi)
                        | ((hi << w) | (lo >> iw))
                        | (hi >> w))
                        & free_hi;
                    tw_lo |= on_lo & e_lo;
                    tw_hi |= on_hi & e_hi;
                    on_lo |= e_lo;
                    on_hi |= e_hi;
                    *lo_slot = e_lo;
                    *hi_slot = e_hi;
                }
            }

            for s in 0..n {
                let o_lo = fr_lo[s] & !tw_lo;
                let o_hi = fr_hi[s] & !tw_hi;
                if (o_lo | o_hi) != 0 {
                    owned_lo[s] |= o_lo;
                    owned_hi[s] |= o_hi;
                    if nearest_food[s] == i32::MAX && ((o_lo & fd_lo) | (o_hi & fd_hi)) != 0 {
                        nearest_food[s] = d;
                    }
                }
                fr_lo[s] = o_lo;
                fr_hi[s] = o_hi;
            }
            fr_lo[n] |= tw_lo;
            fr_hi[n] |= tw_hi;
            r_lo |= on_lo;
            r_hi |= on_hi;
            active = (on_lo | on_hi) != 0;
        }
        for s in 0..n {
            area[s] = owned_lo[s].count_ones() as i32 + owned_hi[s].count_ones() as i32;
        }
    }

    /// Reference BFS (any board size); also fills Owner and Dist.
    pub fn voronoi_scalar(&mut self, b: &Board) {
        let n = b.num_snakes();
        self.owner.fill(-1);
        self.vacate.fill(0);

        for s in 0..n {
            self.area[s] = 0;
            self.nearest_food[s] = i32::MAX;
            if b.alive(s) {
                let len = b.length(s);
                for k in 0..len {
                    let c = b.body(s, k);
                    let v = (len - k) as i32;
                    if v > self.vacate[c as usize] {
                        self.vacate[c as usize] = v;
                    }
                }
            }
        }

        let mut qt = 0usize;
        for s in 0..n {
            if b.alive(s) {
                let h = b.head(s);
                if self.owner[h as usize] == -1 {
                    self.owner[h as usize] = s as i32;
                    self.dist[h as usize] = 0;
                    self.queue[qt] = h;
                    qt += 1;
                } else {
                    self.owner[h as usize] = -2;
                }
            }
        }

        let mut qh = 0usize;
        while qh < qt {
            let c = self.queue[qh];
            qh += 1;
            let o = self.owner[c as usize];
            let d = self.dist[c as usize] + 1;
            for i in 0..4 {
                let nb = self.geo.neighbor(c, Dir::from_index(i));
                if nb >= 0 {
                    if self.owner[nb as usize] == -1 {
                        if d >= self.vacate[nb as usize] {
                            self.owner[nb as usize] = o;
                            self.dist[nb as usize] = d;
                            self.queue[qt] = nb;
                            qt += 1;
                        }
                    } else if self.dist[nb as usize] == d && self.owner[nb as usize] != o {
                        self.owner[nb as usize] = -2;
                    }
                }
            }
        }

        for i in 0..qt {
            let c = self.queue[i];
            let o = self.owner[c as usize];
            if o >= 0 && self.dist[c as usize] > 0 {
                let o = o as usize;
                self.area[o] += 1;
                if b.is_food(c) && self.dist[c as usize] < self.nearest_food[o] {
                    self.nearest_food[o] = self.dist[c as usize];
                }
            }
        }
    }
}

pub struct Eval;

impl Eval {
    /// Score for a dead snake / the only survivor.
    pub const LOSS: f64 = -1e6;
    pub const WIN: f64 = 1e6;

    /// The evaluation formula.
    #[inline]
    pub fn combine(w: &Weights, f: &Features) -> f64 {
        let cap = w.len_cap as i32;
        let len_diff = if f.others == 0 { 0 } else { (f.my_len - f.max_opp_len).clamp(-cap, cap) };
        let mut score = w.area * f.my_area as f64 - w.opp_area * f.max_opp_area as f64 + w.len * len_diff as f64;

        // Not enough territory to hold our own body: we will most likely get trapped
        let need = w.trap_ratio * f.my_len as f64;
        if (f.my_area as f64) < need {
            score -= w.trapped * (need - f.my_area as f64);
        }

        let nf = f.nearest_food;
        let hp = f.hp;
        let fw = if (hp as f64) < w.hungry_hp {
            w.food_hungry
        } else if (len_diff as f64) < w.lead_len {
            w.food_behind
        } else {
            w.food_ahead
        };

        if nf == i32::MAX {
            if (hp as f64) < w.no_food_hp {
                score -= w.no_food * (w.no_food_hp - hp as f64);
            }
            score -= fw * w.no_food_dist;
        } else {
            if nf >= hp {
                score -= w.starve;
            }
            score -= fw * nf as f64;
        }
        score
    }

    /// Features of snake me from a filled Territory (`Territory::voronoi` already run).
    #[inline]
    pub fn features(t: &Territory, b: &Board, me: usize) -> Features {
        let mut others = 0;
        let mut max_opp_area = 0;
        let mut max_opp_len = 0;
        for s in 0..b.num_snakes() {
            if s != me && b.alive(s) {
                others += 1;
                max_opp_area = max_opp_area.max(t.area(s));
                max_opp_len = max_opp_len.max(b.length(s) as i32);
            }
        }
        Features {
            my_area: t.area(me),
            max_opp_area,
            my_len: b.length(me) as i32,
            max_opp_len,
            others,
            hp: b.health(me),
            nearest_food: t.nearest_food(me),
        }
    }

    /// Score from snake me's point of view: Loss if dead, Win if the only survivor, else the weighted features.
    #[inline]
    pub fn evaluate(w: &Weights, t: &mut Territory, b: &Board, me: usize) -> f64 {
        if !b.alive(me) {
            Self::LOSS
        } else {
            let mut others = 0;
            for s in 0..b.num_snakes() {
                if s != me && b.alive(s) {
                    others += 1;
                }
            }
            if b.num_snakes() > 1 && others == 0 {
                Self::WIN
            } else {
                t.voronoi(b);
                Self::combine(w, &Self::features(t, b, me))
            }
        }
    }
}

/// Baseline policy: one-ply paranoid search. For each of my moves, enumerate every combination of opponent replies
/// (excluding off-board moves and turning back onto the neck) and take the worst case; break ties on the average.
pub struct Policy {
    geo: Arc<Geometry>,
    weights: Weights,
    territory: Territory,
    scratch: Board,
    moves: Vec<Dir>,
    opp: Vec<usize>,
    opp_moves: Vec<Dir>,
    opp_count: Vec<usize>,
    odo: Vec<usize>,
}

impl Policy {
    pub fn create(geo: Arc<Geometry>, max_snakes: usize) -> Self {
        Policy {
            weights: Weights::defaults(),
            territory: Territory::new(geo.clone(), max_snakes),
            scratch: Board::new(geo.clone(), max_snakes),
            moves: vec![Dir::Up; max_snakes],
            opp: vec![0; max_snakes],
            opp_moves: vec![Dir::Up; max_snakes * 4],
            opp_count: vec![0; max_snakes],
            odo: vec![0; max_snakes],
            geo,
        }
    }

    pub fn decide(&mut self, b: &Board, me: usize) -> Dir {
        let n = b.num_snakes();
        let mut no = 0usize;
        for s in 0..n {
            if s != me && b.alive(s) {
                self.opp[no] = s;
                let h = b.head(s);
                let neck = if b.length(s) > 1 { b.body(s, 1) } else { -1 };
                let mut k = 0usize;
                for d in Dir::ALL {
                    let nb = self.geo.neighbor(h, d);
                    if nb >= 0 && nb != neck {
                        self.opp_moves[no * 4 + k] = d;
                        k += 1;
                    }
                }
                if k == 0 {
                    self.opp_moves[no * 4] = Dir::Up;
                    k = 1;
                }
                self.opp_count[no] = k;
                no += 1;
            }
        }

        let weights = self.weights;
        let my_head = b.head(me);
        let mut best = Dir::Up;
        let mut best_worst = f64::NEG_INFINITY;
        let mut best_avg = f64::NEG_INFINITY;

        for d in Dir::ALL {
            if self.geo.neighbor(my_head, d) >= 0 {
                self.moves[me] = d;
                self.odo[..no].fill(0);
                let mut worst = f64::INFINITY;
                let mut sum = 0.0;
                let mut cnt = 0usize;
                let mut fin = false;
                while !fin {
                    for i in 0..no {
                        self.moves[self.opp[i]] = self.opp_moves[i * 4 + self.odo[i]];
                    }
                    self.scratch.copy_from(b);
                    self.scratch.step(&self.moves);
                    let v = Eval::evaluate(&weights, &mut self.territory, &self.scratch, me);
                    if v < worst {
                        worst = v;
                    }
                    sum += v;
                    cnt += 1;
                    // Odometer: advance to the next combination of opponent moves
                    let mut i = 0usize;
                    let mut carry = true;
                    while carry && i < no {
                        self.odo[i] += 1;
                        if self.odo[i] == self.opp_count[i] {
                            self.odo[i] = 0;
                            i += 1;
                        } else {
                            carry = false;
                        }
                    }
                    if carry {
                        fin = true;
                    }
                }
                let avg = sum / cnt as f64;
                if worst > best_worst || (worst == best_worst && avg > best_avg) {
                    best = d;
                    best_worst = worst;
                    best_avg = avg;
                }
            }
        }
        best
    }
}
