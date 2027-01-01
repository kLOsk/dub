//! The shapes of the samples on the launch page, for its pads and for the strip
//! while one of them is under the needle. Reads 48 kHz mono `f32` files, writes
//! `samples.peaks`: how many files, then each one's columns (both `u16`), then
//! four bytes a column as in `riddim.peaks`, 350 columns a second.
//! `media.sh` runs it.
const SR: f32 = 48_000.0;
const COLUMNS: f32 = 350.0;

/// Low and what is above it, 12 dB an octave.
#[derive(Default)]
struct Split(f32, f32);

impl Split {
    fn run(&mut self, x: f32, hz: f32) -> (f32, f32) {
        let g = (std::f32::consts::PI * hz / SR).tan();
        let k = 1.0 / 0.7;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let v3 = x - self.1;
        let v1 = a1 * self.0 + g * a1 * v3;
        let v2 = self.1 + g * a1 * self.0 + g * g * a1 * v3;
        self.0 = 2.0 * v1 - self.0;
        self.1 = 2.0 * v2 - self.1;
        (v2, x - k * v1 - v2)
    }
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let (mut head, mut body) = (vec![files.len() as u16], Vec::new());
    for file in &files {
        let sound: Vec<f32> = std::fs::read(file)
            .unwrap()
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let columns = (sound.len() as f32 / SR * COLUMNS).ceil() as usize;
        let mut peaks = vec![[0f32; 4]; columns];
        let (mut low, mut high) = (Split::default(), Split::default());
        for (i, x) in sound.iter().enumerate() {
            let (lo, rest) = low.run(*x, 180.0);
            let (mid, hi) = high.run(rest, 2600.0);
            let at = &mut peaks[((i as f32 / SR * COLUMNS) as usize).min(columns - 1)];
            for (p, v) in at.iter_mut().zip([*x, lo, mid, hi]) {
                *p = p.max(v.abs());
            }
        }
        head.push(columns as u16);
        body.extend(peaks.iter().flatten().map(|v| (v.min(1.0) * 255.0) as u8));
    }
    let mut out: Vec<u8> = head.iter().flat_map(|n| n.to_le_bytes()).collect();
    out.extend(body);
    std::fs::write("samples.peaks", out).unwrap();
}
