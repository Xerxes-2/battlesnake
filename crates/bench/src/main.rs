/// Engine throughput benchmark.
use std::time::Instant;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};
use snake_engine::*;

#[derive(Parser)]
#[command(name = "snake-bench", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<BenchCommand>,
}

#[derive(Subcommand)]
enum BenchCommand {
    /// Behaviour fingerprint
    Fingerprint,
    /// Lazy SMP benchmark [ms]
    Smp { ms: Option<f64> },
    /// Move-ordering node counts
    Order,
    /// Fixed-time search benchmark [short|long]
    Search {
        #[arg(default_value = "short")]
        mode: String,
    },
}

fn geo() -> std::sync::Arc<Geometry> {
    static G: std::sync::LazyLock<std::sync::Arc<Geometry>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(Geometry::new(11, 11)));
    G.clone()
}

/// Standard 4-player opening.
fn start() -> Board {
    let g = geo();
    let mut b = Board::new(g.clone(), 4);
    for (x, y) in [(1, 1), (9, 9), (1, 9), (9, 1)] {
        let c = g.cell(x, y);
        b.add_snake(100, &[c, c, c]);
    }
    for (x, y) in [(5, 5), (2, 0), (8, 10), (0, 8), (10, 2)] {
        b.set_food(g.cell(x, y), true);
    }
    b
}

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        XorShift(seed)
    }

    fn next(&mut self) -> u64 {
        let mut r = self.0;
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        self.0 = r;
        r
    }
}

/// Random but not blatantly suicidal moves, plus random food spawns.
fn random_moves(b: &mut Board, moves: &mut [Dir], rng: &mut XorShift) {
    let g = b.geometry().clone();
    for (s, mv) in moves.iter_mut().enumerate().take(b.num_snakes()) {
        if b.alive(s) {
            let h = b.head(s);
            let neck = b.body(s, 1);
            let mut d = Dir::from_index((rng.next() % 4) as usize);
            let mut tries = 0;
            while tries < 4 {
                let nb = g.neighbor(h, d);
                if nb < 0 || nb == neck {
                    d = Dir::from_index((d.index() + 1) % 4);
                    tries += 1;
                } else {
                    break;
                }
            }
            *mv = d;
        }
    }
    if rng.next() % 100 < 15 {
        let c = (rng.next() % g.cells() as u64) as i32;
        if b.occupancy(c) == 0 {
            b.set_food(c, true);
        }
    }
}

/// Collect a few mid-game positions (turn >= 20 with at least 2 snakes alive).
fn sample_positions(count: usize) -> Vec<Board> {
    let init = start();
    let mut b = Board::new(geo(), 4);
    let mut moves = vec![Dir::Up; 4];
    let mut rng = XorShift::new(0x9E3779B97F4A7C15);
    let mut res = Vec::new();
    while res.len() < count {
        b.copy_from(&init);
        while b.alive_count() >= 2 && b.turn() < 60 {
            random_moves(&mut b, &mut moves, &mut rng);
            b.step(&moves);
            if b.turn() >= 20 && b.turn() % 10 == 0 && b.alive_count() >= 2 && res.len() < count {
                res.push(b.clone_board());
            }
        }
    }
    res
}

fn measure(name: &str, seconds: f64, mut work: impl FnMut() -> i64) {
    let w = Instant::now();
    while w.elapsed().as_secs_f64() < 1.5 {
        work();
    }
    let rounds = 5;
    let mut rates = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let sw = Instant::now();
        let mut ops = 0i64;
        while sw.elapsed().as_secs_f64() < seconds {
            ops += work();
        }
        rates.push(ops as f64 / sw.elapsed().as_secs_f64());
    }
    rates.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("{:<28} median {:12.0} /s   (min {:.0}, max {:.0})", name, rates[rounds / 2], rates[0], rates[rounds - 1]);
}

/// Fixed-time search on mid-game positions: nodes/s and the average completed depth.
fn search_bench(positions: &[Board], ms: f64, rounds: usize) {
    let mut sr = Searcher::new(geo(), 4, SearchConfig::make(Weights::standard()));
    let mut nodes = 0i64;
    let mut depth = 0i64;
    let mut n = 0i64;
    let sw = Instant::now();
    for _ in 0..rounds {
        for p in positions {
            let me = (0..p.num_snakes()).find(|&s| p.alive(s)).unwrap();
            sr.clear();
            let r = sr.search(p, me, Limits::for_ms(ms));
            nodes += r.nodes;
            depth += r.depth as i64;
            n += 1;
        }
    }
    println!(
        "{:<28} {:12.0} nodes/s   avg depth {:.2} over {} searches",
        format!("search {}ms", ms),
        nodes as f64 / sw.elapsed().as_secs_f64(),
        depth as f64 / n as f64,
        n
    );
}

/// Mid-game positions with n snakes from semi-random play.
fn mixed_positions(n: usize, count: usize) -> Vec<Board> {
    let g = geo();
    let mut rng = DotNetRandom::new(9);
    let mut res = Vec::new();
    let starts = [(1, 1), (9, 9), (1, 9), (9, 1)];
    while res.len() < count {
        let mut b = Board::new(g.clone(), n);
        for &(x, y) in starts.iter().take(n) {
            let c = g.cell(x, y);
            b.add_snake(100, &[c, c, c]);
        }
        b.set_food(g.cell(5, 5), true);
        let mut moves = vec![Dir::Up; n];
        while b.alive_count() >= 2 && b.turn() < 90 && res.len() < count {
            for (s, mv) in moves.iter_mut().enumerate().take(n) {
                *mv = Dir::from_index(rng.next_usize(4));
                for _ in 0..4 {
                    let nb = g.neighbor(b.head(s), *mv);
                    if nb < 0 || b.occupancy(nb) > 0 {
                        *mv = Dir::from_index(rng.next_usize(4));
                    }
                }
            }
            b.step(&moves);
            if rng.next_usize(100) < 20 {
                b.set_food(rng.next_usize(g.cells()) as i32, true);
            }
            if b.turn() >= 15 && b.turn() % 12 == 0 && b.alive(0) && b.alive_count() >= 2 {
                res.push(b.clone_board());
            }
        }
    }
    res
}

/// Machine-independent: total nodes to complete each depth, plain fixed order vs move ordering.
fn order_bench() {
    for (n, label, depths) in [(2usize, "duel", vec![5usize, 7, 9]), (4, "4 snakes", vec![4, 5, 6])] {
        let ps = mixed_positions(n, 40);
        for d in depths {
            let total = |o: bool, sc: bool| -> i64 {
                ps.iter()
                    .map(|b| {
                        let cfg =
                            SearchConfig { ordering: o, use_scores: sc, ..SearchConfig::make(Weights::standard()) };
                        let mut s = Searcher::new(geo(), n, cfg);
                        s.search(b, 0, Limits::depth(d)).nodes
                    })
                    .sum()
            };
            let a = total(false, false);
            let h = total(true, false);
            let t = total(true, true);
            println!(
                "{:<9} depth {}: plain {:11}  hints {:11} ({:.2}x)  +scores {:11} ({:.2}x)",
                label,
                d,
                a,
                h,
                a as f64 / h as f64,
                t,
                a as f64 / t as f64
            );
        }
    }
}

/// Lazy SMP at a fixed time per position.
fn smp_bench(positions: &[Board], ms: f64, threads: usize) {
    for t in 1..=threads {
        let div = std::env::var("SMP_DIV").ok().and_then(|v| v.parse::<i32>().ok()).unwrap_or(2);
        let mut ps = ParallelSearcher::new(
            geo(),
            4,
            SearchConfig { diversity: div, ..SearchConfig::make(Weights::standard()) },
            t,
        );
        let mut nodes = 0i64;
        let mut depth = 0i64;
        let sw = Instant::now();
        for p in positions {
            ps.clear();
            let me = (0..p.num_snakes()).find(|&s| p.alive(s)).unwrap();
            let r = ps.search(p, me, Limits::for_ms(ms), t - 1);
            nodes += r.nodes;
            depth += r.depth as i64;
        }
        println!(
            "smp {} thread(s) {:4.0}ms   {:10.0} nodes/s   avg depth {:.2}",
            t,
            ms,
            nodes as f64 / sw.elapsed().as_secs_f64(),
            depth as f64 / positions.len() as f64
        );
    }
}

/// Behaviour fingerprint for refactors.
fn fingerprint() -> Result<()> {
    let mut lines = Vec::new();
    for n in [2usize, 4] {
        let ps = mixed_positions(n, 24);
        for (wname, w) in [
            ("std", Weights::standard()),
            ("stdPrev", Weights::standard_prev()),
            ("duel", Weights::duel()),
            ("def", Weights::defaults()),
        ] {
            let mut t = Territory::new(geo(), n);
            for (i, b) in ps.iter().enumerate() {
                for s in 0..n {
                    lines.push(format!("eval {} {} {} {} {:.6}", n, wname, i, s, Eval::evaluate(&w, &mut t, b, s)));
                }
            }
            for cfgname in ["plain", "noScores", "legacy", "noOrder", "fixed4", "persist"] {
                let c = SearchConfig::make(w);
                let (config, limits) = match cfgname {
                    "noScores" => (SearchConfig { use_scores: false, ..c }, Limits::nodes(6000)),
                    "legacy" => (SearchConfig { sound_proofs: false, ..c }, Limits::nodes(6000)),
                    "noOrder" => (SearchConfig { ordering: false, ..c }, Limits::nodes(6000)),
                    "fixed4" => (SearchConfig { exact_depth_only: true, ..c }, Limits::depth(4)),
                    _ => (c, Limits::nodes(6000)),
                };
                let mut persistent = Searcher::new(geo(), n, config);
                for (i, b) in ps.iter().enumerate() {
                    let r = if cfgname == "persist" {
                        persistent.search(b, 0, limits)
                    } else {
                        let mut sr = Searcher::new(geo(), n, config);
                        sr.search(b, 0, limits)
                    };
                    lines.push(format!(
                        "search {} {} {} {} {:?} {} {:.6} {} {}",
                        n, wname, cfgname, i, r.move_dir, r.depth, r.score, r.nodes, r.relaxed
                    ));
                }
                let mut ps1 = ParallelSearcher::new(geo(), n, c, 2);
                for (i, b) in ps.iter().enumerate() {
                    let r = ps1.search(b, 0, Limits::nodes(6000), 0);
                    lines.push(format!(
                        "par0 {} {} {} {} {:?} {} {:.6} {}",
                        n, wname, cfgname, i, r.move_dir, r.depth, r.score, r.nodes
                    ));
                }
            }
        }
        let mut policy = Policy::create(geo(), n);
        for (i, b) in ps.iter().enumerate() {
            lines.push(format!("policy {} {} {:?}", n, i, policy.decide(b, 0)));
        }
    }
    let text = lines.join("\n");
    let hash = Sha256::digest(text.as_bytes());
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(hash.len() * 2);
    for b in hash {
        write!(&mut hex, "{b:02X}").unwrap();
    }
    std::fs::write("/tmp/snake-fingerprint.txt", &text).context("write /tmp/snake-fingerprint.txt")?;
    println!("fingerprint {} lines {}", lines.len(), hex);
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Some(BenchCommand::Fingerprint) => return fingerprint(),
        Some(BenchCommand::Smp { ms }) => {
            let positions = sample_positions(32);
            smp_bench(&positions, 50.0, 2);
            let ms = ms.unwrap_or(250.0);
            let tmax = std::env::var("SMP_T").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(4);
            if tmax == 1 {
                for m in [ms, ms * 2.0, ms * 4.0] {
                    smp_bench(&positions, m, 1);
                }
            } else {
                smp_bench(&positions, ms, tmax);
            }
            return Ok(());
        }
        Some(BenchCommand::Order) => {
            order_bench();
            return Ok(());
        }
        Some(BenchCommand::Search { mode }) => {
            let positions = sample_positions(32);
            search_bench(&positions, 50.0, 1);
            search_bench(&positions, 100.0, if mode == "long" { 10 } else { 2 });
            return Ok(());
        }
        None => {}
    }

    println!(
        "rust {} | {} | {} | cores={}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::ARCH,
        std::env::consts::OS,
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
    );

    let init = start();
    let mut b = Board::new(geo(), 4);
    let mut moves = vec![Dir::Up; 4];
    let mut rng = XorShift::new(0x9E3779B97F4A7C15);
    measure("step (random playout)", 1.0, || {
        b.copy_from(&init);
        let mut n = 0i64;
        while b.alive_count() >= 2 && b.turn() < 200 {
            random_moves(&mut b, &mut moves, &mut rng);
            b.step(&moves);
            n += 1;
        }
        n
    });

    let positions = sample_positions(32);
    let mut an = Territory::new(geo(), 4);
    let mut i = 0usize;
    measure("evaluate (voronoi)", 1.0, || {
        i = (i + 1) % positions.len();
        Eval::evaluate(&Weights::defaults(), &mut an, &positions[i], 0);
        1
    });
    measure("voronoi scalar", 1.0, || {
        i = (i + 1) % positions.len();
        an.voronoi_scalar(&positions[i]);
        1
    });
    measure("voronoi bits", 1.0, || {
        i = (i + 1) % positions.len();
        an.voronoi_bits(&positions[i]);
        1
    });
    let mut policy = Policy::create(geo(), 4);
    measure("decide (1-ply paranoid)", 1.0, || {
        i = (i + 1) % positions.len();
        let p = &positions[i];
        let me = (0..p.num_snakes()).find(|&s| p.alive(s)).unwrap();
        policy.decide(p, me);
        1
    });
    Ok(())
}
