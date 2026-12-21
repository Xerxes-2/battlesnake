use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use crate::board::{Board, Dir, Geometry};
use crate::eval::{Eval, Territory};
use crate::time::{Time, ms, tick};
use crate::weights::Weights;

/// Result of one search: the chosen move, the deepest fully completed depth, the score and the node count.
#[derive(Clone, Copy, Debug)]
pub struct SearchInfo {
    pub move_dir: Dir,
    pub depth: usize,
    pub score: f64,
    pub nodes: i64,
    /// The paranoid search saw only losses, move/depth/score come from the nearest-opponent-only re-search
    pub relaxed: bool,
}

/// How a Searcher plays; fixed for its lifetime.
#[derive(Clone, Copy, Debug)]
pub struct SearchConfig {
    pub weights: Weights,
    /// Move ordering (TT hint + history); off = the plain fixed order
    pub ordering: bool,
    /// Reuse stored scores from the table, not just best-move hints
    pub use_scores: bool,
    /// Only reuse scores stored at exactly the same remaining depth
    pub exact_depth_only: bool,
    /// false restores the pre-0.6.1 behaviour
    pub sound_proofs: bool,
    pub relax_near: bool,
    pub diversity: i32,
    /// 0.7.6: try the reply combination that refuted the previous own move first (killer-style)
    pub refutation: bool,
    /// 0.7.6: null-window scout for later own moves at depth >= 3, full re-search on fail high
    pub pvs: bool,
    /// 0.7.8: root moves after which going straight on next turn hits a wall lose this much.
    pub timeout_guard: f64,
    /// 0.7.8's guard also shifted proven scores; for A/B only
    pub guard_proven: bool,
}

impl SearchConfig {
    #[inline]
    pub fn make(w: Weights) -> Self {
        SearchConfig {
            weights: w,
            ordering: true,
            use_scores: true,
            exact_depth_only: false,
            sound_proofs: true,
            relax_near: false,
            diversity: 2,
            refutation: true,
            pvs: true,
            timeout_guard: 2.0,
            guard_proven: false,
        }
    }
}

/// When one search stops.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub stop_at: tick,
    pub nodes: i64,
    pub depth: usize,
}

impl Limits {
    #[inline]
    pub fn until(stop_at: tick) -> Self {
        Limits { stop_at, nodes: 0, depth: usize::MAX }
    }
    #[inline]
    pub fn for_ms(t: ms) -> Self {
        Self::until(Time::after(t))
    }
    #[inline]
    pub fn nodes(n: i64) -> Self {
        Limits { stop_at: Time::never(), nodes: n, depth: usize::MAX }
    }
    #[inline]
    pub fn depth(d: usize) -> Self {
        Limits { stop_at: Time::never(), nodes: 0, depth: d }
    }
}

/// Transposition table entry, 16 bytes. The slot index is the hash's low bits. Data is the score's bits;
/// Key = meta ^^^ Data, meta = check (hash high 32 bits) << 32 | depth << 24 | flag << 16 | move << 8 | age,
/// flag 0 none, 1 exact, 2 lower bound, 3 upper bound.
#[repr(C)]
pub struct TTEntry {
    pub data: AtomicU64,
    pub key: AtomicU64,
}

impl TTEntry {
    fn new() -> Self {
        TTEntry { data: AtomicU64::new(0), key: AtomicU64::new(0) }
    }
}

/// A transposition table, shareable by several Searchers (Lazy SMP). Age counts searches, for replacement.
pub struct TTable {
    entries: Vec<TTEntry>,
    mask: usize,
    age: AtomicU8,
}

impl TTable {
    pub fn new(bits: u32) -> Self {
        let n = 1usize << bits;
        TTable { entries: (0..n).map(|_| TTEntry::new()).collect(), mask: n - 1, age: AtomicU8::new(0) }
    }

    pub fn entries(&self) -> &[TTEntry] {
        &self.entries
    }

    pub fn mask(&self) -> usize {
        self.mask
    }

    pub fn age(&self) -> u8 {
        self.age.load(Ordering::Relaxed)
    }

    pub fn clear(&self) {
        for e in &self.entries {
            e.data.store(0, Ordering::Relaxed);
            e.key.store(0, Ordering::Relaxed);
        }
    }
}

const MAX_PLY: usize = 64;
const WIN: f64 = 1e6;
const LIKELY_WIN: f64 = 1e5;
const CHECK_MASK: i64 = 255;
const TT_BITS: u32 = 19;

const SKIP_SIZE: [usize; 20] = [1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4];
const SKIP_PHASE: [usize; 20] = [0, 1, 0, 1, 2, 3, 0, 1, 2, 3, 4, 5, 0, 1, 2, 3, 4, 5, 6, 7];

/// Sorts dst[off .. off+n-1] by descending hist[head*4+dir], with `first` (if present) in front.
#[inline]
fn order_moves(dst: &mut [Dir], off: usize, n: usize, hist: &[i32], head: i32, first: i32, key: &mut [i32; 4]) {
    for i in 0..n {
        let d = dst[off + i].index() as i32;
        key[i] = if d == first { i32::MAX } else { hist[(head as usize) * 4 + d as usize] };
    }
    for i in 1..n {
        let k = key[i];
        let m = dst[off + i];
        let mut j = i as i32 - 1;
        while j >= 0 && key[j as usize] < k {
            key[j as usize + 1] = key[j as usize];
            dst[off + j as usize + 1] = dst[off + j as usize];
            j -= 1;
        }
        key[(j + 1) as usize] = k;
        dst[off + (j + 1) as usize] = m;
    }
}

#[inline]
fn tail_bits(b: &Board) -> (u64, u64) {
    let mut lo = 0u64;
    let mut hi = 0u64;
    for s in 0..b.num_snakes() {
        if b.alive(s) {
            let c = b.body(s, b.length(s) - 1);
            if c < 64 {
                lo |= 1u64 << c;
            } else if c < 128 {
                hi |= 1u64 << (c - 64);
            }
        }
    }
    (lo, hi)
}

/// A cell is blocked next turn if a body segment will still be there: anything except a tail that is about to move.
#[inline]
fn blocked(b: &Board, c: i32, tail_lo: u64, tail_hi: u64) -> bool {
    let o = b.occupancy(c);
    if o == 0 {
        false
    } else if o > 1 {
        true
    } else {
        let tail = if c < 64 { tail_lo & (1u64 << c) } else { tail_hi & (1u64 << (c - 64)) } != 0;
        !tail
    }
}

/// Writes snake s's candidate moves into dst[off..] and returns how many.
#[inline]
fn gen_moves(geo: &Geometry, b: &Board, s: usize, dst: &mut [Dir], off: usize, tail_lo: u64, tail_hi: u64) -> usize {
    let h = b.head(s);
    let mut k = 0usize;
    for d in Dir::ALL {
        let nb = geo.neighbor(h, d);
        if nb >= 0 && !blocked(b, nb, tail_lo, tail_hi) {
            dst[off + k] = d;
            k += 1;
        }
    }
    if k == 0 {
        for d in Dir::ALL {
            if geo.neighbor(h, d) >= 0 {
                dst[off + k] = d;
                k += 1;
            }
        }
    }
    if k == 0 {
        dst[off] = Dir::Up;
        k = 1;
    }
    k
}

/// Move for a snake that is not searched: the safe move whose target has the most open neighbours.
#[inline]
fn default_move(geo: &Geometry, b: &Board, s: usize, tail_lo: u64, tail_hi: u64) -> Dir {
    let mut tmp = [Dir::Up; 4];
    let n = gen_moves(geo, b, s, &mut tmp, 0, tail_lo, tail_hi);
    let h = b.head(s);
    let mut best = tmp[0];
    let mut best_free = -1;
    for &d in tmp.iter().take(n) {
        let t = geo.neighbor(h, d);
        if t >= 0 {
            let mut free = 0;
            for nb_dir in Dir::ALL {
                let nb = geo.neighbor(t, nb_dir);
                if nb >= 0 && !blocked(b, nb, tail_lo, tail_hi) {
                    free += 1;
                }
            }
            if free > best_free {
                best_free = free;
                best = d;
            }
        }
    }
    best
}

/// Iterative-deepening paranoid alpha-beta over simultaneous moves.
pub struct Searcher {
    geo: Arc<Geometry>,
    max_snakes: usize,
    weights: Weights,
    ordering: bool,
    use_scores: bool,
    exact_depth_only: bool,
    sound_proofs: bool,
    relax_near: bool,
    diversity: i32,
    refutation: bool,
    pvs: bool,
    guard: f64,
    guard_proven: bool,
    helper: usize,
    territory: Territory,
    boards: Vec<Board>,
    moves: Vec<Dir>,
    my_moves: Vec<[Dir; 4]>,
    adv: Vec<usize>,
    adv_moves: Vec<Dir>,
    adv_count: Vec<usize>,
    odo: Vec<usize>,
    refute: Vec<usize>,
    root_score: [f64; 4],
    root_pen: [f64; 4],
    own_table: bool,
    table: Arc<TTable>,
    tt_mask: usize,
    age: u8,
    stop: Arc<AtomicBool>,
    hist_me: Vec<i32>,
    hist_opp: Vec<i32>,
    key: [i32; 4],
    max_depth: usize,
    me: usize,
    deadline: tick,
    nodes: i64,
    aborted: bool,
    node_limit: i64,
    relaxed: bool,
}

impl Searcher {
    pub fn new(geo: Arc<Geometry>, max_snakes: usize, config: SearchConfig) -> Self {
        let table = Arc::new(TTable::new(TT_BITS));
        Self::with_table(geo, max_snakes, config, table, 0, true)
    }

    pub fn with_table(
        geo: Arc<Geometry>,
        max_snakes: usize,
        config: SearchConfig,
        table: Arc<TTable>,
        helper: usize,
        own_table: bool,
    ) -> Self {
        let cells = geo.cells();
        let weights = config.weights;
        let tt_mask = table.mask();
        let nply = MAX_PLY + 2;
        Searcher {
            territory: Territory::new(geo.clone(), max_snakes),
            boards: (0..nply).map(|_| Board::new(geo.clone(), max_snakes)).collect(),
            moves: vec![Dir::Up; (MAX_PLY + 1) * max_snakes],
            my_moves: (0..MAX_PLY + 1).map(|_| [Dir::Up; 4]).collect(),
            adv: vec![0usize; (MAX_PLY + 1) * max_snakes],
            adv_moves: vec![Dir::Up; (MAX_PLY + 1) * max_snakes * 4],
            adv_count: vec![0usize; (MAX_PLY + 1) * max_snakes],
            odo: vec![0usize; (MAX_PLY + 1) * max_snakes],
            refute: vec![0usize; (MAX_PLY + 1) * max_snakes],
            root_score: [0.0; 4],
            root_pen: [0.0; 4],
            geo,
            max_snakes,
            weights,
            ordering: config.ordering,
            use_scores: config.use_scores,
            exact_depth_only: config.exact_depth_only,
            sound_proofs: config.sound_proofs,
            relax_near: config.relax_near,
            diversity: config.diversity,
            refutation: config.ordering && config.refutation,
            pvs: config.pvs,
            guard: config.timeout_guard,
            guard_proven: config.guard_proven,
            helper,
            own_table,
            tt_mask,
            table,
            age: 0,
            stop: Arc::new(AtomicBool::new(false)),
            hist_me: vec![0; cells * 4],
            hist_opp: vec![0; cells * 4],
            key: [0; 4],
            max_depth: MAX_PLY,
            me: 0,
            deadline: 0,
            nodes: 0,
            aborted: false,
            node_limit: 0,
            relaxed: false,
        }
    }

    pub fn tt_bits() -> u32 {
        TT_BITS
    }

    /// Ask a running Search (on another thread) to stop soon. Cleared when the next Search starts.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Forget hints and history (e.g. a new game).
    pub fn clear(&mut self) {
        self.table.clear();
        self.hist_me.fill(0);
        self.hist_opp.fill(0);
    }

    fn hash_board(b: &Board) -> u64 {
        b.hash() | 1
    }

    fn to_tt(v: f64, ply: usize) -> f64 {
        if v > WIN / 2.0 {
            v + ply as f64
        } else if v < -WIN / 2.0 {
            v - ply as f64
        } else {
            v
        }
    }

    fn from_tt(v: f64, ply: usize) -> f64 {
        if v > WIN / 2.0 {
            v - ply as f64
        } else if v < -WIN / 2.0 {
            v + ply as f64
        } else {
            v
        }
    }

    fn check_time(&mut self) {
        if (self.node_limit > 0 && self.nodes >= self.node_limit)
            || ((self.nodes & CHECK_MASK) == 0 && (Time::now() > self.deadline || self.stop.load(Ordering::Relaxed)))
        {
            self.aborted = true;
        }
    }

    /// Value of boards[ply] for me with `depth` plies left, inside the window (alpha, beta).
    fn max_node(&mut self, ply: usize, depth: usize, alpha: f64, beta: f64, n_mine: usize) -> f64 {
        let (tail_lo, tail_hi) = tail_bits(&self.boards[ply]);
        let nm = if ply == 0 {
            n_mine
        } else {
            gen_moves(&self.geo, &self.boards[ply], self.me, &mut self.my_moves[ply], 0, tail_lo, tail_hi)
        };
        let my_head0 = self.boards[ply].head(self.me);
        let ms = self.max_snakes;
        let row = ply * ms;
        let am_row = row * 4;
        let mut hash = 0u64;
        let mut slot = 0usize;

        let mut cut = f64::NAN;

        if self.ordering && ply > 0 {
            hash = Self::hash_board(&self.boards[ply]);
            slot = (hash as usize) & self.tt_mask;
            let (flag, data, meta, hit) = {
                let e = &self.table.entries[slot];
                let data = e.data.load(Ordering::Relaxed);
                let key = e.key.load(Ordering::Relaxed);
                let meta = key ^ data;
                let flag = ((meta >> 16) & 0xff) as u8;
                let hit = ((meta >> 32) as u32 == (hash >> 32) as u32) && flag != 0;
                (flag, data, meta, hit)
            };
            if hit && self.use_scores && !self.relaxed {
                let td = ((meta >> 24) & 0xff) as usize;
                if td == depth || (td > depth && !self.exact_depth_only) {
                    let v = Self::from_tt(f64::from_bits(data), ply);
                    match flag {
                        1 => cut = v,
                        2 if v >= beta => cut = v,
                        3 if v <= alpha => cut = v,
                        _ => {}
                    }
                }
            }
            if cut.is_nan() && nm > 1 {
                let tt_move = if hit { ((meta >> 8) & 0xff) as i32 } else { -1 };
                order_moves(&mut self.my_moves[ply], 0, nm, &self.hist_me, my_head0, tt_move, &mut self.key);
            }
        }

        if !cut.is_nan() {
            return cut;
        }

        // Opponents: adversarial if their head can meet mine within the remaining plies
        let my_head = self.boards[ply].head(self.me);
        let mx = self.geo.x(my_head);
        let my = self.geo.y(my_head);
        let mut na = 0usize;
        let mut opps = 0;
        let n_snakes = self.boards[ply].num_snakes();
        for s in 0..n_snakes {
            if s != self.me && self.boards[ply].alive(s) {
                opps += 1;
            }
        }

        // Snakes moved by Default this node: their deaths are guesses, not forced
        let mut simplified = false;
        let mut nearest: i32 = -1;
        if self.relaxed {
            let mut bd = i32::MAX;
            for s in 0..n_snakes {
                if s != self.me && self.boards[ply].alive(s) {
                    let h = self.boards[ply].head(s);
                    let dist = (self.geo.x(h) - mx).abs() + (self.geo.y(h) - my).abs();
                    if dist < bd {
                        bd = dist;
                        nearest = s as i32;
                    }
                }
            }
        }

        for s in 0..n_snakes {
            if s != self.me && self.boards[ply].alive(s) {
                let h = self.boards[ply].head(s);
                let dist = (self.geo.x(h) - mx).abs() + (self.geo.y(h) - my).abs();
                if (!self.relaxed || s as i32 == nearest || (self.relax_near && dist <= 2))
                    && ((self.sound_proofs && opps == 1) || dist <= 2 * depth as i32)
                {
                    self.adv[row + na] = s;
                    let ac = gen_moves(
                        &self.geo,
                        &self.boards[ply],
                        s,
                        &mut self.adv_moves[am_row..],
                        na * 4,
                        tail_lo,
                        tail_hi,
                    );
                    self.adv_count[row + na] = ac;
                    if self.ordering && ac > 1 {
                        order_moves(&mut self.adv_moves[am_row..], na * 4, ac, &self.hist_opp, h, -1, &mut self.key);
                    }
                    na += 1;
                } else {
                    let d = default_move(&self.geo, &self.boards[ply], s, tail_lo, tail_hi);
                    self.moves[row + s] = d;
                    simplified = true;
                }
            }
        }

        let mut best = f64::NEG_INFINITY;
        let mut best_i = 0usize;
        let mut i = 0usize;

        while i < nm && !self.aborted {
            let dir_i = self.my_moves[ply][i];
            self.moves[row + self.me] = dir_i;
            let pen = if ply == 0 { self.root_pen[dir_i.index()] } else { 0.0 };
            let a0 = alpha.max(best);
            let a = if self.guard_proven || a0.abs() < WIN / 2.0 { a0 + pen } else { a0 };
            let mut worst = f64::INFINITY;
            let mut scout = self.pvs && depth >= 3 && i > 0 && a > f64::NEG_INFINITY && a < beta;
            let mut pass = true;

            while pass {
                let cap = if scout { a.next_up() } else { beta };
                worst = f64::INFINITY;
                self.odo[row..row + na].fill(0);
                let mut fin = false;

                while !fin {
                    for j in 0..na {
                        let s = self.adv[row + j];
                        let d = self.adv_moves[am_row + j * 4 + self.odo[row + j]];
                        self.moves[row + s] = d;
                    }

                    let (child_alive_me, child_alive_count, child_num_snakes) = {
                        let (left, right) = self.boards.split_at_mut(ply + 1);
                        let parent = &left[ply];
                        let child = &mut right[0];
                        child.copy_from(parent);
                        child.step(&self.moves[row..row + ms]);
                        (child.alive(self.me), child.alive_count(), child.num_snakes())
                    };
                    self.nodes += 1;
                    self.check_time();

                    let v = if !child_alive_me {
                        -WIN + ply as f64
                    } else if child_num_snakes > 1 && child_alive_count == 1 {
                        if simplified && self.sound_proofs { LIKELY_WIN - ply as f64 } else { WIN - ply as f64 }
                    } else if depth == 1 {
                        Eval::evaluate(&self.weights, &mut self.territory, &self.boards[ply + 1], self.me)
                    } else {
                        let r = self.max_node(ply + 1, depth - 1, a, cap.min(worst), 0);
                        if simplified && self.sound_proofs && r > WIN / 2.0 { r - WIN + LIKELY_WIN } else { r }
                    };

                    if v < worst {
                        worst = v;
                        for j in 0..na {
                            self.refute[row + j] = self.odo[row + j];
                        }
                    }

                    if worst <= a || self.aborted {
                        if self.ordering && !self.aborted && depth > 1 {
                            for j in 0..na {
                                let s = self.adv[row + j];
                                let i4 = (self.boards[ply].head(s) as usize) * 4 + self.moves[row + s].index();
                                self.hist_opp[i4] += (depth * depth) as i32;
                            }
                        }
                        fin = true;
                    } else {
                        let mut j = 0usize;
                        let mut carry = true;
                        while carry && j < na {
                            self.odo[row + j] += 1;
                            if self.odo[row + j] == self.adv_count[row + j] {
                                self.odo[row + j] = 0;
                                j += 1;
                            } else {
                                carry = false;
                            }
                        }
                        if carry {
                            fin = true;
                        }
                    }
                }

                if scout && worst > a && !self.aborted {
                    scout = false;
                } else {
                    pass = false;
                }
            }

            // The reply that hurt this move most is tried first against the next one (killer-style)
            if self.refutation && !self.aborted {
                for j in 0..na {
                    let k = self.refute[row + j];
                    if k > 0 {
                        let am = &mut self.adv_moves[am_row..];
                        let m = am[j * 4 + k];
                        for t in (1..=k).rev() {
                            am[j * 4 + t] = am[j * 4 + t - 1];
                        }
                        am[j * 4] = m;
                    }
                }
            }

            if !self.aborted {
                if self.guard_proven || worst.abs() < WIN / 2.0 {
                    worst -= pen;
                }
                if ply == 0 {
                    self.root_score[i] = worst;
                }
                if worst > best {
                    best = worst;
                    best_i = i;
                }
                if best >= beta {
                    i = nm;
                } else {
                    i += 1;
                }
            }
        }

        if self.ordering && !self.aborted && nm > 1 {
            let d = self.my_moves[ply][best_i];
            let i4 = (my_head0 as usize) * 4 + d.index();
            self.hist_me[i4] += (depth * depth) as i32;
        }

        if self.ordering && !self.aborted && ply > 0 && !self.relaxed {
            let e = &self.table.entries[slot];
            let data_old = e.data.load(Ordering::Relaxed);
            let key_old = e.key.load(Ordering::Relaxed);
            let old = key_old ^ data_old;
            let check = (hash >> 32) as u32;
            let keep = ((old >> 16) & 0xff) != 0
                && depth < (((old >> 24) & 0xff) as usize)
                && (((old >> 32) as u32 == check) || ((old & 0xff) as u8 == self.age));
            if !keep {
                let flag: u8 = if best <= alpha {
                    3
                } else if best >= beta {
                    2
                } else {
                    1
                };
                let data = Self::to_tt(best, ply).to_bits();
                let meta = ((check as u64) << 32)
                    | (((depth as u8) as u64) << 24)
                    | ((flag as u64) << 16)
                    | (((self.my_moves[ply][best_i].index() as u8) as u64) << 8)
                    | (self.age as u64);
                e.data.store(data, Ordering::Relaxed);
                e.key.store(meta ^ data, Ordering::Relaxed);
            }
        }

        best
    }

    /// Fills root_pen: a move gets `guard` if moving the same way again next turn leaves the board.
    fn set_root_penalties(&mut self, nm: usize) {
        self.root_pen = [0.0; 4];
        if self.guard > 0.0 {
            let head = self.boards[0].head(self.me);
            for i in 0..nm {
                let d = self.my_moves[0][i];
                let c = self.geo.neighbor(head, d);
                if c >= 0 && self.geo.neighbor(c, d) < 0 {
                    self.root_pen[d.index()] = self.guard;
                }
            }
        }
    }

    fn deepen(&mut self, nm: usize) -> SearchInfo {
        let mut result =
            SearchInfo { move_dir: self.my_moves[0][0], depth: 0, score: 0.0, nodes: 0, relaxed: self.relaxed };
        let mut depth = if self.helper % 2 == 1 { 2 } else { 1 };
        let mut fin = false;

        while !fin && depth <= MAX_PLY.min(self.max_depth) {
            let skip = self.diversity == 2 && self.helper > 0 && {
                let k = (self.helper - 1) % 20;
                ((depth + SKIP_PHASE[k]) / SKIP_SIZE[k]) % 2 == 1
            };
            if skip {
                depth += 1;
            } else {
                self.root_score[..nm].fill(f64::NEG_INFINITY);
                let v = self.max_node(0, depth, f64::NEG_INFINITY, f64::INFINITY, nm);

                let mut bi: i32 = -1;
                for i in 0..nm {
                    if self.root_score[i] > f64::NEG_INFINITY
                        && (bi < 0 || self.root_score[i] > self.root_score[bi as usize])
                    {
                        bi = i as i32;
                    }
                }

                if bi >= 0 && (!self.aborted || self.root_score[0] > f64::NEG_INFINITY) {
                    result = SearchInfo {
                        move_dir: self.my_moves[0][bi as usize],
                        depth: if self.aborted { result.depth } else { depth },
                        score: self.root_score[bi as usize],
                        nodes: self.nodes,
                        relaxed: self.relaxed,
                    };
                }

                if self.aborted {
                    fin = true;
                } else {
                    for i in 1..nm {
                        let s = self.root_score[i];
                        let m = self.my_moves[0][i];
                        let mut j = i;
                        while j > 0 && self.root_score[j - 1] < s {
                            self.root_score[j] = self.root_score[j - 1];
                            self.my_moves[0][j] = self.my_moves[0][j - 1];
                            j -= 1;
                        }
                        self.root_score[j] = s;
                        self.my_moves[0][j] = m;
                    }
                    if v.abs() > WIN / 2.0 {
                        fin = true;
                    }
                    depth += 1;
                }
            }
        }
        result
    }

    /// Best move for snake my_snake on root within `limits`. Always returns a legal move.
    pub fn search(&mut self, root: &Board, my_snake: usize, limits: Limits) -> SearchInfo {
        self.stop.store(false, Ordering::Relaxed);
        self.search_core(root, my_snake, limits)
    }

    pub fn reset_stop(&self) {
        self.stop.store(false, Ordering::Relaxed);
    }

    pub fn search_core(&mut self, root: &Board, my_snake: usize, limits: Limits) -> SearchInfo {
        self.me = my_snake;
        self.deadline = limits.stop_at;
        self.node_limit = limits.nodes;
        self.max_depth = limits.depth;
        self.nodes = 0;
        self.aborted = false;
        self.relaxed = false;
        self.boards[0].copy_from(root);

        if self.own_table {
            let new_age = self.table.age.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            self.age = new_age;
        } else {
            self.age = self.table.age.load(Ordering::Relaxed);
        }

        for i in 0..self.hist_me.len() {
            self.hist_me[i] >>= 2;
            self.hist_opp[i] >>= 2;
        }

        let (tail_lo, tail_hi) = tail_bits(&self.boards[0]);
        let nm = gen_moves(&self.geo, &self.boards[0], self.me, &mut self.my_moves[0], 0, tail_lo, tail_hi);
        self.set_root_penalties(nm);
        let mut result = SearchInfo { move_dir: self.my_moves[0][0], depth: 0, score: 0.0, nodes: 0, relaxed: false };

        if nm > 1 {
            result = self.deepen(nm);
            let mut opps = 0;
            for s in 0..root.num_snakes() {
                if s != self.me && root.alive(s) {
                    opps += 1;
                }
            }
            if self.sound_proofs && opps >= 2 && result.score < -WIN / 2.0 && !self.aborted {
                self.relaxed = true;
                let r = self.deepen(nm);
                self.relaxed = false;
                if r.depth > 0 {
                    result = r;
                }
            }
        }

        result.nodes = self.nodes;
        result
    }
}

/// Lazy SMP: `threads` Searchers share one table and search the same root at once; the deepest finished result wins.
pub struct ParallelSearcher {
    table: Arc<TTable>,
    workers: Vec<Searcher>,
}

impl ParallelSearcher {
    pub fn new(geo: Arc<Geometry>, max_snakes: usize, config: SearchConfig, threads: usize) -> Self {
        let table = Arc::new(TTable::new(TT_BITS));
        let n = threads.max(1);
        let workers =
            (0..n).map(|i| Searcher::with_table(geo.clone(), max_snakes, config, table.clone(), i, false)).collect();
        ParallelSearcher { table, workers }
    }

    pub fn threads(&self) -> usize {
        self.workers.len()
    }

    pub fn clear(&mut self) {
        for w in &mut self.workers {
            w.clear();
        }
    }

    /// Searches with the main thread plus up to `helpers` extra threads within `limits`.
    pub fn search(&mut self, root: &Board, me: usize, limits: Limits, helpers: usize) -> SearchInfo {
        self.table.age.fetch_add(1, Ordering::Relaxed);
        let n = helpers.min(self.workers.len() - 1);
        if n == 0 {
            return self.workers[0].search(root, me, limits);
        }

        let stops: Vec<_> = self.workers[1..=n].iter().map(|w| w.stop.clone()).collect();
        for w in &self.workers[1..=n] {
            w.reset_stop();
        }

        let (main_worker, rest) = self.workers.split_at_mut(1);
        let (main, helpers_res) = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(n);
            for w in rest[..n].iter_mut() {
                handles.push(scope.spawn(move || w.search_core(root, me, limits)));
            }
            let main = main_worker[0].search(root, me, limits);
            for s in &stops {
                s.store(true, Ordering::Relaxed);
            }
            let mut results = Vec::with_capacity(n);
            for h in handles {
                results.push(h.join().unwrap());
            }
            (main, results)
        });

        let mut best = main;
        let mut nodes = main.nodes;
        for r in helpers_res {
            nodes += r.nodes;
            if r.relaxed == main.relaxed && r.depth > best.depth {
                best = r;
            }
        }
        best.nodes = nodes;
        best
    }
}
