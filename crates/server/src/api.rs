use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use snake_engine::{Board, Geometry};

#[derive(Clone, Debug, Deserialize)]
pub struct Coord {
    pub x: i32,
    pub y: i32,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnakeDto {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub health: i32,
    pub body: Vec<Coord>,
    pub head: Coord,
    pub length: i32,
    #[serde(default)]
    pub latency: String,
    #[serde(default)]
    pub shout: String,
    #[serde(default)]
    pub squad: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesetSettings {
    #[serde(default)]
    pub food_spawn_chance: i32,
    #[serde(default)]
    pub minimum_food: i32,
    #[serde(default)]
    pub hazard_damage_per_turn: i32,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ruleset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub settings: Option<RulesetSettings>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    #[serde(default)]
    pub ruleset: Option<Ruleset>,
    #[serde(default)]
    pub map: String,
    #[serde(default)]
    pub timeout: i32,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardDto {
    pub height: i32,
    pub width: i32,
    #[serde(default)]
    pub food: Option<Vec<Coord>>,
    #[serde(default)]
    pub hazards: Option<Vec<Coord>>,
    #[serde(default)]
    pub snakes: Option<Vec<SnakeDto>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameState {
    pub game: Game,
    pub turn: i32,
    pub board: BoardDto,
    pub you: SnakeDto,
}

/// Version from Cargo.toml plus the commit short sha supplied by the build script.
pub static VERSION: LazyLock<String> =
    LazyLock::new(|| format!("{}+{}", env!("CARGO_PKG_VERSION"), env!("SNAKE_REV_SHORT")));

#[derive(Serialize)]
pub struct Info {
    pub apiversion: &'static str,
    pub author: &'static str,
    pub color: &'static str,
    pub head: &'static str,
    pub tail: &'static str,
    pub version: &'static str,
}

pub fn info() -> Info {
    Info { apiversion: "1", author: "xerxes2", color: "#7b2ff7", head: "fang", tail: "bolt", version: VERSION.as_str() }
}

static GEOMETRIES: LazyLock<Mutex<HashMap<(i32, i32), Arc<Geometry>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn geometry(w: i32, h: i32) -> Arc<Geometry> {
    let mut map = GEOMETRIES.lock().unwrap();
    map.entry((w, h)).or_insert_with(|| Arc::new(Geometry::new(w, h))).clone()
}

/// An array field the engine left out counts as empty.
pub fn or_empty<'a, T>(a: &'a Option<Vec<T>>) -> &'a [T] {
    match a {
        Some(v) => v.as_slice(),
        None => &[],
    }
}

pub fn ruleset_name(g: &Game) -> &str {
    g.ruleset.as_ref().map(|r| r.name.as_str()).unwrap_or("?")
}

/// Converts the request into the engine state, putting "you" at index 0. Returns (board, my index).
pub fn to_board(gs: &GameState) -> (Board, usize) {
    let bd = &gs.board;
    let geo = geometry(bd.width, bd.height);
    let snakes = or_empty(&bd.snakes);
    let mut b = Board::new(geo.clone(), snakes.len().max(1));
    b.set_turn(gs.turn);

    if let Some(st) = gs.game.ruleset.as_ref().and_then(|r| r.settings.as_ref()) {
        b.set_hazard_damage(st.hazard_damage_per_turn);
    }

    let cell = |p: &Coord| geo.cell(p.x, p.y);
    let add = |b: &mut Board, s: &SnakeDto| {
        let body: Vec<i32> = s.body.iter().map(cell).collect();
        b.add_snake(s.health, &body);
    };

    let you = snakes.iter().find(|s| s.id == gs.you.id).unwrap_or(&gs.you);
    add(&mut b, you);

    for s in snakes {
        if s.id != gs.you.id {
            add(&mut b, s);
        }
    }

    for f in or_empty(&bd.food) {
        b.set_food(cell(f), true);
    }
    for h in or_empty(&bd.hazards) {
        b.add_hazard(cell(h));
    }

    (b, 0)
}
