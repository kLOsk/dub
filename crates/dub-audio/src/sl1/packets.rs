//! What goes into a USB packet of the SL 1 and when it is due. No USB in
//! here, so all of it is tested without the box.

/// The one rate the box is run at. It knows 32 kHz besides.
pub(super) const RATE: u32 = 44_100;
/// The bus carries one packet per stream in each of its frames of 1 ms.
const PACKETS_A_SECOND: u32 = 1_000;
/// Stereo, 16 bit.
pub(super) const FRAME_BYTES: usize = 4;
/// Room for the longest packet there can be, 45 frames and one to spare.
pub(super) const PACKET_BYTES: usize = 46 * FRAME_BYTES;
/// A frame of the bus in nanoseconds of the Mac's clock, give or take what
/// two quartzes differ by.
const BUS_FRAME_NS: f64 = 1e6;

/// 44.1 frames do not fit a packet: nine carry 44 and the tenth 45.
#[derive(Debug, Default)]
pub(super) struct PacketSizes {
    owed: u32,
}

impl PacketSizes {
    /// Frames in the next packet.
    pub(super) fn next(&mut self) -> usize {
        self.owed += RATE;
        let whole = self.owed / PACKETS_A_SECOND;
        self.owed %= PACKETS_A_SECOND;
        whole as usize
    }
}

/// The box's samples as Dub's. `swap` exchanges left and right. Returns the
/// samples written: whole frames, as many as both sides hold.
pub(super) fn from_pcm16(packet: &[u8], swap: bool, out: &mut [f32]) -> usize {
    let mut written = 0;
    for (frame, to) in packet
        .chunks_exact(FRAME_BYTES)
        .zip(out.chunks_exact_mut(2))
    {
        let left = f32::from(i16::from_le_bytes([frame[0], frame[1]])) / 32_768.0;
        let right = f32::from(i16::from_le_bytes([frame[2], frame[3]])) / 32_768.0;
        [to[0], to[1]] = if swap { [right, left] } else { [left, right] };
        written += 2;
    }
    written
}

/// Which of the rendered channels go to the two sides of a pair; `None`
/// leaves a side silent.
pub(super) type PairSource = [Option<usize>; 2];

/// Dub's samples as the box's: one pair out of frames `channels` wide.
pub(super) fn to_pcm16(rendered: &[f32], channels: usize, from: PairSource, packet: &mut [u8]) {
    for (frame, to) in rendered
        .chunks_exact(channels)
        .zip(packet.chunks_exact_mut(FRAME_BYTES))
    {
        for (side, channel) in from.iter().enumerate() {
            let sample = channel.and_then(|c| frame.get(c)).copied().unwrap_or(0.0);
            // A NaN comes out as silence and anything too loud at full scale:
            // `as` saturates.
            #[allow(clippy::cast_possible_truncation)]
            let pcm = (sample * 32_768.0).round() as i16;
            to[side * 2..side * 2 + 2].copy_from_slice(&pcm.to_le_bytes());
        }
    }
}

/// Where the bus is in the Mac's time. Every finished packet is stamped
/// within a tenth of a millisecond as a rule, so the line through the stamps
/// is followed slowly and is steadier than any one of them.
#[derive(Debug)]
pub(super) struct BusClock {
    frame: u64,
    ns: f64,
    astray: u32,
}

impl BusClock {
    const FOLLOW: f64 = 0.005;
    const BELIEVABLE_NS: f64 = BUS_FRAME_NS;
    /// So many stamps elsewhere in a row, and it is the clock that is wrong.
    const CONVINCED: u32 = 50;

    /// `frame` began at `ns`.
    pub(super) fn new(frame: u64, ns: f64) -> Self {
        Self {
            frame,
            ns,
            astray: 0,
        }
    }

    /// When `frame` begins.
    pub(super) fn starts_at(&self, frame: u64) -> f64 {
        self.ns + frames_between(self.frame, frame) * BUS_FRAME_NS
    }

    /// The frame that is on at `ns`.
    pub(super) fn frame_at(&self, ns: f64) -> u64 {
        #[allow(clippy::cast_possible_truncation)] // a few milliseconds
        let on = ((ns - self.ns) / BUS_FRAME_NS).floor() as i64;
        self.frame.saturating_add_signed(on)
    }

    /// A packet of `frame` was finished at `ns`, when its frame was over.
    pub(super) fn finished(&mut self, frame: u64, ns: f64) {
        let begins = self.starts_at(frame + 1);
        let off = ns - begins;
        if off.abs() < Self::BELIEVABLE_NS {
            self.astray = 0;
            self.ns = begins + off * Self::FOLLOW;
        } else {
            self.astray += 1;
            self.ns = begins;
            if self.astray >= Self::CONVINCED {
                self.astray = 0;
                self.ns = ns;
            }
        }
        self.frame = frame + 1;
    }
}

#[allow(clippy::cast_precision_loss)] // 2^53 milliseconds
fn frames_between(from: u64, to: u64) -> f64 {
    if to >= from {
        (to - from) as f64
    } else {
        -((from - to) as f64)
    }
}

/// The line `frame * 1 ms + offset` the bus runs on, from looking at it a few
/// times: `looks` are the frame that was on and when. A look falls anywhere
/// into its frame, so the earliest one in its frame is nearest to the start.
pub(super) fn anchored(looks: &[(u64, f64)]) -> Option<BusClock> {
    let &(first, _) = looks.first()?;
    let begins = looks
        .iter()
        .map(|&(frame, ns)| ns - frames_between(first, frame) * BUS_FRAME_NS)
        .fold(f64::INFINITY, f64::min);
    Some(BusClock::new(first, begins))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn ten_packets_hold_441_frames() {
        let mut sizes = PacketSizes::default();
        let ten: Vec<usize> = (0..10).map(|_| sizes.next()).collect();
        assert_eq!(ten, [44, 44, 44, 44, 44, 44, 44, 44, 44, 45]);
        let an_hour: usize = (0..3_600_000).map(|_| sizes.next()).sum();
        assert_eq!(an_hour, 44_100 * 3_600);
    }

    #[test]
    #[allow(clippy::float_cmp)] // 16 bits fit an f32 to the last one
    fn a_pair_comes_in_with_its_sides_where_they_belong() {
        let packet: Vec<u8> = [16_384_i16, -32_768, 0, 8_192]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let mut out = [9.0; 6];
        assert_eq!(from_pcm16(&packet, false, &mut out), 4);
        assert_eq!(out, [0.5, -1.0, 0.0, 0.25, 9.0, 9.0]);
        assert_eq!(from_pcm16(&packet, true, &mut out), 4);
        assert_eq!(out[..4], [-1.0, 0.5, 0.25, 0.0]);
    }

    #[test]
    fn each_deck_goes_out_on_its_own_pair() {
        // One frame, four channels wide: deck A, then deck B.
        let rendered = [0.5, -0.5, 0.25, -0.25];
        let mut packet = [0_u8; FRAME_BYTES];
        to_pcm16(&rendered, 4, [Some(2), Some(3)], &mut packet);
        assert_eq!(i16::from_le_bytes([packet[0], packet[1]]), 8_192);
        assert_eq!(i16::from_le_bytes([packet[2], packet[3]]), -8_192);
        to_pcm16(&rendered, 4, [None, Some(0)], &mut packet);
        assert_eq!(i16::from_le_bytes([packet[0], packet[1]]), 0);
        assert_eq!(i16::from_le_bytes([packet[2], packet[3]]), 16_384);
    }

    #[test]
    fn too_loud_is_full_scale_and_nonsense_is_silence() {
        let mut packet = [0_u8; 2 * FRAME_BYTES];
        to_pcm16(
            &[1.5, -1.5, f32::NAN, 1.0],
            2,
            [Some(0), Some(1)],
            &mut packet,
        );
        let pcm: Vec<i16> = packet
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(pcm, [i16::MAX, i16::MIN, 0, i16::MAX]);
    }

    proptest! {
        /// In and out again is the same sample, which is what a record played
        /// through Dub (THRU) needs.
        #[test]
        fn a_sample_survives_the_way_in_and_out(l in any::<i16>(), r in any::<i16>()) {
            let packet = [l.to_le_bytes(), r.to_le_bytes()].concat();
            let mut dub = [0.0; 2];
            from_pcm16(&packet, false, &mut dub);
            let mut back = [0_u8; FRAME_BYTES];
            to_pcm16(&dub, 2, [Some(0), Some(1)], &mut back);
            prop_assert_eq!(packet, back.to_vec());
        }
    }

    /// The stamps the box's packets came with on 2027-01-01: some tens of
    /// microseconds late, up to 144.
    fn stamp_noise(k: u64) -> f64 {
        match k % 100 {
            0 => 144e3,
            n if n % 7 == 0 => 30e3,
            _ => 0.0,
        }
    }

    #[test]
    fn the_clock_is_steadier_than_its_stamps_and_follows_another_quartz() {
        // 60 parts per million fast, for ten minutes.
        let frame_ns = 1e6 * (1.0 - 60e-6);
        let mut clock = BusClock::new(1_000, 5e9);
        let mut worst: f64 = 0.0;
        for k in 0..600_000_u64 {
            #[allow(clippy::cast_precision_loss)]
            let truth = 5e9 + (k + 1) as f64 * frame_ns;
            clock.finished(1_000 + k, truth + stamp_noise(k));
            if k > 5_000 {
                worst = worst.max((clock.starts_at(1_001 + k) - truth).abs());
            }
        }
        assert!(worst < 30e3, "off by {worst} ns");
    }

    #[test]
    fn one_wild_stamp_is_ignored_and_fifty_are_believed() {
        let mut clock = BusClock::new(0, 0.0);
        clock.finished(0, 40e6);
        assert!((clock.starts_at(1) - 1e6).abs() < 1.0);
        for k in 1..60 {
            #[allow(clippy::cast_precision_loss)]
            clock.finished(k, (k + 1) as f64 * 1e6 + 40e6);
        }
        assert!((clock.starts_at(60) - 100e6).abs() < 1.0);
    }

    #[test]
    fn a_few_looks_find_where_the_frames_begin() {
        // Frame 7 began at 50 ms; the looks fall into their frames.
        let looks = [(7, 50.6e6), (8, 51.9e6), (9, 52.02e6), (11, 54.4e6)];
        let clock = anchored(&looks).expect("looks");
        assert!((clock.starts_at(7) - 50.02e6).abs() < 1.0);
        assert_eq!(clock.frame_at(50.5e6), 7);
        assert_eq!(clock.frame_at(53.5e6), 10);
        assert_eq!(clock.frame_at(49.5e6), 6);
        assert!(anchored(&[]).is_none());
    }
}
