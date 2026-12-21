use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use snake_engine::{Board, Limits, ParallelSearcher, SearchConfig, SearchInfo, Weights};

/// Per-game Searchers. The Searcher's table and move history carry over from one turn to the next, so each game
/// keeps its own instead of a fresh one per request.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct SearcherKey {
    width: i32,
    height: i32,
    snakes: usize,
}

struct GameSession {
    searchers: Mutex<HashMap<SearcherKey, Arc<Mutex<ParallelSearcher>>>>,
    lock: AtomicBool,
    last_used: AtomicI64,
}

impl GameSession {
    fn new() -> Self {
        GameSession {
            searchers: Mutex::new(HashMap::new()),
            lock: AtomicBool::new(false),
            last_used: AtomicI64::new(0),
        }
    }
}

static SESSIONS: LazyLock<Mutex<HashMap<String, Arc<GameSession>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Threads per search when this is the only game running (SNAKE_THREADS, default: all cores).
pub static THREADS: LazyLock<usize> =
    LazyLock::new(|| match std::env::var("SNAKE_THREADS").ok().and_then(|v| v.trim().parse::<i32>().ok()) {
        Some(n) if n >= 1 => n as usize,
        _ => std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
    });

static ACTIVE: AtomicI64 = AtomicI64::new(0);

/// Diversity mode for the helpers (see SearchConfig.diversity), switchable for experiments.
static DIVERSITY: LazyLock<i32> =
    LazyLock::new(|| std::env::var("SNAKE_SMP_DIVERSITY").ok().and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(2));

/// Ladder A/B (SNAKE_AB, default on): even-hex game ids play the previous weights.
static AB_TEST: LazyLock<bool> = LazyLock::new(|| std::env::var("SNAKE_AB").as_deref() != Ok("0"));

/// Whether a game plays the legacy arm, from its id alone.
pub fn legacy_arm(game_id: &str) -> bool {
    if !*AB_TEST {
        return false;
    }
    match game_id.as_bytes().first().copied() {
        Some(b) if b.is_ascii_hexdigit() => {
            let v = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => 0,
            };
            v % 2 == 0
        }
        _ => false,
    }
}

/// Weights for a game: duels and multi-snake games reward different things, so they are tuned apart.
pub fn weights_for(game_id: &str, snakes: usize) -> Weights {
    match (snakes == 2, legacy_arm(game_id)) {
        (true, false) => Weights::duel(),
        (true, true) => Weights::duel_prev(),
        (false, false) => Weights::standard(),
        (false, true) => Weights::standard_prev(),
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn sweep() {
    let now = now_ms();
    let mut sessions = SESSIONS.lock().unwrap();
    sessions.retain(|_, s| now - s.last_used.load(Ordering::Relaxed) <= 10 * 60 * 1000);
}

fn config_for(w: Weights) -> SearchConfig {
    let mut cfg = SearchConfig::make(w);
    cfg.diversity = *DIVERSITY;
    cfg
}

struct ActiveGuard;

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Searches with this game's ParallelSearcher for the board's size and snake count, using the cores not taken by
/// other running searches.
pub fn search(game_id: &str, b: &Board, me: usize, stop_at: i64) -> SearchInfo {
    let w = weights_for(game_id, b.max_snakes());
    {
        let sessions = SESSIONS.lock().unwrap();
        if sessions.len() > 64 {
            drop(sessions);
            sweep();
        }
    }

    let session = {
        let mut sessions = SESSIONS.lock().unwrap();
        sessions.entry(game_id.to_string()).or_insert_with(|| Arc::new(GameSession::new())).clone()
    };
    session.last_used.store(now_ms(), Ordering::Relaxed);

    let geo = b.geometry().clone();
    let key = SearcherKey { width: geo.width(), height: geo.height(), snakes: b.max_snakes() };

    let running = ACTIVE.fetch_add(1, Ordering::SeqCst) + 1;
    let _guard = ActiveGuard;
    let helpers = ((*THREADS as i64) / running - 1).max(0) as usize;

    let locked = session.lock.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok();
    if locked {
        struct Unlock<'a>(&'a AtomicBool);
        impl Drop for Unlock<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _unlock = Unlock(&session.lock);

        let searcher = {
            let mut map = session.searchers.lock().unwrap();
            map.entry(key)
                .or_insert_with(|| {
                    Arc::new(Mutex::new(ParallelSearcher::new(geo, b.max_snakes(), config_for(w), *THREADS)))
                })
                .clone()
        };
        let mut p = searcher.lock().unwrap();
        p.search(b, me, Limits::until(stop_at), helpers)
    } else {
        let mut p = ParallelSearcher::new(geo, b.max_snakes(), config_for(w), 1);
        p.search(b, me, Limits::until(stop_at), 0)
    }
}

pub fn finish(game_id: &str) {
    SESSIONS.lock().unwrap().remove(game_id);
}
