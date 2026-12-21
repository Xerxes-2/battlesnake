mod api;
mod clock;
mod sessions;

use anyhow::{Context, Result};
use axum::Router;
use axum::extract::Json;
use axum::http::StatusCode;
use axum::routing::{get, post};
use log::{error, info};
use serde::Serialize;
use snake_engine::Time;

use api::{GameState, or_empty, ruleset_name, to_board};

#[derive(Serialize)]
struct MoveResponse {
    #[serde(rename = "move")]
    move_dir: &'static str,
    shout: &'static str,
}

/// Searches until `stop_at` with this game's persistent searcher.
fn decide(gs: &GameState, stop_at: i64) -> snake_engine::SearchInfo {
    let (b, me) = to_board(gs);
    sessions::search(&gs.game.id, &b, me, stop_at)
}

/// Startup warmup: run the decision path a few dozen times on a fake board so caches and code paths are warm.
fn warmup() -> f64 {
    let mk = |id: &str, x: i32, y: i32| api::SnakeDto {
        id: id.to_string(),
        name: id.to_string(),
        health: 90,
        body: (0..3).map(|i| api::Coord { x, y: y - i }).collect(),
        head: api::Coord { x, y },
        length: 3,
        latency: "0".to_string(),
        shout: String::new(),
        squad: String::new(),
    };
    let snakes = vec![mk("a", 1, 3), mk("b", 9, 3), mk("c", 1, 9), mk("d", 9, 9)];
    let gs = GameState {
        game: api::Game {
            id: "warmup".to_string(),
            ruleset: Some(api::Ruleset {
                name: "standard".to_string(),
                version: String::new(),
                settings: Some(api::RulesetSettings {
                    food_spawn_chance: 15,
                    minimum_food: 1,
                    hazard_damage_per_turn: 0,
                }),
            }),
            map: "standard".to_string(),
            timeout: 500,
            source: String::new(),
        },
        turn: 5,
        board: api::BoardDto {
            height: 11,
            width: 11,
            food: Some(vec![api::Coord { x: 5, y: 5 }]),
            hazards: None,
            snakes: Some(snakes.clone()),
        },
        you: snakes[0].clone(),
    };

    let t0 = Time::now();
    for _ in 0..60 {
        decide(&gs, Time::after(5.0));
    }
    sessions::finish("warmup");
    Time::since(t0)
}

fn log_start(gs: &GameState) {
    let snakes = or_empty(&gs.board.snakes);
    info!(
        "start {} {} {}x{} snakes={} arm={}",
        gs.game.id,
        ruleset_name(&gs.game),
        gs.board.width,
        gs.board.height,
        snakes.len(),
        if sessions::legacy_arm(&gs.game.id) { "legacy" } else { "new" }
    );
}

fn log_move(gs: &GameState, r: &snake_engine::SearchInfo, took: f64, budget: f64, net: f64) {
    info!(
        "move {} t={} -> {} d={}{} score={:.0} nodes={} ({:.1}/{:.0} ms, net~{:.0}, lat={})",
        gs.game.id,
        gs.turn,
        r.move_dir.to_api(),
        r.depth,
        if r.relaxed { "R" } else { "" },
        r.score,
        r.nodes,
        took,
        budget,
        net,
        gs.you.latency
    );
}

async fn index() -> Json<api::Info> {
    Json(api::info())
}

async fn start(Json(gs): Json<GameState>) -> StatusCode {
    log_start(&gs);
    StatusCode::OK
}

async fn move_handler(Json(gs): Json<GameState>) -> Json<MoveResponse> {
    let resp = compio::runtime::spawn_blocking(move || {
        let t0 = Time::now();
        let (budget, net) = clock::budget(&gs.game.id, gs.turn, gs.game.timeout, &gs.you.latency);
        let r = decide(&gs, t0 + Time::ticks(budget));
        let took = Time::since(t0);
        clock::record(&gs.game.id, took);
        log_move(&gs, &r, took, budget, net);
        MoveResponse { move_dir: r.move_dir.to_api(), shout: "" }
    })
    .await
    .expect("search task panicked");
    Json(resp)
}

async fn end_handler(Json(gs): Json<GameState>) -> StatusCode {
    clock::finish(&gs.game.id);
    sessions::finish(&gs.game.id);
    let won = or_empty(&gs.board.snakes).iter().any(|s| s.id == gs.you.id);
    info!("end {} turn={} {}", gs.game.id, gs.turn, if won { "WIN/ALIVE" } else { "LOSS" });
    StatusCode::OK
}

fn init_logging() {
    let _ = dotenvy::dotenv();
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Stdout)
        .try_init();
}

#[compio::main]
async fn main() {
    init_logging();
    if let Err(e) = run().await {
        error!("snake-server: {e:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let ms = warmup();
    info!(
        "snake-server {}, runtime compio, threads {}, warmup {:.0} ms",
        api::VERSION.as_str(),
        *sessions::THREADS,
        ms
    );

    let app = Router::new()
        .route("/", get(index))
        .route("/start", post(start))
        .route("/move", post(move_handler))
        .route("/end", post(end_handler));

    let host = std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let port = std::env::var("PORT").unwrap_or_else(|_| "8000".to_string());
    let addr = format!("{host}:{port}");
    let listener = compio::net::TcpListener::bind(&addr).await.with_context(|| format!("bind {addr}"))?;
    cyper_axum::serve(listener, app).await.context("serve")?;
    Ok(())
}
