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
    #[inline]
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
    #[inline]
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
    #[inline]
    pub fn defaults() -> Self {
        const DEFAULTS: Weights = Weights {
            area: 10.0,
            opp_area: 4.0,
            len: 30.0,
            len_cap: 4.0,
            trapped: 50.0,
            starve: 5000.0,
            no_food_hp: 30.0,
            no_food: 10.0,
            hungry_hp: 30.0,
            food_hungry: 8.0,
            food_behind: 4.0,
            food_ahead: 1.0,
            lead_len: 2.0,
            trap_ratio: 1.0,
            no_food_dist: 0.0,
        };
        DEFAULTS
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

    const fn with_trap_ratio(mut w: Weights, v: f64) -> Weights {
        w.trap_ratio = v;
        w
    }

    const fn with_len_cap_food_ahead(mut w: Weights, len_cap: f64, food_ahead: f64) -> Weights {
        w.len_cap = len_cap;
        w.food_ahead = food_ahead;
        w
    }

    const fn with_trapped(mut w: Weights, v: f64) -> Weights {
        w.trapped = v;
        w
    }

    const fn with_no_food_dist(mut w: Weights, v: f64) -> Weights {
        w.no_food_dist = v;
        w
    }

    /// Tuned by `Arena tune --mode duel --nodes 5000` (SPSA, ~19k games), then refined at `--nodes 30000`
    /// (100 iters x 32 pairs, ~6.4k games; SPRT vs the 5k weights at 30k nodes: +35 elo [+12, +59]);
    /// copy of tune/weights-duel-30k.txt.
    const DUEL_SPSA: Weights = Weights {
        area: 1.973,
        opp_area: 1.681,
        len: 100.778,
        len_cap: 5.506,
        trapped: 32.391,
        starve: 2854.777,
        no_food_hp: 28.094,
        no_food: 9.887,
        hungry_hp: 49.46,
        food_hungry: 7.999,
        food_behind: 3.469,
        food_ahead: 0.118,
        lead_len: 1.259,
        trap_ratio: 1.0,
        no_food_dist: 0.0,
    };

    /// trapRatio 1 -> 3 (0.7.5): on 570 ladder duels, territory under twice the length was the strongest
    /// predictor of the result beyond the evaluation; self-play +159 elo vs trapRatio 1.
    #[inline]
    pub fn duel_prev() -> Self {
        const DUEL_PREV: Weights = Weights::with_trap_ratio(Weights::DUEL_SPSA, 3.0);
        DUEL_PREV
    }

    /// lenCap 5.5 -> 12, foodAhead 0.12 -> 1 (0.7.7).
    #[inline]
    pub fn duel() -> Self {
        const DUEL: Weights = Weights::with_len_cap_food_ahead(Weights::duel_prev_const(), 12.0, 1.0);
        DUEL
    }

    const fn duel_prev_const() -> Weights {
        Self::with_trap_ratio(Self::DUEL_SPSA, 3.0)
    }

    const STANDARD_SPSA: Weights = Weights {
        area: 2.616,
        opp_area: 0.599,
        len: 60.101,
        len_cap: 5.895,
        trapped: 1.078,
        starve: 5854.651,
        no_food_hp: 23.906,
        no_food: 10.768,
        hungry_hp: 27.447,
        food_hungry: 9.451,
        food_behind: 2.741,
        food_ahead: 2.194,
        lead_len: 3.089,
        trap_ratio: 1.0,
        no_food_dist: 0.0,
    };

    /// trapped 1.08 -> 10 (0.7.4-0.7.6).
    #[inline]
    pub fn standard_prev() -> Self {
        const STANDARD_PREV: Weights = Weights::with_trapped(Weights::STANDARD_SPSA, 10.0);
        STANDARD_PREV
    }

    /// noFoodDist 0 -> 10 (0.7.7).
    #[inline]
    pub fn standard() -> Self {
        const STANDARD: Weights = Weights::with_no_food_dist(Weights::standard_prev_const(), 10.0);
        STANDARD
    }

    const fn standard_prev_const() -> Weights {
        Self::with_trapped(Self::STANDARD_SPSA, 10.0)
    }

    /// The shipped weights for a game with this many snakes.
    #[inline]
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
