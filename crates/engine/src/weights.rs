/// Evaluation weights. The names (see [`Weights::names`]) are the stable interface: weight files, logs, arena specs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weights {
    pub area: f64,
    pub opp_area: f64,
    pub len: f64,
    pub len_cap: f64,
    pub trapped: f64,
    pub starve: f64,
    pub no_food_hp: f64,
    pub no_food: f64,
    pub hungry_hp: f64,
    pub food_hungry: f64,
    pub food_behind: f64,
    pub food_ahead: f64,
    pub lead_len: f64,
    /// Territory below trapRatio x length counts as trapped (1 = can't even hold the body).
    pub trap_ratio: f64,
    /// Food distance charged when no food lies in our territory (0 = none, the pre-0.7.7 behaviour: an empty
    /// territory then beat one with food a few steps away, and standard-mode snakes starved at length 4).
    pub no_food_dist: f64,
}

impl Weights {
    pub const NAMES: [&'static str; 15] = [
        "area",
        "oppArea",
        "len",
        "lenCap",
        "trapped",
        "starve",
        "noFoodHp",
        "noFood",
        "hungryHp",
        "foodHungry",
        "foodBehind",
        "foodAhead",
        "leadLen",
        "trapRatio",
        "noFoodDist",
    ];

    /// Flat view in `NAMES` order, for tuners that perturb weights generically.
    pub fn to_array(&self) -> [f64; 15] {
        [
            self.area,
            self.opp_area,
            self.len,
            self.len_cap,
            self.trapped,
            self.starve,
            self.no_food_hp,
            self.no_food,
            self.hungry_hp,
            self.food_hungry,
            self.food_behind,
            self.food_ahead,
            self.lead_len,
            self.trap_ratio,
            self.no_food_dist,
        ]
    }

    /// Inverse of `to_array`. Shorter arrays (files from before trapRatio / noFoodDist) leave those at 1 / 0.
    pub fn of_array(v: &[f64]) -> Self {
        Weights {
            area: v[0],
            opp_area: v[1],
            len: v[2],
            len_cap: v[3],
            trapped: v[4],
            starve: v[5],
            no_food_hp: v[6],
            no_food: v[7],
            hungry_hp: v[8],
            food_hungry: v[9],
            food_behind: v[10],
            food_ahead: v[11],
            lead_len: v[12],
            trap_ratio: if v.len() > 13 { v[13] } else { 1.0 },
            no_food_dist: if v.len() > 14 { v[14] } else { 0.0 },
        }
    }

    /// The hand-picked starting point.
    pub fn defaults() -> Self {
        Self::of_array(&[10.0, 4.0, 30.0, 4.0, 50.0, 5000.0, 30.0, 10.0, 30.0, 8.0, 4.0, 1.0, 2.0, 1.0])
    }

    /// `text` ("name=value,name=value", one per line also works) applied over `basis`. Unknown names are an error.
    pub fn parse_over(basis: Self, text: &str) -> Result<Self, String> {
        let mut v = basis.to_array().to_vec();
        for part in text.split([',', '\n', ';']).filter(|s| !s.trim().is_empty()) {
            let mut it = part.split('=');
            match (it.next(), it.next(), it.next()) {
                (Some(k), Some(x), None) => {
                    let k = k.trim();
                    let x = x.trim();
                    match Self::NAMES.iter().position(|&n| n == k) {
                        Some(i) => {
                            let val: f64 = x.parse().map_err(|_| format!("bad weight value {x}"))?;
                            v[i] = val;
                        }
                        None => return Err(format!("unknown weight {k}")),
                    }
                }
                _ => return Err(format!("bad weight entry {part}")),
            }
        }
        Ok(Self::of_array(&v))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        Self::parse_over(Self::defaults(), text)
    }

    pub fn format(&self) -> String {
        Self::NAMES
            .iter()
            .zip(self.to_array().iter())
            .map(|(n, x)| format!("{n}={}", fmt3(*x)))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Tuned by `Arena tune --mode duel --nodes 5000` (SPSA, ~19k games), then refined at `--nodes 30000`
    /// (100 iters x 32 pairs, ~6.4k games; SPRT vs the 5k weights at 30k nodes: +35 elo [+12, +59]);
    /// copy of tune/weights-duel-30k.txt.
    fn duel_spsa() -> Self {
        Self::parse(
            "area=1.973,oppArea=1.681,len=100.778,lenCap=5.506,trapped=32.391,starve=2854.777,noFoodHp=28.094,noFood=9.887,hungryHp=49.46,foodHungry=7.999,foodBehind=3.469,foodAhead=0.118,leadLen=1.259",
        )
        .unwrap()
    }

    /// trapRatio 1 -> 3 (0.7.5): on 570 ladder duels, territory under twice the length was the strongest
    /// predictor of the result beyond the evaluation; self-play +159 elo vs trapRatio 1.
    pub fn duel_prev() -> Self {
        let mut w = Self::duel_spsa();
        w.trap_ratio = 3.0;
        w
    }

    /// lenCap 5.5 -> 12, foodAhead 0.12 -> 1 (0.7.7).
    pub fn duel() -> Self {
        let mut w = Self::duel_prev();
        w.len_cap = 12.0;
        w.food_ahead = 1.0;
        w
    }

    fn standard_spsa() -> Self {
        Self::parse(
            "area=2.616,oppArea=0.599,len=60.101,lenCap=5.895,trapped=1.078,starve=5854.651,noFoodHp=23.906,noFood=10.768,hungryHp=27.447,foodHungry=9.451,foodBehind=2.741,foodAhead=2.194,leadLen=3.089",
        )
        .unwrap()
    }

    /// trapped 1.08 -> 10 (0.7.4-0.7.6).
    pub fn standard_prev() -> Self {
        let mut w = Self::standard_spsa();
        w.trapped = 10.0;
        w
    }

    /// noFoodDist 0 -> 10 (0.7.7).
    pub fn standard() -> Self {
        let mut w = Self::standard_prev();
        w.no_food_dist = 10.0;
        w
    }

    /// The shipped weights for a game with this many snakes.
    pub fn for_snakes(n: usize) -> Self {
        if n == 2 { Self::duel() } else { Self::standard() }
    }
}

/// Formats with up to 3 decimals, trimming trailing zeros like .NET's "0.###".
fn fmt3(x: f64) -> String {
    let s = format!("{x:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" { "0".to_string() } else { s.to_string() }
}
