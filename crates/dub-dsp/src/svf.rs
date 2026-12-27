//! A two-pole filter that gives low, band and high at once and stays stable
//! while its corner moves (topology-preserving, trapezoidal integrators).

/// The corner and the resonance, worked out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Coeffs {
    a1: f32,
    a2: f32,
    a3: f32,
    k: f32,
}

impl Coeffs {
    /// Calls `tan`: cheap enough for once a chunk, not once a sample.
    pub(crate) fn new(hz: f32, q: f32, sample_rate: f32) -> Self {
        let hz = hz.min(sample_rate * 0.45);
        let g = (std::f32::consts::PI * hz / sample_rate).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        Self {
            a1,
            a2,
            a3: g * a2,
            k,
        }
    }
}

/// One channel's state.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// `(low, band, high)` of `x`.
    #[inline]
    pub(crate) fn run(&mut self, x: f32, c: Coeffs) -> (f32, f32, f32) {
        // Keeps the state out of the denormals when the music stops.
        let x = x + 1e-20;
        let v3 = x - self.ic2;
        let band = c.a1 * self.ic1 + c.a2 * v3;
        let low = self.ic2 + c.a2 * self.ic1 + c.a3 * v3;
        self.ic1 = 2.0 * band - self.ic1;
        self.ic2 = 2.0 * low - self.ic2;
        (low, band, x - c.k * band - low)
    }
}
