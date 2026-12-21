use std::sync::Arc;

/// Directions use the official Battlesnake coordinates: y=0 is the bottom row, and Up means y+1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Dir {
    Up = 0,
    Down = 1,
    Left = 2,
    Right = 3,
}

impl Dir {
    pub const ALL: [Dir; 4] = [Dir::Up, Dir::Down, Dir::Left, Dir::Right];

    #[inline]
    pub fn from_index(i: usize) -> Dir {
        match i & 3 {
            0 => Dir::Up,
            1 => Dir::Down,
            2 => Dir::Left,
            _ => Dir::Right,
        }
    }

    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }

    #[inline]
    pub fn to_api(self) -> &'static str {
        match self {
            Dir::Up => "up",
            Dir::Down => "down",
            Dir::Left => "left",
            Dir::Right => "right",
        }
    }
}

/// Small deterministic PRNG for Zobrist keys (SplitMix64).
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
}

/// Board geometry. Cells are numbered cell = y * width + x. The neighbour table is precomputed and shared by every
/// Board.
pub struct Geometry {
    width: i32,
    height: i32,
    cells: usize,
    nbr: Vec<i32>,
    z_head: Vec<u64>,
    z_body: Vec<u64>,
    z_hp: Vec<u64>,
    z_len: Vec<u64>,
    z_food: Vec<u64>,
    z_haz: Vec<u64>,
}

const Z_SNAKES: usize = 16;

impl Geometry {
    pub fn new(width: i32, height: i32) -> Self {
        let cells = (width * height) as usize;
        let mut nbr = vec![-1i32; cells * 4];
        for c in 0..cells {
            let x = (c % width as usize) as i32;
            let y = (c / width as usize) as i32;
            for d in 0..4 {
                nbr[c * 4 + d] = match d {
                    0 => {
                        if y + 1 < height {
                            (c + width as usize) as i32
                        } else {
                            -1
                        }
                    }
                    1 => {
                        if y > 0 {
                            (c - width as usize) as i32
                        } else {
                            -1
                        }
                    }
                    2 => {
                        if x > 0 {
                            (c - 1) as i32
                        } else {
                            -1
                        }
                    }
                    _ => {
                        if x + 1 < width {
                            (c + 1) as i32
                        } else {
                            -1
                        }
                    }
                }
            }
        }

        let mut rng = SplitMix64(12345);
        let mut z = || rng.next();
        let mut z_head = vec![0u64; Z_SNAKES * cells];
        for v in &mut z_head {
            *v = z();
        }
        let mut z_body = vec![0u64; Z_SNAKES * cells];
        for v in &mut z_body {
            *v = z();
        }
        let mut z_hp = vec![0u64; Z_SNAKES * 101];
        for v in &mut z_hp {
            *v = z();
        }
        let mut z_len = vec![0u64; Z_SNAKES * 256];
        for v in &mut z_len {
            *v = z();
        }
        let mut z_food = vec![0u64; cells];
        for v in &mut z_food {
            *v = z();
        }
        let mut z_haz = vec![0u64; cells];
        for v in &mut z_haz {
            *v = z();
        }

        Geometry { width, height, cells, nbr, z_head, z_body, z_hp, z_len, z_food, z_haz }
    }

    #[inline]
    pub fn width(&self) -> i32 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> i32 {
        self.height
    }

    #[inline]
    pub fn cells(&self) -> usize {
        self.cells
    }

    #[inline]
    pub fn cell(&self, x: i32, y: i32) -> i32 {
        y * self.width + x
    }

    #[inline]
    pub fn x(&self, c: i32) -> i32 {
        c % self.width
    }

    #[inline]
    pub fn y(&self, c: i32) -> i32 {
        c / self.width
    }

    /// Returns -1 when the neighbour is off the board.
    #[inline]
    pub fn neighbor(&self, c: i32, d: Dir) -> i32 {
        if c < 0 {
            return -1;
        }
        self.nbr[c as usize * 4 + d as usize]
    }

    #[inline]
    fn z_head(&self, s: usize, c: i32) -> u64 {
        self.z_head[(s & (Z_SNAKES - 1)) * self.cells + c as usize]
    }

    #[inline]
    fn z_body(&self, s: usize, c: i32) -> u64 {
        self.z_body[(s & (Z_SNAKES - 1)) * self.cells + c as usize]
    }

    /// Health and length together (they always change together in Step).
    #[inline]
    fn z_stats(&self, s: usize, hp: i32, len: usize) -> u64 {
        let s = s & (Z_SNAKES - 1);
        let hp = hp.clamp(0, 100) as usize;
        let len = len.min(255);
        self.z_hp[s * 101 + hp] ^ self.z_len[s * 256 + len]
    }

    fn z_food(&self, c: i32) -> u64 {
        self.z_food[c as usize]
    }

    fn z_haz(&self, c: i32) -> u64 {
        self.z_haz[c as usize]
    }
}

/// Mutable game state used by search. Copy-make: search copies with copy_from and then calls step; there is no undo.
/// Each snake's body is stored in a ring buffer: segment k is at ring[s*ring_size + (head_pos+k) & mask].
pub struct Board {
    geo: Arc<Geometry>,
    max_snakes: usize,
    ring_size: usize,
    ring_mask: usize,
    health: Box<[i32]>,
    length: Box<[usize]>,
    head_pos: Box<[usize]>,
    alive: Box<[bool]>,
    ring: Box<[i32]>,
    food: Box<[bool]>,
    hazard: Box<[u8]>,
    occ: Box<[u8]>,
    new_head: Box<[i32]>,
    elim: Box<[bool]>,
    num_snakes: usize,
    turn: i32,
    hazard_damage: i32,
    has_hazard: bool,
    hash: u64,
    occ_lo: u64,
    occ_hi: u64,
    food_lo: u64,
    food_hi: u64,
}

impl std::fmt::Debug for Board {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let snakes: Vec<_> = (0..self.num_snakes)
            .map(|s| {
                let body: Vec<i32> = (0..self.length[s]).map(|k| self.body(s, k)).collect();
                (self.alive[s], self.health[s], body)
            })
            .collect();
        let food: Vec<i32> = (0..self.geo.cells() as i32).filter(|&c| self.is_food(c)).collect();
        f.debug_struct("Board")
            .field("turn", &self.turn)
            .field("snakes", &snakes)
            .field("food", &food)
            .field("hazard_damage", &self.hazard_damage)
            .finish()
    }
}

impl Board {
    pub fn new(geo: Arc<Geometry>, max_snakes: usize) -> Self {
        let cells = geo.cells();
        let mut ring_size = 1usize;
        while ring_size < cells + 4 {
            ring_size *= 2;
        }
        let ring_mask = ring_size - 1;
        Board {
            geo,
            max_snakes,
            ring_size,
            ring_mask,
            health: vec![0; max_snakes].into_boxed_slice(),
            length: vec![0; max_snakes].into_boxed_slice(),
            head_pos: vec![0; max_snakes].into_boxed_slice(),
            alive: vec![false; max_snakes].into_boxed_slice(),
            ring: vec![0; max_snakes * ring_size].into_boxed_slice(),
            food: vec![false; cells].into_boxed_slice(),
            hazard: vec![0; cells].into_boxed_slice(),
            occ: vec![0; cells].into_boxed_slice(),
            new_head: vec![0; max_snakes].into_boxed_slice(),
            elim: vec![false; max_snakes].into_boxed_slice(),
            num_snakes: 0,
            turn: 0,
            hazard_damage: 0,
            has_hazard: false,
            hash: 0,
            occ_lo: 0,
            occ_hi: 0,
            food_lo: 0,
            food_hi: 0,
        }
    }

    #[inline]
    pub(crate) fn head_pos_arr(&self) -> &[usize] {
        &self.head_pos
    }
    /// Resets the board to an empty state, keeping all allocated buffers for reuse.
    pub fn reset(&mut self) {
        self.num_snakes = 0;
        self.turn = 0;
        self.hazard_damage = 0;
        self.has_hazard = false;
        self.hash = 0;
        self.occ_lo = 0;
        self.occ_hi = 0;
        self.food_lo = 0;
        self.food_hi = 0;
        self.health.fill(0);
        self.length.fill(0);
        self.head_pos.fill(0);
        self.alive.fill(false);
        self.ring.fill(0);
        self.food.fill(false);
        self.hazard.fill(0);
        self.occ.fill(0);
        self.new_head.fill(0);
        self.elim.fill(false);
    }

    #[inline]
    pub(crate) fn ring_arr(&self) -> &[i32] {
        &self.ring
    }
    #[inline]
    pub(crate) fn ring_size(&self) -> usize {
        self.ring_size
    }

    #[inline]
    pub fn geometry(&self) -> &Arc<Geometry> {
        &self.geo
    }

    #[inline]
    pub fn max_snakes(&self) -> usize {
        self.max_snakes
    }

    #[inline]
    pub fn num_snakes(&self) -> usize {
        self.num_snakes
    }

    #[inline]
    pub fn turn(&self) -> i32 {
        self.turn
    }

    #[inline]
    pub fn set_turn(&mut self, v: i32) {
        self.turn = v;
    }

    #[inline]
    pub fn hazard_damage(&self) -> i32 {
        self.hazard_damage
    }

    #[inline]
    pub fn set_hazard_damage(&mut self, v: i32) {
        self.hazard_damage = v;
    }

    #[inline]
    pub fn hash(&self) -> u64 {
        self.hash
    }

    #[inline]
    pub fn occ_lo(&self) -> u64 {
        self.occ_lo
    }
    #[inline]
    pub fn occ_hi(&self) -> u64 {
        self.occ_hi
    }
    #[inline]
    pub fn food_lo(&self) -> u64 {
        self.food_lo
    }
    #[inline]
    pub fn food_hi(&self) -> u64 {
        self.food_hi
    }

    #[inline]
    fn bit_lo(c: i32) -> u64 {
        if (0..64).contains(&c) { 1u64 << c } else { 0 }
    }

    #[inline]
    fn bit_hi(c: i32) -> u64 {
        if (64..128).contains(&c) { 1u64 << (c - 64) } else { 0 }
    }

    #[inline]
    fn occ_inc(&mut self, c: i32) {
        let i = c as usize;
        self.occ[i] = self.occ[i].wrapping_add(1);
        self.occ_lo |= Self::bit_lo(c);
        self.occ_hi |= Self::bit_hi(c);
    }

    #[inline]
    fn occ_dec(&mut self, c: i32) {
        let i = c as usize;
        self.occ[i] = self.occ[i].wrapping_sub(1);
        if self.occ[i] == 0 {
            self.occ_lo &= !Self::bit_lo(c);
            self.occ_hi &= !Self::bit_hi(c);
        }
    }

    #[inline]
    fn flip_food(&mut self, c: i32) {
        self.food_lo ^= Self::bit_lo(c);
        self.food_hi ^= Self::bit_hi(c);
    }

    /// From-scratch version of Hash (reference for tests).
    pub fn compute_hash(&self) -> u64 {
        let mut h = 0u64;
        for s in 0..self.num_snakes {
            if self.alive[s] {
                h ^= self.geo.z_head(s, self.head(s)) ^ self.geo.z_stats(s, self.health[s], self.length[s]);
                for k in 1..self.length[s] {
                    h ^= self.geo.z_body(s, self.body(s, k));
                }
            }
        }
        for c in 0..self.geo.cells() as i32 {
            if self.food[c as usize] {
                h ^= self.geo.z_food(c);
            }
            if self.hazard[c as usize] > 0 {
                h ^= self.geo.z_haz(c);
            }
        }
        h
    }

    #[inline]
    pub fn health(&self, s: usize) -> i32 {
        self.health[s]
    }

    #[inline]
    pub fn length(&self, s: usize) -> usize {
        self.length[s]
    }

    #[inline]
    pub fn alive(&self, s: usize) -> bool {
        self.alive[s]
    }

    #[inline]
    pub fn body(&self, s: usize, k: usize) -> i32 {
        self.ring[s * self.ring_size + ((self.head_pos[s] + k) & self.ring_mask)]
    }

    #[inline]
    pub fn head(&self, s: usize) -> i32 {
        self.ring[s * self.ring_size + self.head_pos[s]]
    }

    #[inline]
    pub fn is_food(&self, c: i32) -> bool {
        self.food[c as usize]
    }

    #[inline]
    pub fn hazard(&self, c: i32) -> i32 {
        self.hazard[c as usize] as i32
    }

    #[inline]
    pub fn occupancy(&self, c: i32) -> i32 {
        self.occ[c as usize] as i32
    }

    pub fn alive_count(&self) -> usize {
        (0..self.num_snakes).filter(|&s| self.alive[s]).count()
    }

    pub fn set_food(&mut self, c: i32, v: bool) {
        if self.food[c as usize] != v {
            self.food[c as usize] = v;
            self.flip_food(c);
            self.hash ^= self.geo.z_food(c);
        }
    }

    pub fn add_hazard(&mut self, c: i32) {
        if self.hazard[c as usize] == 0 {
            self.hash ^= self.geo.z_haz(c);
        }
        self.hazard[c as usize] = self.hazard[c as usize].wrapping_add(1);
        self.has_hazard = true;
    }

    /// body[0] is the head. Returns the snake's index.
    pub fn add_snake(&mut self, hp: i32, body: &[i32]) -> usize {
        if self.num_snakes >= self.max_snakes {
            panic!("too many snakes");
        }
        if body.is_empty() || body.len() > self.ring_size {
            panic!("bad body length");
        }
        let s = self.num_snakes;
        self.num_snakes += 1;
        self.health[s] = hp;
        self.length[s] = body.len();
        self.head_pos[s] = 0;
        self.alive[s] = true;

        for k in 0..body.len() {
            self.ring[s * self.ring_size + k] = body[k];
            self.occ_inc(body[k]);
            self.hash ^= if k == 0 { self.geo.z_head(s, body[0]) } else { self.geo.z_body(s, body[k]) };
        }
        self.hash ^= self.geo.z_stats(s, hp, body.len());
        s
    }

    pub fn copy_from(&mut self, o: &Board) {
        self.num_snakes = o.num_snakes;
        self.turn = o.turn;
        self.hazard_damage = o.hazard_damage;
        self.hash = o.hash;
        self.occ_lo = o.occ_lo;
        self.occ_hi = o.occ_hi;
        self.food_lo = o.food_lo;
        self.food_hi = o.food_hi;
        let n = self.num_snakes;
        self.health[..n].copy_from_slice(&o.health[..n]);
        self.length[..n].copy_from_slice(&o.length[..n]);
        self.head_pos[..n].copy_from_slice(&o.head_pos[..n]);
        self.alive[..n].copy_from_slice(&o.alive[..n]);
        for s in 0..n {
            if self.alive[s] {
                let b = s * self.ring_size;
                let start = self.head_pos[s];
                let first = self.length[s].min(self.ring_size - start);
                self.ring[b + start..b + start + first].copy_from_slice(&o.ring[b + start..b + start + first]);
                if first < self.length[s] {
                    let rest = self.length[s] - first;
                    self.ring[b..b + rest].copy_from_slice(&o.ring[b..b + rest]);
                }
            }
        }
        let cells = self.geo.cells();
        self.food[..cells].copy_from_slice(&o.food[..cells]);
        if self.has_hazard || o.has_hazard {
            self.hazard[..cells].copy_from_slice(&o.hazard[..cells]);
        }
        self.has_hazard = o.has_hazard;
        self.occ[..cells].copy_from_slice(&o.occ[..cells]);
    }

    pub fn clone_board(&self) -> Board {
        let mut b = Board::new(self.geo.clone(), self.max_snakes);
        b.copy_from(self);
        b
    }

    /// Removes the snake's segments; its health/length hash term is handled by Step.
    fn kill(&mut self, s: usize) {
        self.alive[s] = false;
        let b = s * self.ring_size;
        for k in 0..self.length[s] {
            let c = self.ring[b + ((self.head_pos[s] + k) & self.ring_mask)];
            self.occ_dec(c);
            self.hash ^= if k == 0 { self.geo.z_head(s, c) } else { self.geo.z_body(s, c) };
        }
    }

    /// Advances one turn following the official standard rules. `moves[s]` is snake s's move; entries for dead snakes
    /// are ignored.
    pub fn step(&mut self, moves: &[Dir]) {
        let n = self.num_snakes;
        self.turn += 1;

        // 1. Move: push the new head, pop the tail
        for s in 0..n {
            self.elim[s] = false;
            if self.alive[s] {
                self.hash ^= self.geo.z_stats(s, self.health[s], self.length[s]);
                let b = s * self.ring_size;
                let h = self.ring[b + self.head_pos[s]];
                let tail_idx = b + ((self.head_pos[s] + self.length[s] - 1) & self.ring_mask);
                let tail = self.ring[tail_idx];
                if self.length[s] > 1 {
                    self.hash ^= self.geo.z_body(s, h) ^ self.geo.z_body(s, tail);
                }
                self.occ_dec(tail);
                let nh = self.geo.neighbor(h, moves[s]);
                self.new_head[s] = nh;
                self.head_pos[s] = (self.head_pos[s] + self.ring_size - 1) & self.ring_mask;
                let c = if nh >= 0 { nh } else { h };
                self.ring[b + self.head_pos[s]] = c;
                self.occ_inc(c);
                self.hash ^= self.geo.z_head(s, h) ^ self.geo.z_head(s, c);
                self.health[s] -= 1;
            }
        }

        // 2. Hazard damage (none on the standard ladder; no damage when there is food on the cell)
        if self.hazard_damage > 0 {
            for s in 0..n {
                let nh = self.new_head[s];
                if self.alive[s] && nh >= 0 && self.hazard[nh as usize] > 0 && !self.food[nh as usize] {
                    self.health[s] -= self.hazard_damage * self.hazard[nh as usize] as i32;
                }
            }
        }

        // 3. Eat: health back to full and the tail is duplicated. Several snakes can eat the same food; it is removed
        // afterwards.
        let mut ate = false;
        for s in 0..n {
            let nh = self.new_head[s];
            if self.alive[s] && nh >= 0 && self.food[nh as usize] {
                ate = true;
                self.health[s] = 100;
                let b = s * self.ring_size;
                let tail = self.ring[b + ((self.head_pos[s] + self.length[s] - 1) & self.ring_mask)];
                self.ring[b + ((self.head_pos[s] + self.length[s]) & self.ring_mask)] = tail;
                self.length[s] += 1;
                self.occ_inc(tail);
                self.hash ^= self.geo.z_body(s, tail);
            }
        }

        if ate {
            for s in 0..n {
                let nh = self.new_head[s];
                if self.alive[s] && nh >= 0 && self.food[nh as usize] {
                    self.food[nh as usize] = false;
                    self.flip_food(nh);
                    self.hash ^= self.geo.z_food(nh);
                }
            }
        }

        // 4a. Eliminate out-of-bounds and starved snakes first; they are no longer obstacles for collision checks
        for s in 0..n {
            if self.alive[s] && (self.new_head[s] < 0 || self.health[s] <= 0) {
                self.kill(s);
            }
        }

        // 4b. Collisions: decide them all against the same state first, then apply together
        for s in 0..n {
            if self.alive[s] {
                let h = self.new_head[s];
                let mut heads = 0;
                for t in 0..n {
                    if self.alive[t] && self.new_head[t] == h {
                        heads += 1;
                    }
                }
                if self.occ[h as usize] as i32 > heads {
                    self.elim[s] = true;
                } else if heads > 1 {
                    for t in 0..n {
                        if t != s && self.alive[t] && self.new_head[t] == h && self.length[s] <= self.length[t] {
                            self.elim[s] = true;
                        }
                    }
                }
            }
        }

        for s in 0..n {
            if self.elim[s] && self.alive[s] {
                self.kill(s);
            }
        }

        for s in 0..n {
            if self.alive[s] {
                self.hash ^= self.geo.z_stats(s, self.health[s], self.length[s]);
            }
        }
    }
}
