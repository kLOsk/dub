//! `dub take-scan` and `dub take-cut` — reading a take too long to load.
//!
//! A set recorded with `dub capture` is hours of every input of the
//! interface: 15 GB for the first one (2026-11-28, 3 h 37 min of the
//! SL 3's six inputs beside a running Dub). The other tools load a take
//! whole, and a WAV header cannot even say how long such a file is (its
//! sizes are 32-bit and wrap), so these two stream it, trusting the file's
//! length over its header.
//!
//! - `take-scan` says, second by second, what each deck's input was: its
//!   level, whether it was a control record (the decoder's confidence),
//!   how fast the platter turned and how often it reversed. That is the
//!   map of a set — where the DJ played timecode, where real records,
//!   where the scratching and the cueing is.
//! - `take-cut` lifts a stretch of one pair out as a stereo WAV small
//!   enough for `decode-timecode`, `loopback` and the engine harnesses.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use dub_timecode::{Decoder, Format};

const SCAN_USAGE: &str = "usage: dub take-scan <take.wav> [--pairs 3,4:5,6] [--from SECS] \
     [--secs SECS] [--every SECS] [--format serato-cv02|traktor-mk1|traktor-mk2]";
const CUT_USAGE: &str =
    "usage: dub take-cut <take.wav> <out.wav> --pair L,R --from SECS --secs SECS";

/// Frames the decoder is fed at a time: the buffer the SL 3 runs at.
const BLOCK: usize = 512;

/// A platter under this speed is not moving for the count of reversals:
/// a stopped record's decoded rate flickers around zero.
const MOVING: f64 = 0.15;

/// Confidence over which a block is control vinyl rather than music.
const TIMECODE_CONFIDENCE: f32 = 0.6;

/// The sample layout of a take, and where its audio starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) channels: usize,
    pub(crate) sample_rate: u32,
    /// Byte offset of the first sample.
    data_at: u64,
    /// Whole frames in the file, from its length (the header's own count
    /// wraps past 4 GB).
    frames: u64,
}

/// Find the `fmt ` and `data` chunks. Only 32-bit float is read: it is
/// what `dub capture` writes.
fn layout(file: &mut File) -> Result<Layout> {
    let len = file.metadata()?.len();
    let mut head = [0_u8; 12];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut head)?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        bail!("not a WAV file");
    }
    let mut at = 12_u64;
    let mut fmt: Option<(u16, usize, u32, u16)> = None;
    loop {
        let mut chunk = [0_u8; 8];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut chunk)
            .context("no data chunk in the file")?;
        let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
        match &chunk[..4] {
            b"fmt " => {
                let mut f = [0_u8; 16];
                file.read_exact(&mut f)?;
                let tag = u16::from_le_bytes([f[0], f[1]]);
                let channels = usize::from(u16::from_le_bytes([f[2], f[3]]));
                let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                let bits = u16::from_le_bytes([f[14], f[15]]);
                // Extensible: the real format is the first two bytes of
                // the sub-format GUID, eight bytes into the extension.
                let tag = if tag == 0xFFFE && size >= 26 {
                    let mut ext = [0_u8; 10];
                    file.read_exact(&mut ext)?;
                    u16::from_le_bytes([ext[8], ext[9]])
                } else {
                    tag
                };
                fmt = Some((tag, channels, rate, bits));
            }
            b"data" => {
                let (tag, channels, sample_rate, bits) =
                    fmt.ok_or_else(|| anyhow!("data chunk before fmt"))?;
                if tag != 3 || bits != 32 {
                    bail!("only 32-bit float takes are read (this is format {tag}, {bits} bits)");
                }
                if channels == 0 || sample_rate == 0 {
                    bail!("empty format");
                }
                let data_at = at + 8;
                let frames = (len - data_at) / (channels as u64 * 4);
                return Ok(Layout {
                    channels,
                    sample_rate,
                    data_at,
                    frames,
                });
            }
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
}

/// `"3,4"` → the pair, 1-based as printed on the interface.
pub(crate) fn parse_pair(raw: &str) -> Result<(usize, usize)> {
    let mut it = raw.split(',').map(|s| s.trim().parse::<usize>());
    match (it.next(), it.next(), it.next()) {
        (Some(Ok(l)), Some(Ok(r)), None) if l >= 1 && r >= 1 => Ok((l, r)),
        _ => bail!("a pair is two 1-based channels, as in 3,4 (got '{raw}')"),
    }
}

/// Reads frames `[from, from + count)` of a take, a buffer at a time.
pub(crate) struct Frames {
    reader: BufReader<File>,
    layout: Layout,
    left: u64,
    bytes: Vec<u8>,
}

impl Frames {
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }

    pub(crate) fn open(path: &Path, from_secs: f64, secs: Option<f64>) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let layout = layout(&mut file)?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let from = ((from_secs.max(0.0) * f64::from(layout.sample_rate)) as u64).min(layout.frames);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let left = secs.map_or(layout.frames - from, |s| {
            ((s.max(0.0) * f64::from(layout.sample_rate)) as u64).min(layout.frames - from)
        });
        file.seek(SeekFrom::Start(
            layout.data_at + from * layout.channels as u64 * 4,
        ))?;
        Ok(Self {
            reader: BufReader::with_capacity(1 << 20, file),
            layout,
            left,
            bytes: Vec::new(),
        })
    }

    /// The next `frames` frames (fewer at the end), interleaved, or
    /// `None` when the stretch is done.
    pub(crate) fn next(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<bool> {
        let n = (frames as u64).min(self.left);
        if n == 0 {
            return Ok(false);
        }
        #[allow(clippy::cast_possible_truncation)]
        let n = n as usize;
        self.bytes.resize(n * self.layout.channels * 4, 0);
        self.reader.read_exact(&mut self.bytes)?;
        out.clear();
        out.extend(
            self.bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        );
        self.left -= n as u64;
        Ok(true)
    }
}

/// What one pair did over one stretch of the scan.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Row {
    /// RMS level, dBFS.
    level_db: f64,
    /// Share of blocks the decoder was confident of a control record.
    timecode: f64,
    /// Median decoded rate over the confident blocks (`NaN` with none).
    rate: f64,
    /// Slowest and fastest confident rate.
    rate_min: f64,
    rate_max: f64,
    /// Times the platter went from moving one way to moving the other.
    reversals: u32,
    /// How alike the two channels are, −1…1. A control record's are a
    /// quarter cycle apart, so near 0 at any speed; music is mostly the
    /// same on both sides, so well above. The decoder's confidence alone
    /// took bass-heavy records for timecode stopped and shaking.
    alike: f64,
}

/// Collects one pair's blocks into [`Row`]s.
struct PairScan {
    decoder: Decoder,
    left: usize,
    right: usize,
    stereo: Vec<f32>,
    sum_sq: f64,
    sum_ll: f64,
    sum_rr: f64,
    sum_lr: f64,
    samples: u64,
    blocks: u32,
    confident: Vec<f64>,
    reversals: u32,
    /// The direction the platter last moved in, across rows.
    last_dir: i8,
}

impl PairScan {
    fn new(format: Format, sample_rate: u32, pair: (usize, usize)) -> Self {
        #[allow(clippy::cast_precision_loss)]
        let decoder = Decoder::new(format, sample_rate as f32);
        Self {
            decoder,
            left: pair.0 - 1,
            right: pair.1 - 1,
            stereo: Vec::with_capacity(BLOCK * 2),
            sum_sq: 0.0,
            sum_ll: 0.0,
            sum_rr: 0.0,
            sum_lr: 0.0,
            samples: 0,
            blocks: 0,
            confident: Vec::new(),
            reversals: 0,
            last_dir: 0,
        }
    }

    fn feed(&mut self, interleaved: &[f32], channels: usize) {
        self.stereo.clear();
        for frame in interleaved.chunks_exact(channels) {
            let (l, r) = (frame[self.left], frame[self.right]);
            self.stereo.push(l);
            self.stereo.push(r);
            let (lf, rf) = (f64::from(l), f64::from(r));
            self.sum_sq += lf * lf + rf * rf;
            self.sum_ll += lf * lf;
            self.sum_rr += rf * rf;
            self.sum_lr += lf * rf;
        }
        self.samples += self.stereo.len() as u64;
        if self.stereo.len() < 64 {
            return;
        }
        let out = self.decoder.process(&self.stereo);
        self.blocks += 1;
        if out.confidence >= TIMECODE_CONFIDENCE {
            self.confident.push(out.rate);
            let dir = if out.rate > MOVING {
                1
            } else if out.rate < -MOVING {
                -1
            } else {
                0
            };
            if dir != 0 {
                if self.last_dir != 0 && dir != self.last_dir {
                    self.reversals += 1;
                }
                self.last_dir = dir;
            }
        }
    }

    fn take_row(&mut self) -> Row {
        #[allow(clippy::cast_precision_loss)]
        let mean = if self.samples == 0 {
            0.0
        } else {
            self.sum_sq / self.samples as f64
        };
        let mut rates = std::mem::take(&mut self.confident);
        rates.sort_by(f64::total_cmp);
        let row = Row {
            level_db: 10.0 * mean.max(1e-20).log10(),
            timecode: if self.blocks == 0 {
                0.0
            } else {
                rates.len() as f64 / f64::from(self.blocks)
            },
            rate: rates.get(rates.len() / 2).copied().unwrap_or(f64::NAN),
            rate_min: rates.first().copied().unwrap_or(f64::NAN),
            rate_max: rates.last().copied().unwrap_or(f64::NAN),
            reversals: self.reversals,
            alike: {
                let norm = (self.sum_ll * self.sum_rr).sqrt();
                if norm > 1e-12 {
                    self.sum_lr / norm
                } else {
                    0.0
                }
            },
        };
        self.sum_ll = 0.0;
        self.sum_rr = 0.0;
        self.sum_lr = 0.0;
        self.sum_sq = 0.0;
        self.samples = 0;
        self.blocks = 0;
        self.reversals = 0;
        rates.clear();
        self.confident = rates;
        row
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ScanArgs {
    take: PathBuf,
    pairs: Vec<(usize, usize)>,
    from: f64,
    secs: Option<f64>,
    every: f64,
    format: Format,
}

fn parse_scan_args(args: &[String]) -> Result<ScanArgs> {
    let mut out = ScanArgs {
        take: PathBuf::new(),
        pairs: vec![(3, 4), (5, 6)],
        from: 0.0,
        secs: None,
        every: 1.0,
        format: Format::SeratoCv02,
    };
    let mut take = None;
    let mut i = 0;
    while i < args.len() {
        let value = || {
            args.get(i + 1)
                .ok_or_else(|| anyhow!("{} needs a value\n{SCAN_USAGE}", args[i]))
        };
        match args[i].as_str() {
            "--pairs" => {
                out.pairs = value()?.split(':').map(parse_pair).collect::<Result<_>>()?;
                i += 2;
            }
            "--from" => {
                out.from = value()?.parse().context("--from expects seconds")?;
                i += 2;
            }
            "--secs" => {
                out.secs = Some(value()?.parse().context("--secs expects seconds")?);
                i += 2;
            }
            "--every" => {
                out.every = value()?.parse().context("--every expects seconds")?;
                if out.every <= 0.0 {
                    bail!("--every must be positive");
                }
                i += 2;
            }
            "--format" => {
                let v = value()?;
                out.format = Format::from_cli_arg(v)
                    .ok_or_else(|| anyhow!("unknown --format '{v}'\n{SCAN_USAGE}"))?;
                i += 2;
            }
            s if s.starts_with('-') => bail!("unknown flag {s}\n{SCAN_USAGE}"),
            s => {
                if take.replace(PathBuf::from(s)).is_some() {
                    bail!("one take\n{SCAN_USAGE}");
                }
                i += 1;
            }
        }
    }
    out.take = take.ok_or_else(|| anyhow!("{SCAN_USAGE}"))?;
    Ok(out)
}

/// # Errors
/// Bad arguments, or the take cannot be read.
pub fn run_scan(args: &[String]) -> Result<()> {
    let args = parse_scan_args(args)?;
    let mut frames = Frames::open(&args.take, args.from, args.secs)?;
    let layout = frames.layout;
    for &(l, r) in &args.pairs {
        if l > layout.channels || r > layout.channels {
            bail!(
                "pair {l},{r} is outside the take's {} channels",
                layout.channels
            );
        }
    }
    let mut scans: Vec<PairScan> = args
        .pairs
        .iter()
        .map(|&p| PairScan::new(args.format, layout.sample_rate, p))
        .collect();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let per_row = ((args.every * f64::from(layout.sample_rate)) as usize / BLOCK).max(1);
    #[allow(clippy::cast_precision_loss)]
    let row_secs = (per_row * BLOCK) as f64 / f64::from(layout.sample_rate);

    let stdout = std::io::stdout();
    let mut w = BufWriter::new(stdout.lock());
    #[allow(clippy::cast_precision_loss)]
    let total = layout.frames as f64 / f64::from(layout.sample_rate);
    writeln!(
        w,
        "# {}: {} ch, {} Hz, {total:.1} s; rows of {row_secs:.3} s",
        args.take.display(),
        layout.channels,
        layout.sample_rate
    )?;
    write!(w, "# t_s")?;
    for &(l, r) in &args.pairs {
        write!(
            w,
            "\t{l}+{r}:level_db\ttimecode\trate\trate_min\trate_max\treversals\talike"
        )?;
    }
    writeln!(w)?;

    let mut buf = Vec::new();
    let mut in_row = 0;
    let mut t = args.from;
    while frames.next(BLOCK, &mut buf)? {
        for s in &mut scans {
            s.feed(&buf, layout.channels);
        }
        in_row += 1;
        if in_row == per_row {
            write!(w, "{t:.2}")?;
            for s in &mut scans {
                let r = s.take_row();
                write!(
                    w,
                    "\t{:.1}\t{:.2}\t{:.4}\t{:.3}\t{:.3}\t{}\t{:.2}",
                    r.level_db, r.timecode, r.rate, r.rate_min, r.rate_max, r.reversals, r.alike
                )?;
            }
            writeln!(w)?;
            in_row = 0;
            t += row_secs;
        }
    }
    w.flush()?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
struct CutArgs {
    take: PathBuf,
    out: PathBuf,
    pair: (usize, usize),
    from: f64,
    secs: f64,
}

fn parse_cut_args(args: &[String]) -> Result<CutArgs> {
    let mut files = Vec::new();
    let (mut pair, mut from, mut secs) = (None, None, None);
    let mut i = 0;
    while i < args.len() {
        let value = || {
            args.get(i + 1)
                .ok_or_else(|| anyhow!("{} needs a value\n{CUT_USAGE}", args[i]))
        };
        match args[i].as_str() {
            "--pair" => {
                pair = Some(parse_pair(value()?)?);
                i += 2;
            }
            "--from" => {
                from = Some(value()?.parse::<f64>().context("--from expects seconds")?);
                i += 2;
            }
            "--secs" => {
                secs = Some(value()?.parse::<f64>().context("--secs expects seconds")?);
                i += 2;
            }
            s if s.starts_with('-') => bail!("unknown flag {s}\n{CUT_USAGE}"),
            s => {
                files.push(PathBuf::from(s));
                i += 1;
            }
        }
    }
    let [take, out] = <[PathBuf; 2]>::try_from(files).map_err(|_| anyhow!("{CUT_USAGE}"))?;
    Ok(CutArgs {
        take,
        out,
        pair: pair.ok_or_else(|| anyhow!("--pair is needed\n{CUT_USAGE}"))?,
        from: from.ok_or_else(|| anyhow!("--from is needed\n{CUT_USAGE}"))?,
        secs: secs.ok_or_else(|| anyhow!("--secs is needed\n{CUT_USAGE}"))?,
    })
}

/// # Errors
/// Bad arguments, or a file cannot be read or written.
pub fn run_cut(args: &[String]) -> Result<()> {
    let args = parse_cut_args(args)?;
    let mut frames = Frames::open(&args.take, args.from, Some(args.secs))?;
    let layout = frames.layout;
    let (l, r) = args.pair;
    if l > layout.channels || r > layout.channels {
        bail!(
            "pair {l},{r} is outside the take's {} channels",
            layout.channels
        );
    }
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: layout.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(&args.out, spec)
        .with_context(|| format!("creating {}", args.out.display()))?;
    let mut buf = Vec::new();
    let mut written = 0_u64;
    while frames.next(4096, &mut buf)? {
        for frame in buf.chunks_exact(layout.channels) {
            w.write_sample(frame[l - 1])?;
            w.write_sample(frame[r - 1])?;
            written += 1;
        }
    }
    w.finalize()?;
    #[allow(clippy::cast_precision_loss)]
    let secs = written as f64 / f64::from(layout.sample_rate);
    println!(
        "wrote {} ({secs:.2} s of {l}+{r} from {:.2} s)",
        args.out.display(),
        args.from
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dub_timecode::signal::Generator;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dub-take-scan-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A four-channel take: timecode on 3+4 (2 s forward, then 2 s of
    /// strokes), nothing on 1+2.
    fn write_take(path: &Path) {
        let spec = hound::WavSpec {
            channels: 4,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        let mut gen = Generator::new(Format::SeratoCv02, 48_000.0);
        let mut frame = [0.0_f32; 2];
        for i in 0..4 * 48_000 {
            let t = f64::from(i) / 48_000.0;
            let rate = if t < 2.0 {
                1.0
            } else {
                2.0 * (std::f64::consts::TAU * 2.0 * (t - 2.0)).sin()
            };
            #[allow(clippy::cast_possible_truncation)]
            gen.render(&mut frame, rate, 0.3 * (rate.abs().min(1.5) as f32));
            for s in [0.0, 0.0, frame[0], frame[1]] {
                w.write_sample(s).unwrap();
            }
        }
        w.finalize().unwrap();
    }

    #[test]
    fn the_layout_comes_from_the_file_not_the_header() {
        let dir = scratch("layout");
        let path = dir.join("take.wav");
        write_take(&path);
        // A header that lies about its length, as one past 4 GB does.
        let mut bytes = std::fs::read(&path).unwrap();
        let data = bytes.windows(4).position(|w| w == b"data").unwrap();
        bytes[data + 4..data + 8].copy_from_slice(&7_u32.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        let l = layout(&mut File::open(&path).unwrap()).unwrap();
        assert_eq!((l.channels, l.sample_rate), (4, 48_000));
        assert_eq!(l.frames, 4 * 48_000);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pair_playing_then_scratching_reads_as_that() {
        let dir = scratch("rows");
        let path = dir.join("take.wav");
        write_take(&path);
        let mut frames = Frames::open(&path, 0.0, None).unwrap();
        let mut deck = PairScan::new(Format::SeratoCv02, 48_000, (3, 4));
        let mut aux = PairScan::new(Format::SeratoCv02, 48_000, (1, 2));
        let mut buf = Vec::new();
        let mut rows = Vec::new();
        let mut n = 0;
        while frames.next(BLOCK, &mut buf).unwrap() {
            deck.feed(&buf, 4);
            aux.feed(&buf, 4);
            n += 1;
            if n % 93 == 0 {
                rows.push((deck.take_row(), aux.take_row()));
            }
        }
        // Second 1: steady forward play.
        let (play, silent) = rows[1];
        assert!(play.timecode > 0.9, "{play:?}");
        assert!((play.rate - 1.0).abs() < 0.01, "{play:?}");
        assert!(
            play.alike.abs() < 0.1,
            "quadrature reads as unalike: {play:?}"
        );
        assert_eq!(play.reversals, 0);
        assert!(
            silent.level_db < -150.0 && silent.timecode < 0.01,
            "{silent:?}"
        );
        // Second 3: strokes both ways, four reversals a second.
        let (strokes, _) = rows[3];
        assert!(strokes.reversals >= 3, "{strokes:?}");
        assert!(
            strokes.rate_min < -1.0 && strokes.rate_max > 1.0,
            "{strokes:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_cut_is_that_stretch_of_that_pair() {
        let dir = scratch("cut");
        let path = dir.join("take.wav");
        let out = dir.join("cut.wav");
        write_take(&path);
        run_cut(&s(&[
            path.to_str().unwrap(),
            out.to_str().unwrap(),
            "--pair",
            "3,4",
            "--from",
            "1",
            "--secs",
            "0.5",
        ]))
        .unwrap();
        let mut r = hound::WavReader::open(&out).unwrap();
        assert_eq!(r.spec().channels, 2);
        let cut: Vec<f32> = r.samples::<f32>().map(Result::unwrap).collect();
        assert_eq!(cut.len(), 24_000 * 2);
        let mut whole = hound::WavReader::open(&path).unwrap();
        let all: Vec<f32> = whole.samples::<f32>().map(Result::unwrap).collect();
        let at = 48_000 * 4;
        assert_eq!(cut[0], all[at + 2]);
        assert_eq!(cut[1], all[at + 3]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn args_are_read() {
        let a = parse_scan_args(&s(&["t.wav", "--pairs", "1,2:3,4", "--every", "0.5"])).unwrap();
        assert_eq!(a.pairs, vec![(1, 2), (3, 4)]);
        assert!((a.every - 0.5).abs() < 1e-12);
        assert!(parse_scan_args(&s(&[])).is_err());
        assert!(parse_scan_args(&s(&["t.wav", "--pairs", "0,2"])).is_err());
        assert!(parse_cut_args(&s(&["a.wav", "b.wav", "--pair", "3,4", "--from", "1"])).is_err());
        let c = parse_cut_args(&s(&[
            "a.wav", "b.wav", "--pair", "5,6", "--from", "10", "--secs", "3",
        ]))
        .unwrap();
        assert_eq!(c.pair, (5, 6));
    }
}
