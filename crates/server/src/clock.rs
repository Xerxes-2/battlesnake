use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

const WINDOW: usize = 20;
const COLD_TURNS: i32 = 3;

fn env_ms(name: &str, dflt: f64) -> f64 {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(dflt)
}

/// Network estimate before any measurement: a fresh TCP connection Sydney <-> Oregon is ~2 x 165ms.
static FIRST_TURN_NET: LazyLock<f64> = LazyLock::new(|| env_ms("SNAKE_FIRST_NET_MS", 330.0));
/// Covers GC, scheduling jitter and the time between our clock stopping and the bytes leaving the box.
static MARGIN: LazyLock<f64> = LazyLock::new(|| env_ms("SNAKE_MARGIN_MS", 80.0));

#[derive(Default)]
struct GameClock {
    recent: Vec<f64>,
    last_compute: Option<f64>,
}

static GAMES: LazyLock<Mutex<HashMap<String, GameClock>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Adds the network time measured from the engine's `latency` (ms, as sent) for a turn we computed for
/// `last_compute` ms. A timed-out turn reports the timeout itself, so that sample is only a lower bound.
fn add_sample(recent: &mut Vec<f64>, last_compute: Option<f64>, latency: &str) {
    if let (Ok(l), Some(lc)) = (latency.trim().parse::<i32>(), last_compute) {
        if l > 0 {
            let measured = (l as f64 - lc).max(0.0);
            recent.push(measured);
            if recent.len() > WINDOW {
                let drop = recent.len() - WINDOW;
                recent.drain(0..drop);
            }
        }
    }
}

/// The network estimate: the worst recent measurement, None before the first one.
fn estimate(recent: &[f64]) -> Option<f64> {
    recent.iter().copied().fold(None, |acc, x| {
        Some(match acc {
            Some(m) => m.max(x),
            None => x,
        })
    })
}

/// Search time for an estimated network time (None = unknown) and the engine's timeout in ms (0 = default 500).
fn budget_for(net: Option<f64>, timeout: i32) -> (f64, f64) {
    let net = net.unwrap_or(*FIRST_TURN_NET);
    let timeout = if timeout > 0 { timeout as f64 } else { 500.0 };
    let budget = (timeout - 50.0).min((timeout - net - *MARGIN).max(10.0));
    (budget, net)
}

/// Search time for this turn, and the network estimate it assumed.
pub fn budget(game_id: &str, turn: i32, timeout: i32, latency: &str) -> (f64, f64) {
    let mut games = GAMES.lock().unwrap();
    if games.len() > 10_000 {
        games.clear();
    }
    let c = games.entry(game_id.to_string()).or_default();
    // `latency` is for turn - 1; cold-connection turns would hold the budget down for `window` turns
    if turn > COLD_TURNS {
        add_sample(&mut c.recent, c.last_compute, latency);
    }
    let net = estimate(&c.recent);
    let net = if turn < COLD_TURNS { if let Some(n) = net { Some(n.max(*FIRST_TURN_NET)) } else { None } } else { net };
    budget_for(net, timeout)
}

pub fn record(game_id: &str, compute_ms: f64) {
    let mut games = GAMES.lock().unwrap();
    if let Some(c) = games.get_mut(game_id) {
        c.last_compute = Some(compute_ms);
    }
}

pub fn finish(game_id: &str) {
    GAMES.lock().unwrap().remove(game_id);
}
