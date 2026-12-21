//! For each picked position: per own move, the worst and the mean over opponent replies of a search from the child.
//! usage: snake-arena probe <dir of positions> <nodes per child> -> one TSV line per (position, move)

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::Result;
use serde::Deserialize;
use snake_engine::*;

fn geo11() -> Arc<Geometry> {
    static GEO: LazyLock<Arc<Geometry>> = LazyLock::new(|| Arc::new(Geometry::new(11, 11)));
    GEO.clone()
}

#[derive(Deserialize)]
struct Position {
    turn: i32,
    #[serde(default)]
    food: Vec<[i32; 2]>,
    snakes: Vec<ProbeSnake>,
    target: [i32; 2],
    #[serde(rename = "lenDiff")]
    len_diff: i32,
}

#[derive(Deserialize)]
struct ProbeSnake {
    me: bool,
    hp: i32,
    body: Vec<[i32; 2]>,
}

fn load(path: &Path) -> Result<(Arc<Geometry>, Board, i32, i32)> {
    let text = fs::read_to_string(path)?;
    let mut de = serde_json::Deserializer::from_str(&text);
    let p: Position = serde_path_to_error::deserialize(&mut de)?;
    let geo = geo11();
    let mut b = Board::new(geo.clone(), 2);
    let mut snakes = p.snakes;
    snakes.sort_by_key(|s| !s.me);
    for s in snakes {
        let body: Vec<i32> = s.body.iter().map(|c| geo.cell(c[0], c[1])).collect();
        b.add_snake(s.hp, &body);
    }
    for f in &p.food {
        b.set_food(geo.cell(f[0], f[1]), true);
    }
    b.set_turn(p.turn);
    let target = geo.cell(p.target[0], p.target[1]);
    Ok((geo, b, target, p.len_diff))
}

/// BFS distance from start to target through cells not occupied by bodies (tails excluded); 99 = unreachable.
fn dist(geo: &Geometry, b: &Board, start: i32, target: i32) -> i32 {
    let cells = geo.cells();
    let mut occ = vec![false; cells];
    for s in 0..b.num_snakes() {
        for k in 0..b.length(s).saturating_sub(1) {
            occ[b.body(s, k) as usize] = true;
        }
    }
    let mut d = vec![-1i32; cells];
    let mut q = VecDeque::new();
    d[start as usize] = 0;
    q.push_back(start);
    while let Some(c) = q.pop_front() {
        if d[target as usize] >= 0 {
            break;
        }
        for dir in Dir::ALL {
            let nb = geo.neighbor(c, dir);
            if nb >= 0 && !occ[nb as usize] && d[nb as usize] < 0 {
                d[nb as usize] = d[c as usize] + 1;
                q.push_back(nb);
            }
        }
    }
    if d[target as usize] < 0 { 99 } else { d[target as usize] }
}

fn manhattan(geo: &Geometry, a: i32, b: i32) -> i32 {
    (geo.x(a) - geo.x(b)).abs() + (geo.y(a) - geo.y(b)).abs()
}

pub fn run(dir: &str, nodes: i64) -> Result<()> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    files.sort();
    let n = files.len();
    let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![String::new(); n]));
    let error: Arc<Mutex<Option<anyhow::Error>>> = Arc::new(Mutex::new(None));
    let next = Arc::new(AtomicUsize::new(0));
    let threads = 16usize.min(n.max(1));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let files = &files;
            let lines = lines.clone();
            let error = error.clone();
            let next = next.clone();
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= files.len() {
                        break;
                    }
                    let path = &files[i];
                    let result = (|| -> Result<String> {
                        let (geo, b, target, len_diff) = load(path)?;
                        let cfg = SearchConfig::make(Weights::duel());
                        let mut root_s = Searcher::new(geo.clone(), 2, cfg);
                        let root = root_s.search(&b, 0, Limits::nodes(nodes * 8));
                        let mut sr = Searcher::new(geo.clone(), 2, cfg);
                        let mut child = Board::new(geo.clone(), 2);
                        let d0 = dist(&geo, &b, b.head(0), target);
                        let mut sb = String::new();
                        for m in Dir::ALL {
                            let h1 = geo.neighbor(b.head(0), m);
                            if h1 >= 0 && (b.length(0) < 2 || h1 != b.body(0, 1)) {
                                let mut vals: Vec<f64> = Vec::new();
                                let mut worst_reply = Dir::Up;
                                for o in Dir::ALL {
                                    let oh = geo.neighbor(b.head(1), o);
                                    if oh >= 0 && oh != b.body(1, 1) {
                                        child.copy_from(&b);
                                        child.step(&[m, o]);
                                        let v = if !child.alive(0) {
                                            -1e6
                                        } else if !child.alive(1) {
                                            1e6
                                        } else {
                                            sr.search(&child, 0, Limits::nodes(nodes)).score
                                        };
                                        if vals.is_empty() || v < vals.iter().copied().fold(f64::INFINITY, f64::min) {
                                            worst_reply = o;
                                        }
                                        vals.push(v);
                                    }
                                }
                                let toward = dist(&geo, &b, h1, target) < d0 || h1 == target;
                                let guess = manhattan(&geo, geo.neighbor(b.head(1), worst_reply), h1) <= 1;
                                let worst = vals.iter().copied().fold(f64::INFINITY, f64::min);
                                let mean = vals.iter().sum::<f64>() / vals.len() as f64;
                                let name = path.file_name().unwrap().to_string_lossy();
                                let stem = name.rsplit_once('.').map(|x| x.0).unwrap_or(&name);
                                sb.push_str(&format!(
                                    "{}\t{}\t{:?}\t{}\t{}\t{:.0}\t{:.0}\t{}\n",
                                    stem,
                                    len_diff,
                                    m,
                                    toward,
                                    m == root.move_dir,
                                    worst,
                                    mean,
                                    guess
                                ));
                            }
                        }
                        Ok(sb)
                    })();
                    match result {
                        Ok(sb) => lines.lock().unwrap()[i] = sb,
                        Err(e) => {
                            let mut slot = error.lock().unwrap();
                            if slot.is_none() {
                                *slot = Some(e);
                            }
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = error.lock().unwrap().take() {
        return Err(e);
    }
    let lines = lines.lock().unwrap();
    println!("pos\tlenDiff\tmove\ttoward\tchosen\tworst\tmean\tguess");
    for l in lines.iter() {
        print!("{l}");
    }
    Ok(())
}
