mod probe;
mod texel;

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use snake_engine::*;

/// Local self-play on the official standard map rules. See the original module docs for bot spec syntax.
type Bot = Box<dyn FnMut(&Board, usize) -> Dir>;

static TOTAL_NODES: AtomicI64 = AtomicI64::new(0);
static TIMEOUT_RATE_BITS: AtomicU64 = AtomicU64::new(0);

fn timeout_rate() -> f64 {
    f64::from_bits(TIMEOUT_RATE_BITS.load(Ordering::Relaxed))
}

fn set_timeout_rate(v: f64) {
    TIMEOUT_RATE_BITS.store(v.to_bits(), Ordering::Relaxed);
}

fn count(r: SearchInfo) -> Dir {
    TOTAL_NODES.fetch_add(r.nodes, Ordering::Relaxed);
    r.move_dir
}

fn stats_line(elapsed_secs: f64) -> String {
    let total = TOTAL_NODES.load(Ordering::Relaxed);
    format!("{:.1}M nodes/s, GC pause 0.0s, gen2 0, alloc 0.0 GB", total as f64 / elapsed_secs / 1e6)
}

fn read_text(s: &str) -> String {
    if Path::new(s).exists() { fs::read_to_string(s).unwrap_or_else(|_| s.to_string()) } else { s.to_string() }
}

/// A weights spec (name=value pairs or a file) over the defaults.
fn parse_weights(s: &str) -> Weights {
    Weights::parse(&read_text(s)).unwrap_or_else(|e| panic!("{e}"))
}

fn searcher_bot(
    geo: Arc<Geometry>,
    max_snakes: usize,
    config: SearchConfig,
    limits: impl Fn() -> Limits + 'static,
) -> Bot {
    let mut sr = Searcher::new(geo, max_snakes, config);
    Box::new(move |b: &Board, s: usize| count(sr.search(b, s, limits())))
}

fn make_bot_w(geo: Arc<Geometry>, max_snakes: usize, spec: &str, w: Weights) -> Bot {
    let cfg = SearchConfig::make(w);
    let parts: Vec<&str> = spec.split(':').collect();
    let nodes = |n: i64| move || Limits::nodes(n);
    match parts.as_slice() {
        ["base"] => {
            let mut p = Policy::create(geo, max_snakes);
            Box::new(move |b: &Board, s: usize| p.decide(b, s))
        }
        ["search", ms] => {
            let ms: f64 = ms.parse().unwrap();
            searcher_bot(geo, max_snakes, cfg, move || Limits::for_ms(ms))
        }
        ["nodes", n] => {
            let n: i64 = n.parse().unwrap();
            searcher_bot(geo, max_snakes, cfg, nodes(n))
        }
        ["hint", n] => {
            let n: i64 = n.parse().unwrap();
            searcher_bot(geo, max_snakes, SearchConfig { use_scores: false, ..cfg }, nodes(n))
        }
        ["legacy", n] => {
            let n: i64 = n.parse().unwrap();
            searcher_bot(geo, max_snakes, SearchConfig { sound_proofs: false, ..cfg }, nodes(n))
        }
        ["plain", n] => {
            let n: i64 = n.parse().unwrap();
            searcher_bot(geo, max_snakes, SearchConfig { ordering: false, ..cfg }, nodes(n))
        }
        ["relaxnear", n] => {
            let n: i64 = n.parse().unwrap();
            searcher_bot(geo, max_snakes, SearchConfig { relax_near: true, ..cfg }, nodes(n))
        }
        ["pre076", n] => {
            let n: i64 = n.parse().unwrap();
            searcher_bot(geo, max_snakes, SearchConfig { refutation: false, pvs: false, ..cfg }, nodes(n))
        }
        ["guard", n, g] => {
            let n: i64 = n.parse().unwrap();
            let g: f64 = g.parse().unwrap();
            searcher_bot(geo, max_snakes, SearchConfig { timeout_guard: g, ..cfg }, nodes(n))
        }
        ["guard078", n] => {
            let n: i64 = n.parse().unwrap();
            searcher_bot(geo, max_snakes, SearchConfig { guard_proven: true, ..cfg }, nodes(n))
        }
        ["ponder", n, p] => {
            let n: i64 = n.parse().unwrap();
            let p: i64 = p.parse().unwrap();
            let mut sr = Searcher::new(geo, max_snakes, cfg);
            Box::new(move |b: &Board, s: usize| {
                let m = count(sr.search(b, s, Limits::nodes(n)));
                count(sr.search(b, s, Limits::nodes(p)));
                m
            })
        }
        ["smp", ms, t, div] => {
            let ms: f64 = ms.parse().unwrap();
            let t: usize = t.parse().unwrap();
            let div: i32 = div.parse().unwrap();
            let mut ps = ParallelSearcher::new(geo, max_snakes, SearchConfig { diversity: div, ..cfg }, t);
            Box::new(move |b: &Board, s: usize| count(ps.search(b, s, Limits::for_ms(ms), t - 1)))
        }
        _ => panic!("unknown bot {spec}"),
    }
}

/// `@...` overrides single weights on top of the mode's shipped ones.
fn make_bot(geo: Arc<Geometry>, max_snakes: usize, spec: &str) -> Bot {
    let basis = Weights::for_snakes(max_snakes);
    match spec.find('@') {
        None => make_bot_w(geo, max_snakes, spec, basis),
        Some(i) => make_bot_w(
            geo,
            max_snakes,
            &spec[..i],
            Weights::parse_over(basis, &read_text(&spec[i + 1..])).unwrap_or_else(|e| panic!("{e}")),
        ),
    }
}

/// .NET Random(int seed) compatible generator.
struct Rand {
    seed_array: [i32; 56],
    inext: i32,
    inextp: i32,
}

impl Rand {
    fn new(seed: i32) -> Self {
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
        Rand { seed_array, inext: 0, inextp: 21 }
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
    fn next(&mut self) -> i32 {
        self.internal_sample()
    }
    fn next_usize(&mut self, n: usize) -> usize {
        let n = n as i32;
        let mut result = (self.next_double() * n as f64) as usize;
        if result >= n as usize {
            result = n as usize - 1;
        }
        result
    }
    fn next_double(&mut self) -> f64 {
        self.internal_sample() as f64 * (1.0 / i32::MAX as f64)
    }
}

fn shuffle<T>(rng: &mut Rand, a: &mut [T]) {
    if a.is_empty() {
        return;
    }
    let mut i = a.len() as i32 - 1;
    while i >= 1 {
        let j = rng.next_usize((i + 1) as usize);
        a.swap(i as usize, j);
        i -= 1;
    }
}

static GEO11: LazyLock<Arc<Geometry>> = LazyLock::new(|| Arc::new(Geometry::new(11, 11)));

fn geo11() -> Arc<Geometry> {
    GEO11.clone()
}

/// Official PlaceSnakesFixed + PlaceFoodFixed for an 11x11 board.
fn setup(rng: &mut Rand, n: usize) -> Board {
    let geo = geo11();
    let mut b = Board::new(geo.clone(), n);
    let (mn, md, mx) = (1, 5, 9);
    let mut corners = [(mn, mn), (mn, mx), (mx, mn), (mx, mx)];
    let mut cardinals = [(mn, md), (md, mn), (md, mx), (mx, md)];
    shuffle(rng, &mut corners);
    shuffle(rng, &mut cardinals);
    let mut starts = [(0i32, 0i32); 8];
    if rng.next_usize(2) == 0 {
        starts[..4].copy_from_slice(&corners);
        starts[4..].copy_from_slice(&cardinals);
    } else {
        starts[..4].copy_from_slice(&cardinals);
        starts[4..].copy_from_slice(&corners);
    }

    for &(x, y) in starts.iter().take(n) {
        let c = geo.cell(x, y);
        b.add_snake(100, &[c, c, c]);
    }

    let (cx, cy) = (5, 5);
    for &(hx, hy) in starts.iter().take(n) {
        let mut options = [(0i32, 0i32); 4];
        let mut n_options = 0;
        for (px, py) in [(hx - 1, hy - 1), (hx - 1, hy + 1), (hx + 1, hy - 1), (hx + 1, hy + 1)] {
            if (px, py) != (cx, cy)
                && !b.is_food(geo.cell(px, py))
                && ((px < hx && hx < cx) || (cx < hx && hx < px) || (py < hy && hy < cy) || (cy < hy && hy < py))
                && !((px == 0 || px == 10) && (py == 0 || py == 10))
            {
                options[n_options] = (px, py);
                n_options += 1;
            }
        }
        if n_options > 0 {
            let p = options[rng.next_usize(n_options)];
            b.set_food(geo.cell(p.0, p.1), true);
        }
    }
    b.set_food(geo.cell(cx, cy), true);
    b
}

/// Reusable scratch buffers for [`spawn_food`].
struct SpawnScratch {
    blocked: Vec<u8>,
    free: Vec<i32>,
}

impl SpawnScratch {
    fn new(cells: usize) -> Self {
        SpawnScratch { blocked: vec![0; cells], free: Vec::with_capacity(cells) }
    }
}

/// Standard map food: top up to minimumFood=1, else spawn one with foodSpawnChance=15.
fn spawn_food(b: &mut Board, rng: &mut Rand, scratch: &mut SpawnScratch) {
    let geo = b.geometry().clone();
    let cells = geo.cells();
    let mut n_food = 0;
    for c in 0..cells as i32 {
        if b.is_food(c) {
            n_food += 1;
        }
    }
    if n_food < 1 || (100 - rng.next_usize(100) as i32) < 15 {
        scratch.blocked.fill(0);
        for s in 0..b.num_snakes() {
            if b.alive(s) {
                for d in Dir::ALL {
                    let nb = geo.neighbor(b.head(s), d);
                    if nb >= 0 {
                        scratch.blocked[nb as usize] = 1;
                    }
                }
            }
        }
        scratch.free.clear();
        for c in 0..cells as i32 {
            if b.occupancy(c) == 0 && !b.is_food(c) && scratch.blocked[c as usize] == 0 {
                scratch.free.push(c);
            }
        }
        if !scratch.free.is_empty() {
            let c = scratch.free[rng.next_usize(scratch.free.len())];
            b.set_food(c, true);
        }
    }
}

/// The direction snake s last moved (Up before its first move), which the engine repeats on a timeout.
fn heading(b: &Board, s: usize) -> Dir {
    let neck = b.body(s, 1);
    let head = b.head(s);
    Dir::ALL.into_iter().find(|&d| neck != head && b.geometry().neighbor(neck, d) == head).unwrap_or(Dir::Up)
}

/// Plays one game; returns the winning seat (-1 = draw) and the number of turns.
fn play_bots(bots: &mut [Bot], seed: i32) -> (i32, i32) {
    let mut rng = Rand::new(seed);
    let mut lost = Rand::new(seed.wrapping_add(7919));
    let n = bots.len();
    let mut b = setup(&mut rng, n);
    let mut moves = vec![Dir::Up; n];
    let mut scratch = SpawnScratch::new(geo11().cells());
    let timeout = timeout_rate();

    while b.alive_count() > 1 && b.turn() < 1000 {
        for s in 0..n {
            if b.alive(s) {
                moves[s] = (bots[s])(&b, s);
                if timeout > 0.0 && lost.next_double() < timeout {
                    moves[s] = heading(&b, s);
                }
            }
        }
        b.step(&moves);
        spawn_food(&mut b, &mut rng, &mut scratch);
    }

    let mut winner = -1;
    if b.alive_count() == 1 {
        for s in 0..n {
            if b.alive(s) {
                winner = s as i32;
            }
        }
    }
    (winner, b.turn())
}

fn opt(argv: &[String], name: &str, dflt: &str) -> String {
    if let Some(i) = argv.iter().position(|a| a == name)
        && i + 1 < argv.len()
    {
        return argv[i + 1].clone();
    }
    dflt.to_string()
}

fn elo_to_score(e: f64) -> f64 {
    1.0 / (1.0 + 10f64.powf(-e / 400.0))
}

fn score_to_elo(s: f64) -> f64 {
    -400.0 * (1.0 / s.clamp(1e-6, 1.0 - 1e-6) - 1.0).log10()
}

/// Results of seat-swapped game pairs (pentanomial model).
#[derive(Clone, Default)]
struct PairStats {
    counts: [i32; 5],
}

impl PairStats {
    fn add(&mut self, half_points: usize) {
        self.counts[half_points] += 1;
    }
    fn pairs(&self) -> i32 {
        self.counts.iter().sum()
    }
    fn mean_var(&self) -> (f64, f64) {
        let c = |k: usize| self.counts[k] as f64 + 0.5;
        let n: f64 = (0..5).map(c).sum();
        let mean = (0..5).map(|k| c(k) * k as f64 / 4.0).sum::<f64>() / n;
        let var = (0..5).map(|k| c(k) * (k as f64 / 4.0 - mean).powi(2)).sum::<f64>() / n;
        (mean, var)
    }
    fn llr(&self, elo0: f64, elo1: f64) -> f64 {
        if self.pairs() < 2 {
            0.0
        } else {
            let (mean, var) = self.mean_var();
            let s0 = elo_to_score(elo0);
            let s1 = elo_to_score(elo1);
            self.pairs() as f64 * (s1 - s0) * (2.0 * mean - s0 - s1) / (2.0 * var)
        }
    }
    fn elo(&self) -> (f64, f64, f64) {
        let (mean, var) = self.mean_var();
        let se = (var / self.pairs() as f64).sqrt();
        (score_to_elo(mean), score_to_elo(mean - 1.96 * se), score_to_elo(mean + 1.96 * se))
    }
}

struct MatchState {
    stats: PairStats,
    results: Vec<i32>,
    wins_a: i32,
    wins_b: i32,
    draws: i32,
    turns: i64,
    played: i32,
    verdict: String,
    last_report: f64,
}

fn line(state: &MatchState, elo0: f64, elo1: f64, lower: f64, upper: f64, elapsed: f64) -> String {
    let (elo, lo, hi) = state.stats.elo();
    let counts = state.stats.counts.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("; ");
    format!(
        "{} pairs ({} games run), A {} / B {} / draw {}, elo {:+.0} [{:+.0}, {:+.0}], LLR {:.2} ({:.2}, {:.2}), pairs [|{}|], {:.0}s",
        state.stats.pairs(),
        state.played,
        state.wins_a,
        state.wins_b,
        state.draws,
        elo,
        lo,
        hi,
        state.stats.llr(elo0, elo1),
        lower,
        upper,
        counts,
        elapsed
    )
}

fn run_match(argv: &[String]) -> i32 {
    let a = argv[1].clone();
    let b_spec = argv[2].clone();
    let mode = opt(argv, "--mode", "duel");
    let fixed_n = argv.iter().any(|x| x == "--fixed");
    let games_default = if fixed_n { "100" } else { "2000" };
    let games = ((opt(argv, "--games", games_default).parse::<i32>().unwrap()) + 1) / 2 * 2;
    let par = opt(argv, "--par", &std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).to_string())
        .parse::<usize>()
        .unwrap();
    let seed0 = opt(argv, "--seed", "1").parse::<i32>().unwrap();
    let bounds = opt(argv, "--sprt", "0,20").split(',').map(|x| x.parse::<f64>().unwrap()).collect::<Vec<_>>();
    set_timeout_rate(opt(argv, "--timeout", "0").parse::<f64>().unwrap());
    let (elo0, elo1) = (bounds[0], bounds[1]);
    let lower = (0.05f64 / 0.95).ln();
    let upper = (0.95f64 / 0.05).ln();
    let stats = Mutex::new(MatchState {
        stats: PairStats::default(),
        results: vec![-1; games as usize],
        wins_a: 0,
        wins_b: 0,
        draws: 0,
        turns: 0,
        played: 0,
        verdict: String::new(),
        last_report: 0.0,
    });
    let stop = AtomicBool::new(false);
    let next = AtomicI64::new(-1);
    let sw = Instant::now();
    let seats_n = if mode == "duel" { 2 } else { 4 };
    let a_str = a.as_str();
    let b_str = b_spec.as_str();

    std::thread::scope(|scope| {
        for _ in 0..par {
            let stats = &stats;
            let stop = &stop;
            let next = &next;
            let sw = &sw;
            scope.spawn(move || {
                loop {
                    let g = next.fetch_add(1, Ordering::SeqCst) + 1;
                    if g >= games as i64 || stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let flip = g % 2 == 1;
                    let mut bots: Vec<Bot> = (0..seats_n)
                        .map(|i| {
                            let is_a_seat = (i % 2 == 0) != flip;
                            make_bot(geo11(), seats_n, if is_a_seat { a_str } else { b_str })
                        })
                        .collect();
                    let (w, t) = play_bots(&mut bots, seed0.wrapping_mul(100_003).wrapping_add((g / 2) as i32));
                    let r = if w < 0 || a_str == b_str {
                        1
                    } else if ((w as usize).is_multiple_of(2)) != flip {
                        2
                    } else {
                        0
                    };
                    let mut state = stats.lock().unwrap();
                    state.turns += t as i64;
                    state.played += 1;
                    state.results[g as usize] = r;
                    if r == 2 {
                        state.wins_a += 1;
                    } else if r == 0 {
                        state.wins_b += 1;
                    } else {
                        state.draws += 1;
                    }
                    let other = state.results[(g ^ 1) as usize];
                    if other >= 0 && !stop.load(Ordering::Relaxed) {
                        state.stats.add((r + other) as usize);
                        let llr = state.stats.llr(elo0, elo1);
                        if !fixed_n && state.stats.pairs() >= 10 && (llr <= lower || llr >= upper) {
                            state.verdict = if llr >= upper {
                                format!("H1 accepted (A >= {elo1:+.0} elo)")
                            } else {
                                format!("H0 accepted (A <= {elo0:+.0} elo)")
                            };
                            stop.store(true, Ordering::Relaxed);
                        }
                        let elapsed = sw.elapsed().as_secs_f64();
                        if elapsed - state.last_report > 30.0 {
                            state.last_report = elapsed;
                            eprintln!("  .. {}", line(&state, elo0, elo1, lower, upper, elapsed));
                        }
                    }
                }
            });
        }
    });

    let mut state = stats.lock().unwrap();
    if state.verdict.is_empty() {
        state.verdict = if fixed_n { "fixed".to_string() } else { "inconclusive (hit --games)".to_string() };
    }
    let elapsed = sw.elapsed().as_secs_f64();
    println!("{} vs {} ({}): {}", a, b_spec, mode, state.verdict);
    println!(
        "  {}, avg {:.0} turns",
        line(&state, elo0, elo1, lower, upper, elapsed),
        state.turns as f64 / state.played.max(1) as f64
    );
    println!("  arena: {}", stats_line(elapsed));
    0
}

/// SPSA (as in chess engine tuning).
fn run_tune(argv: &[String]) -> i32 {
    let mode = opt(argv, "--mode", "duel");
    let nodes = opt(argv, "--nodes", "3000");
    let iters = opt(argv, "--iters", "200").parse::<i32>().unwrap();
    let batch = opt(argv, "--batch", "64").parse::<usize>().unwrap();
    let par = opt(argv, "--par", &std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).to_string())
        .parse::<usize>()
        .unwrap();
    let out = opt(argv, "--out", &format!("weights-{mode}.txt"));

    let from = opt(argv, "--from", "");
    let mut theta = if from.is_empty() { Weights::defaults() } else { parse_weights(&from) }.to_array().to_vec();

    let k = theta.len();
    let c: Vec<f64> = theta.iter().map(|&x| (0.15 * x.abs()).max(0.5)).collect();
    let lo = vec![0.0; k];
    let hi: Vec<f64> = theta.iter().map(|&x| (4.0 * x).max(10.0)).collect();
    let lr = opt(argv, "--lr", "0.4").parse::<f64>().unwrap();
    let mut rng_master = Rand::new(opt(argv, "--seed", "7").parse::<i32>().unwrap());
    let sw = Instant::now();

    println!(
        "tuning {} at nodes:{}, {} iters x {} pairs; start {}",
        mode,
        nodes,
        iters,
        batch,
        Weights::of_array(&theta).format()
    );

    for it in 1..=iters {
        let deltas: Vec<Vec<f64>> = (0..batch)
            .map(|_| (0..k).map(|_| if rng_master.next_usize(2) == 0 { -1.0 } else { 1.0 }).collect())
            .collect();
        let seeds: Vec<i32> = (0..batch).map(|_| rng_master.next()).collect();
        let results = Mutex::new(vec![0.0f64; batch]);
        let jobs = batch * 2;
        let next_job = AtomicUsize::new(0);
        let spec = format!("nodes:{nodes}");

        std::thread::scope(|scope| {
            for _ in 0..par {
                let results = &results;
                let next_job = &next_job;
                let snapshot = theta.as_slice();
                let deltas = deltas.as_slice();
                let seeds = seeds.as_slice();
                let mode = mode.as_str();
                let c = c.as_slice();
                let lo = lo.as_slice();
                let hi = hi.as_slice();
                let spec = spec.as_str();
                scope.spawn(move || {
                    loop {
                        let j = next_job.fetch_add(1, Ordering::SeqCst);
                        if j >= jobs {
                            break;
                        }
                        let i = j / 2;
                        let flip = j % 2 == 1;
                        let mut plus_arr = [0.0f64; Weights::NAMES.len()];
                        let mut minus_arr = [0.0f64; Weights::NAMES.len()];
                        for p in 0..k {
                            let delta = c[p] * deltas[i][p];
                            plus_arr[p] = (snapshot[p] + delta).clamp(lo[p], hi[p]);
                            minus_arr[p] = (snapshot[p] - delta).clamp(lo[p], hi[p]);
                        }
                        let plus = Weights::of_array(&plus_arr[..k]);
                        let minus = Weights::of_array(&minus_arr[..k]);
                        let seat_count = if mode == "duel" { 2 } else { 4 };
                        let mut seat_weights = [plus; 4];
                        if flip {
                            seat_weights[0] = minus;
                            seat_weights[1] = plus;
                        } else {
                            seat_weights[0] = plus;
                            seat_weights[1] = minus;
                        }
                        if seat_count == 4 {
                            seat_weights[2] = seat_weights[0];
                            seat_weights[3] = seat_weights[1];
                        }
                        let mut bots: Vec<Bot> = seat_weights[..seat_count]
                            .iter()
                            .map(|w| make_bot_w(geo11(), seat_count, spec, *w))
                            .collect();
                        let (w, _) = play_bots(&mut bots, seeds[i]);
                        let r = if w < 0 {
                            0.0
                        } else if ((w as usize).is_multiple_of(2)) != flip {
                            1.0
                        } else {
                            -1.0
                        };
                        let mut res = results.lock().unwrap();
                        res[i] += r;
                    }
                });
            }
        });

        let results = results.lock().unwrap();
        let a = lr / (1.0 + it as f64 / 50.0).powf(0.602);
        for p in 0..k {
            let mut g = 0.0;
            for i in 0..batch {
                g += results[i] * deltas[i][p];
            }
            theta[p] = (theta[p] + a * c[p] * g / batch as f64 * 2.0).clamp(lo[p], hi[p]);
        }
        let decisive: f64 = results.iter().map(|x| x.abs()).sum();
        let text = Weights::of_array(&theta).format().replace(',', "\n") + "\n";
        fs::write(&out, text).unwrap();
        if it % 5 == 0 || it == iters {
            println!(
                "[{:4} {:5.0}s] decisive {:.0}%  {}",
                it,
                sw.elapsed().as_secs_f64(),
                100.0 * decisive / (2 * batch) as f64,
                Weights::of_array(&theta).format()
            );
        }
    }
    0
}

/// Diagnostic: along real games, nodes needed to complete depth d with fresh vs warm table.
fn run_reuse(argv: &[String]) -> i32 {
    let mode = opt(argv, "--mode", "duel");
    let d = opt(argv, "--depth", "7").parse::<usize>().unwrap();
    let ponder = argv.iter().any(|x| x == "--ponder");
    let n = if mode == "duel" { 2 } else { 4 };
    let cfg = SearchConfig::make(Weights::for_snakes(n));
    let mut fresh = 0i64;
    let mut warm = 0i64;
    let mut turns = 0i32;

    for g in 1..=6 {
        let mut rng = Rand::new(g);
        let mut b = setup(&mut rng, n);
        let mut persistent = Searcher::new(geo11(), n, cfg);
        let mut mv = vec![Dir::Up; n];
        let mut bots: Vec<Bot> = (0..n).map(|_| make_bot_w(geo11(), n, "nodes:20000", cfg.weights)).collect();
        let mut scratch = SpawnScratch::new(geo11().cells());

        while b.alive_count() > 1 && b.turn() < 300 && b.alive(0) {
            let mut fresh_s = Searcher::new(geo11(), n, cfg);
            let rf = fresh_s.search(&b, 0, Limits::depth(d));
            let rp = persistent.search(&b, 0, Limits::depth(d));
            if b.turn() > 0 && rf.depth == d {
                fresh += rf.nodes;
                warm += rp.nodes;
                turns += 1;
            }
            if ponder {
                persistent.search(&b, 0, Limits::depth(d + 1));
            }
            mv[0] = rf.move_dir;
            for s in 1..n {
                if b.alive(s) {
                    mv[s] = (bots[s])(&b, s);
                }
            }
            b.step(&mv);
            spawn_food(&mut b, &mut rng, &mut scratch);
        }
    }
    println!(
        "{} depth {} ponder={}: {} turns, fresh {} nodes, warm {} nodes ({:.2}x fewer)",
        mode,
        d,
        ponder,
        turns,
        fresh,
        warm,
        fresh as f64 / warm as f64
    );
    0
}

/// Diagnostic: average completed depth per turn at a node budget.
fn run_depth(argv: &[String]) -> i32 {
    let mode = opt(argv, "--mode", "duel");
    let nodes = opt(argv, "--nodes", "30000").parse::<i64>().unwrap();
    let p = opt(argv, "--ponder", "18000").parse::<i64>().unwrap();
    let n = if mode == "duel" { 2 } else { 4 };
    let cfg = SearchConfig::make(Weights::for_snakes(n));
    let mut sum = [0i64; 3];
    let mut turns = 0i32;

    for g in 1..=8 {
        let mut rng = Rand::new(100 + g);
        let mut b = setup(&mut rng, n);
        let mut persistent = Searcher::new(geo11(), n, cfg);
        let mut ponder = Searcher::new(geo11(), n, cfg);
        let mut mv = vec![Dir::Up; n];
        let spec = format!("nodes:{nodes}");
        let mut bots: Vec<Bot> = (0..n).map(|_| make_bot_w(geo11(), n, &spec, cfg.weights)).collect();
        let mut scratch = SpawnScratch::new(geo11().cells());

        while b.alive_count() > 1 && b.turn() < 300 && b.alive(0) {
            let fresh = Searcher::new(geo11(), n, cfg).search(&b, 0, Limits::nodes(nodes));
            let r = [fresh, persistent.search(&b, 0, Limits::nodes(nodes)), ponder.search(&b, 0, Limits::nodes(nodes))];
            for i in 0..3 {
                sum[i] += r[i].depth as i64;
            }
            turns += 1;
            ponder.search(&b, 0, Limits::nodes(p));
            mv[0] = r[1].move_dir;
            for s in 1..n {
                if b.alive(s) {
                    mv[s] = (bots[s])(&b, s);
                }
            }
            b.step(&mv);
            spawn_food(&mut b, &mut rng, &mut scratch);
        }
    }
    let avg = |i: usize| sum[i] as f64 / turns as f64;
    println!(
        "{} nodes={} ponder={}, {} turns: avg depth fresh {:.2}, persistent {:.2}, +ponder {:.2}",
        mode,
        nodes,
        p,
        turns,
        avg(0),
        avg(1),
        avg(2)
    );
    0
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = match argv.first().map(|s| s.as_str()) {
        None => {
            eprintln!("usage: Arena match <botA> <botB> ... | Arena tune ...");
            2
        }
        Some("match") => run_match(&argv),
        Some("tune") => run_tune(&argv),
        Some("reuse") => run_reuse(&argv),
        Some("depth") => run_depth(&argv),
        Some("probe") => {
            probe::run(&argv);
            0
        }
        Some("texel") => {
            texel::run(&argv);
            0
        }
        Some("features") => {
            texel::dump(&argv);
            0
        }
        Some(_) => {
            let mut a = vec!["match".to_string()];
            a.extend(argv);
            run_match(&a)
        }
    };
    std::process::exit(code);
}
