/// .NET `Random(int seed)` compatible generator, kept so tests, arena matches and saved positions reproduce the
/// original sequences byte-for-byte.
pub struct DotNetRandom {
    seed_array: [i32; 56],
    inext: i32,
    inextp: i32,
}

impl DotNetRandom {
    pub fn new(seed: i32) -> Self {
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
        DotNetRandom { seed_array, inext: 0, inextp: 21 }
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

    /// Equivalent to `Random.Next()` (non-negative).
    pub fn next_i32(&mut self) -> i32 {
        self.internal_sample()
    }

    pub fn next_usize(&mut self, n: usize) -> usize {
        let n = n as i32;
        let mut result = (self.next_f64() * n as f64) as usize;
        if result >= n as usize {
            result = n as usize - 1;
        }
        result
    }

    /// Equivalent to `Random.NextDouble()`.
    pub fn next_f64(&mut self) -> f64 {
        self.internal_sample() as f64 * (1.0 / i32::MAX as f64)
    }
}
