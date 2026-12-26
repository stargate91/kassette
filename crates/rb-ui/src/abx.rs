use rb_core::Track;

#[derive(Debug, Clone)]
pub struct AbxTrial {
    pub x_is_b: bool,
    pub guessed_b: bool,
}

pub struct AbxState {
    pub open: bool,
    pub track_a: Option<Track>,
    pub track_b: Option<Track>,
    pub active_slot: Option<char>, // 'A', 'B', or 'X'
    pub current_x_is_b: bool,
    pub trials: Vec<AbxTrial>,
    rng_state: u64,
}

impl Default for AbxState {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678_9abc_def0);
        Self {
            open: false,
            track_a: None,
            track_b: None,
            active_slot: None,
            current_x_is_b: (seed & 1) == 1,
            trials: Vec::new(),
            rng_state: seed | 1,
        }
    }
}

impl AbxState {
    pub fn open_with_tracks(&mut self, a: Track, b: Track) {
        self.track_a = Some(a);
        self.track_b = Some(b);
        self.trials.clear();
        self.active_slot = None;
        self.next_random_x();
        self.open = true;
    }

    pub(crate) fn next_random_x(&mut self) {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        self.current_x_is_b = (x & 1) == 1;
    }

    pub fn correct_count(&self) -> usize {
        self.trials
            .iter()
            .filter(|t| t.x_is_b == t.guessed_b)
            .count()
    }

    /// One-tailed binomial p-value for >= k correct out of n trials at p = 0.5.
    pub fn p_value(&self) -> f64 {
        let n = self.trials.len();
        let k = self.correct_count();
        if n == 0 {
            return 1.0;
        }
        let denom = 2.0_f64.powi(n as i32);
        let mut sum = 0.0;
        for i in k..=n {
            sum += binom(n, i) / denom;
        }
        sum.min(1.0)
    }
}

fn binom(n: usize, k: usize) -> f64 {
    let k = k.min(n - k);
    let mut res = 1.0_f64;
    for i in 0..k {
        res *= (n - i) as f64 / (i + 1) as f64;
    }
    res
}

pub enum AbxAction {
    PlaySlot { track: Box<Track>, seek_ms: u64 },
    Stop,
}
