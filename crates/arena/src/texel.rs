//! Texel-style tuning on ladder games and candidate feature dump.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use snake_engine::*;

#[derive(Clone, Copy)]
struct Sample {
    f: Features,
    /// How the snake finished: duel 1/0.5/0; standard the share of the other snakes it outlived.
    label: f32,
    /// Validation split, by game
    valid: bool,
}

fn score(w: &Weights, s: &Sample) -> f64 {
    Eval::combine(w, &s.f)
}

fn xy(geo: &Geometry, a: &[Value], i: usize) -> i32 {
    geo.cell(a[i].as_i64().unwrap() as i32, a[i + 1].as_i64().unwrap() as i32)
}

/// Features of every alive snake in every frame of one saved game.
fn game_samples(players: usize, path: &Path) -> Vec<Sample> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return vec![],
    };
    let r: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    if r.get("n").and_then(|v| v.as_i64()) != Some(players as i64)
        || r.get("w").and_then(|v| v.as_i64()) != Some(11)
        || r.get("h").and_then(|v| v.as_i64()) != Some(11)
        || r.get("ruleset").and_then(|v| v.as_str()) != Some("standard")
    {
        return vec![];
    }
    let geo = Arc::new(Geometry::new(11, 11));
    let mut an = Territory::new(geo.clone(), players);
    let fname = path.file_name().unwrap().to_string_lossy().to_string();
    let valid = i32::from_str_radix(&fname[..2], 16).unwrap() % 5 == 0;
    let mut out = Vec::new();

    for f in r["frames"].as_array().unwrap() {
        let turn = f["t"].as_i64().unwrap() as i32;
        let snakes = f["snakes"].as_array().unwrap();
        let alive = snakes.len();
        if turn >= 3 && alive >= 2 {
            let mut b = Board::new(geo.clone(), players);
            let mut deaths = Vec::with_capacity(alive);
            for s in snakes {
                let body = s["body"].as_array().unwrap();
                let cells: Vec<i32> = (0..body.len()).step_by(2).map(|i| xy(&geo, body, i)).collect();
                b.add_snake(s["hp"].as_i64().unwrap() as i32, &cells);
                deaths.push(s.get("dt").and_then(|d| d.as_i64()).map(|d| d as i32).unwrap_or(i32::MAX));
            }
            let food = f["food"].as_array().unwrap();
            for i in (0..food.len()).step_by(2) {
                b.set_food(xy(&geo, food, i), true);
            }
            b.set_turn(turn);
            an.voronoi(&b);
            let dead_before = (players - alive) as f64;
            for me in 0..alive {
                let mut outlived = dead_before;
                for s in 0..alive {
                    if s != me {
                        if deaths[s] < deaths[me] {
                            outlived += 1.0;
                        } else if deaths[s] == deaths[me] {
                            outlived += 0.5;
                        }
                    }
                }
                out.push(Sample {
                    f: Eval::features(&an, &b, me),
                    label: (outlived / (players - 1) as f64) as f32,
                    valid,
                });
            }
        }
    }
    out
}

fn json_files(dir: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    files.sort();
    files
}

fn load(dir: &str, players: usize) -> Vec<Sample> {
    let files = json_files(dir);
    let n = files.len();
    let parts: Arc<Mutex<Vec<Option<Vec<Sample>>>>> = Arc::new(Mutex::new(vec![None; n]));
    let next = Arc::new(AtomicUsize::new(0));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let files = &files;
            let parts = parts.clone();
            let next = next.clone();
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= files.len() {
                        break;
                    }
                    let v = game_samples(players, &files[i]);
                    parts.lock().unwrap()[i] = Some(v);
                }
            });
        }
    });
    let parts = parts.lock().unwrap();
    let mut games = 0;
    let mut all = Vec::new();
    for p in parts.iter() {
        if let Some(v) = p {
            if !v.is_empty() {
                games += 1;
                all.extend_from_slice(v);
            }
        }
    }
    println!("{} games, {} samples ({} validation)", games, all.len(), all.iter().filter(|s| s.valid).count());
    all
}

/// Mean squared error of sigmoid(eval / k) against the labels.
fn error(samples: &[Sample], valid: bool, w: Weights, k: f64, bias: f64) -> f64 {
    let chunks = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let results: Vec<(f64, i32)> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for c in 0..chunks {
            handles.push(scope.spawn(move || {
                let mut e = 0.0;
                let mut n = 0;
                for i in (c..samples.len()).step_by(chunks) {
                    let s = &samples[i];
                    if s.valid == valid {
                        let p = 1.0 / (1.0 + (-(score(&w, s) + bias) / k).exp());
                        let d = s.label as f64 - p;
                        e += d * d;
                        n += 1;
                    }
                }
                (e, n)
            }));
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let sum_e: f64 = results.iter().map(|x| x.0).sum();
    let sum_n: i32 = results.iter().map(|x| x.1).sum();
    sum_e / sum_n as f64
}

/// Golden-section search for the scale K that best fits the given weights.
fn golden(f: impl Fn(f64) -> f64, mut lo: f64, mut hi: f64) -> f64 {
    for _ in 0..40 {
        let a = lo + (hi - lo) * 0.382;
        let b = lo + (hi - lo) * 0.618;
        if f(a) < f(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    (lo + hi) / 2.0
}

fn fit_k_bias(samples: &[Sample], w: Weights) -> (f64, f64) {
    let mut k = 400.0;
    let mut bias = 0.0;
    for _ in 0..3 {
        k = golden(|k| error(samples, false, w, k, bias), 10.0, 5000.0);
        bias = golden(|b| error(samples, false, w, k, b), -3000.0, 3000.0);
    }
    (k, bias)
}

fn fmt_g4(v: f64) -> String {
    if v == 0.0 {
        return "0".to_string();
    }
    let exp = v.abs().log10().floor() as i32;
    let decimals = (3 - exp).max(0) as usize;
    let s = format!("{:.*}", decimals, v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" { "0".to_string() } else { s.to_string() }
}

fn show(w: &Weights) -> String {
    Weights::NAMES
        .iter()
        .zip(w.to_array().iter())
        .map(|(n, v)| format!("{n}={}", fmt_g4(*v)))
        .collect::<Vec<_>>()
        .join(",")
}

pub fn run(argv: &[String]) {
    let dir = &argv[1];
    let mode = &argv[2];
    let players = if mode == "duel" { 2 } else { 4 };
    let start = if argv.len() > 3 {
        Weights::parse(&argv[3]).unwrap_or_else(|e| panic!("{e}"))
    } else if mode == "duel" {
        Weights::duel()
    } else {
        Weights::standard()
    };
    let samples = load(dir, players);
    let (k, bias0) = fit_k_bias(&samples, start);
    let mean = samples.iter().map(|s| s.label as f64).sum::<f64>() / samples.len() as f64;
    let const_err = |valid: bool| -> f64 {
        let v: Vec<_> = samples.iter().filter(|s| s.valid == valid).collect();
        v.iter().map(|s| (s.label as f64 - mean).powi(2)).sum::<f64>() / v.len() as f64
    };
    println!(
        "K = {:.1} bias {:.1}  train {:.6}  valid {:.6}  (always predicting the mean {:.3}: train {:.6} valid {:.6})",
        k,
        bias0,
        error(&samples, false, start, k, bias0),
        error(&samples, true, start, k, bias0),
        mean,
        const_err(false),
        const_err(true)
    );

    let mut v = start.to_array().to_vec();
    let mut bias = bias0;
    let mut best = error(&samples, false, start, k, bias);
    let mut step = 0.2;
    while step > 0.005 {
        let mut improved = true;
        while improved {
            improved = false;
            for i in 0..v.len() {
                for dir in [1.0 + step, 1.0 / (1.0 + step)] {
                    let old = v[i];
                    v[i] = old * dir;
                    let e = error(&samples, false, Weights::of_array(&v), k, bias);
                    if e < best - 1e-9 {
                        best = e;
                        improved = true;
                    } else {
                        v[i] = old;
                    }
                }
            }
            for d in [step * k, -step * k] {
                let e = error(&samples, false, Weights::of_array(&v), k, bias + d);
                if e < best - 1e-9 {
                    best = e;
                    bias += d;
                    improved = true;
                }
            }
        }
        println!(
            "step {:.3}  train {:.6}  valid {:.6}",
            step,
            best,
            error(&samples, true, Weights::of_array(&v), k, bias)
        );
        step /= 2.0;
    }
    println!("bias {:.1}", bias);
    println!("result: {}", show(&Weights::of_array(&v)));
}

// ---------------------------------------------------------------------------------------------------------------
// Feature screening: dump candidate features for every alive snake in every frame.

const COLUMNS: [&str; 30] = [
    "valid",
    "players",
    "place",
    "die10",
    "die5",
    "turn",
    "me",
    "area",
    "oppArea",
    "len",
    "oppLen",
    "others",
    "hp",
    "nf",
    "eval",
    "deg",
    "solo",
    "frontier",
    "near3",
    "headThreat",
    "oppHeadDist",
    "tailDist",
    "wallDist",
    "contested",
    "minArea2",
    "soloMinusArea",
    "foodMine",
    "foodSafe",
    "nfMargin",
    "nfGap",
];

/// Flood fill from src ignoring the other snakes' heads (bodies still vacate in time); returns cells reached including src.
fn flood(geo: &Geometry, vac: &[i32], src: i32, d: &mut [i32], q: &mut [i32]) -> i32 {
    d.fill(-1);
    d[src as usize] = 0;
    q[0] = src;
    let mut qh = 0usize;
    let mut qt = 1usize;
    while qh < qt {
        let c = q[qh];
        qh += 1;
        for i in 0..4 {
            let nb = geo.neighbor(c, Dir::from_index(i));
            if nb >= 0 && d[nb as usize] < 0 && d[c as usize] + 1 >= vac[nb as usize] {
                d[nb as usize] = d[c as usize] + 1;
                q[qt] = nb;
                qt += 1;
            }
        }
    }
    qt as i32
}

fn dump_game(players: usize, path: &Path) -> Vec<[f32; 30]> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return vec![],
    };
    let r: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    if r.get("n").and_then(|v| v.as_i64()) != Some(players as i64)
        || r.get("w").and_then(|v| v.as_i64()) != Some(11)
        || r.get("h").and_then(|v| v.as_i64()) != Some(11)
        || r.get("ruleset").and_then(|v| v.as_str()) != Some("standard")
    {
        return vec![];
    }
    let geo = Arc::new(Geometry::new(11, 11));
    let w = Weights::for_snakes(players);
    let mut an = Territory::new(geo.clone(), players);
    let fname = path.file_name().unwrap().to_string_lossy().to_string();
    let valid = if i32::from_str_radix(&fname[..2], 16).unwrap() % 5 == 0 { 1.0f32 } else { 0.0f32 };
    let cells = geo.cells();
    let mut vac = vec![0i32; cells];
    let mut q = vec![0i32; cells];
    let mut fd: Vec<Vec<i32>> = (0..players).map(|_| vec![0i32; cells]).collect();
    let mut reach = vec![0i32; players];
    let mut out = Vec::new();

    for f in r["frames"].as_array().unwrap() {
        let turn = f["t"].as_i64().unwrap() as i32;
        let snakes = f["snakes"].as_array().unwrap();
        let alive = snakes.len();
        if turn >= 3 && alive >= 2 {
            let mut b = Board::new(geo.clone(), players);
            let mut deaths = Vec::with_capacity(alive);
            let mut mine = Vec::with_capacity(alive);
            for s in snakes {
                let body = s["body"].as_array().unwrap();
                let cells_v: Vec<i32> = (0..body.len()).step_by(2).map(|i| xy(&geo, body, i)).collect();
                b.add_snake(s["hp"].as_i64().unwrap() as i32, &cells_v);
                deaths.push(s.get("dt").and_then(|d| d.as_i64()).map(|d| d as i32).unwrap_or(i32::MAX));
                mine.push(s["a"].as_str() == Some("Xerxes-2"));
            }
            let food = f["food"].as_array().unwrap();
            for i in (0..food.len()).step_by(2) {
                b.set_food(xy(&geo, food, i), true);
            }
            b.set_turn(turn);
            an.voronoi_scalar(&b);

            vac.fill(0);
            for s in 0..alive {
                let len = b.length(s) as i32;
                for k in 0..len as usize {
                    let c = b.body(s, k) as usize;
                    vac[c] = vac[c].max(len - k as i32);
                }
            }
            let mut contested = 0;
            for c in 0..cells as i32 {
                if an.owner(c) == -2 {
                    contested += 1;
                }
            }
            let dead_before = (players - alive) as f64;
            for s in 0..alive {
                reach[s] = flood(&geo, &vac, b.head(s), &mut fd[s], &mut q);
            }
            for me in 0..alive {
                let h = b.head(me);
                let my_len = b.length(me) as i32;
                let mut max_opp_area = 0;
                let mut max_opp_len = 0;
                let mut min_area = i32::MAX;
                let mut outlived = dead_before;
                let mut opp_head = 99;
                for s in 0..alive {
                    if s != me {
                        max_opp_area = max_opp_area.max(an.area(s));
                        max_opp_len = max_opp_len.max(b.length(s) as i32);
                        let oh = b.head(s);
                        opp_head = opp_head.min((geo.x(oh) - geo.x(h)).abs() + (geo.y(oh) - geo.y(h)).abs());
                        if deaths[s] < deaths[me] {
                            outlived += 1.0;
                        } else if deaths[s] == deaths[me] {
                            outlived += 0.5;
                        }
                    }
                }
                let mut deg = 0;
                let mut threat = 0;
                for i in 0..4 {
                    let nb = geo.neighbor(h, Dir::from_index(i));
                    if nb >= 0 && vac[nb as usize] <= 1 {
                        deg += 1;
                        let mut t = false;
                        for s in 0..alive {
                            if s != me && b.length(s) as i32 >= my_len {
                                let oh = b.head(s);
                                if (geo.x(oh) - geo.x(nb)).abs() + (geo.y(oh) - geo.y(nb)).abs() == 1 {
                                    t = true;
                                }
                            }
                        }
                        if t {
                            threat += 1;
                        }
                    }
                }
                let sd = &fd[me];
                let qt = reach[me];
                let mut food_mine = 0;
                let mut food_safe = 0;
                let mut my_nf = 99;
                let mut nf_margin = 0;
                let mut opp_nf = 99;
                for c in 0..cells {
                    if b.is_food(c as i32) {
                        let mut od = 99;
                        for s in 0..alive {
                            let d = fd[s][c];
                            if s != me && d >= 0 {
                                od = od.min(d);
                                opp_nf = opp_nf.min(d);
                            }
                        }
                        let md = if sd[c] >= 0 { sd[c] } else { 99 };
                        if md < od {
                            food_mine += 1;
                        }
                        if md + 2 <= od {
                            food_safe += 1;
                        }
                        if md < my_nf {
                            my_nf = md;
                            nf_margin = (od - md).min(10);
                        }
                    }
                }
                let tail = b.body(me, b.length(me) - 1);
                let tail_dist = if sd[tail as usize] < 0 { 99 } else { sd[tail as usize] };
                let mut frontier = 0;
                let mut near3 = 0;
                for c in 0..cells as i32 {
                    if an.owner(c) == me as i32 && c != h {
                        if an.dist(c) <= 3 {
                            near3 += 1;
                        }
                        let mut edge = false;
                        for i in 0..4 {
                            let nb = geo.neighbor(c, Dir::from_index(i));
                            if nb >= 0 && an.owner(nb) != me as i32 && an.owner(nb) != -1 {
                                edge = true;
                            }
                        }
                        if edge {
                            frontier += 1;
                        }
                    }
                }
                for s in 0..alive {
                    min_area = min_area.min(an.area(s));
                }
                let die = deaths[me];
                let nf = an.nearest_food(me);
                let (x, y) = (geo.x(h), geo.y(h));
                let ev = Eval::combine(
                    &w,
                    &Features {
                        my_area: an.area(me),
                        max_opp_area,
                        my_len,
                        max_opp_len,
                        others: (alive - 1) as i32,
                        hp: b.health(me),
                        nearest_food: nf,
                    },
                );
                out.push([
                    valid,
                    players as f32,
                    (outlived / (players - 1) as f64) as f32,
                    if die - turn <= 10 { 1.0 } else { 0.0 },
                    if die - turn <= 5 { 1.0 } else { 0.0 },
                    turn as f32,
                    if mine[me] { 1.0 } else { 0.0 },
                    an.area(me) as f32,
                    max_opp_area as f32,
                    my_len as f32,
                    max_opp_len as f32,
                    (alive - 1) as f32,
                    b.health(me) as f32,
                    nf.min(99) as f32,
                    ev as f32,
                    deg as f32,
                    (qt - 1) as f32,
                    frontier as f32,
                    near3 as f32,
                    threat as f32,
                    opp_head as f32,
                    tail_dist as f32,
                    x.min(10 - x).min(y.min(10 - y)) as f32,
                    contested as f32,
                    if an.area(me) == min_area { 1.0 } else { 0.0 },
                    (qt - 1 - an.area(me)) as f32,
                    food_mine as f32,
                    food_safe as f32,
                    nf_margin as f32,
                    (my_nf.min(20) - opp_nf.min(20)) as f32,
                ]);
            }
        }
    }
    out
}

pub fn dump(argv: &[String]) {
    let dir = &argv[1];
    let mode = &argv[2];
    let out_file = &argv[3];
    let players = if mode == "duel" { 2 } else { 4 };
    let files = json_files(dir);
    let n = files.len();
    let parts: Arc<Mutex<Vec<Option<Vec<[f32; 30]>>>>> = Arc::new(Mutex::new(vec![None; n]));
    let next = Arc::new(AtomicUsize::new(0));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let files = &files;
            let parts = parts.clone();
            let next = next.clone();
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= files.len() {
                        break;
                    }
                    parts.lock().unwrap()[i] = Some(dump_game(players, &files[i]));
                }
            });
        }
    });
    let parts = parts.lock().unwrap();
    let mut rows = Vec::new();
    for p in parts.iter() {
        if let Some(v) = p {
            rows.extend_from_slice(v);
        }
    }
    let mut bw = std::io::BufWriter::new(File::create(out_file).unwrap());
    for row in &rows {
        for v in row {
            bw.write_all(&v.to_le_bytes()).unwrap();
        }
    }
    bw.flush().unwrap();
    fs::write(format!("{out_file}.cols"), COLUMNS.join(",")).unwrap();
    println!("{} rows x {} columns -> {}", rows.len(), COLUMNS.len(), out_file);
}
