//
//  Shaders.metal
//  Dub
//
//  Serato-faithful main-waveform shader.
//
//  This is a deliberate, audited reset from M10's HDR / bloom /
//  onset-confidence / chroma-desat / kick-prominence / RMS-body /
//  djLandmarks stack down to the reference algorithm Mixxx ships
//  (commit 358662d, Oct 2025) which itself mirrors what Serato has
//  done since Scratch Live. The look it produces is:
//
//      height(x) = max broadband peak over the pixel column
//      hue(x)    = R = lowPeak  · low.r + midPeak · mid.r + highPeak · high.r
//                  G = lowPeak  · low.g + midPeak · mid.g + highPeak · high.g
//                  B = lowPeak  · low.b + midPeak · mid.b + highPeak · high.b
//                  → normalise so max(R, G, B) == 1
//
//  Bands map onto Serato-style colour anchors — *not* the pure RGB
//  primaries Mixxx's stock skin uses. The reason is human-readable
//  band-mix discrimination:
//
//      Pure RGB primaries: bass + mid → yellow (R + G), bass + high
//      → magenta, mid + high → cyan. Because almost every musical
//      sample has measurable energy in *both* bass and mid, the
//      pixel column lands on yellow-orange the overwhelming
//      majority of the time. Sections with very different spectral
//      content end up rendering as visually-similar warm hues —
//      the eye can't tell a kick-only break apart from a kick +
//      snare drop.
//
//      Serato's anchors are chosen so the *pairwise mixes* stay
//      readable without letting bass + mid collapse into the old
//      yellow wash. Low stays warm red/orange; mid/presence is
//      green (guitar/string/vocal body); high is blue/cyan.
//
//          low  = (1.00, 0.30, 0.05)  warm orange-red  (kick / bass)
//          mid  = (0.10, 0.95, 0.28)  green            (guitar / string / vocal body)
//          high = (0.18, 0.62, 1.00)  cyan-blue         (hats / cymbals / air)
//
//      Equal-energy broadband peaks still trend toward white because
//      all three anchors contribute different channels; quiet columns
//      are separately desaturated by broadband peak amplitude below.
//
//  **Critical:** `dub-spectral` log-compresses every FFT bin via
//  `ln(1 + λ · |X|)` with `λ = 1000` *before* the per-band RMS, so
//  the band values arriving here are perceptual loudness values,
//  not linear amplitudes. Because the decimator stores
//  `sqrt(mean(log_mag²))`, the transform is not invertible with a
//  plain `exp()` in the shader:
//
//      exp(sqrt(mean(log(x)²))) != mean(x)
//
//  That bad inverse was the "all white" bug: it expanded loud
//  perceptual values back into huge pseudo-linear amplitudes and
//  every colour channel clipped. The fragment stage below instead
//  uses the compressed values directly, with separate handling for
//  brightness (how loud the column is) and chroma (which bands rise
//  above the column's shared broadband floor).
//
//  Bands come from `dub-spectral`'s 8 log-spaced RMS bands aggregated
//  into 3 (max-of-band-in-group, matching Mixxx's per-pixel max):
//      bass = max(b0, b1)
//      mid  = max(b2, b3, b4, b5)
//      high = max(b6, b7)
//
//  Height comes from the broadband `PeakChunk` min/max — the envelope
//  is the geometry, the colour is the fragment.
//
//  Geometry: one triangle strip of `2 × columns` vertices, from the
//  oldest slice on screen to the newest. Every drawn column is the
//  loudest of `chunksPerColumn` raw chunks (the max a pixel column needs
//  so it does not comb), and lies where the middle of its audio belongs
//  on the time axis (`StripAxis`), the same scale the grid lines use.
//
//  Vertical layout (PRD §9.1 — the Performance default): the play line
//  at y = +0.5, what has played above it, what is coming below.
//
//  Horizontal layout (Prep mode, M10.8) flips time onto the x-axis;
//  the renderer flags this via `Uniforms.orientation` and the vertex
//  swap is the only difference.
//

#include <metal_stdlib>
using namespace metal;

/// Per-frame uniforms. Field order + types must match
/// `WaveformRenderer.WaveformUniforms` exactly — `memcpy`'d each
/// frame from the host with no padding adjustment.
struct Uniforms {
    /// The first drawn column's first chunk, on the track's own index:
    /// below zero in the lead-in.
    int firstChunk;
    /// Drawn columns in the strip.
    uint columns;
    /// Raw chunks folded into one drawn column. ≥ 1.
    uint chunksPerColumn;
    /// Raw chunks per colour slot: a ratio of the two decimators, so it
    /// is the same whatever rate the track or the interface runs at.
    uint chunksPerBand;
    /// How many chunks and colour slots there are. A column outside
    /// `[0, peaksLen)` is empty groove and draws as silence whatever its
    /// ring slot holds: the ring is never cleared between sources, so
    /// those slots keep the last track's peaks, or THRU's.
    uint peaksLen;
    uint bandsLen;
    /// The middle of the first column, in chunks from the play line, and
    /// how far a chunk is in clip space.
    float firstColumnCentre;
    float ndcPerChunk;
    /// Amplitude scale in NDC. 0.95 leaves a small gutter so peaks
    /// don't kiss the deck-column edge.
    float yScale;
    /// The natural log of the gain that brings this music to the level
    /// the colours are tuned for (`dub_peaks::colour_gain`).
    float colourLift;
    /// 0 = vertical (time→y), 1 = horizontal (time→x).
    uint orientation;
};

/// Ring sizes, `WaveformRenderer.chunkCapacity` / `bandChunkCapacity`.
/// Powers of two, so the mask also wraps an index below zero.
constant uint chunkRingMask = 1048576u - 1u;
constant uint bandRingMask = 131072u - 1u;

/// Whether a chunk index is on the track.
static inline bool chunkOnTrack(int global, uint len) {
    return global >= 0 && uint(global) < len;
}

/// One element of the broadband-peak ring. CPU-side
/// `PeakChunkLayout` mirror — 12 bytes, no padding.
struct PeakChunk {
    float minSample;
    float maxSample;
    float rms;
};

/// One element of the band-peak ring. CPU-side `BandPeakChunkLayout`
/// mirror — 32 bytes (8 × f32 band RMS).
struct BandPeakChunk {
    float b0; float b1; float b2; float b3;
    float b4; float b5; float b6; float b7;
};

struct VertexOut {
    float4 position [[position]];
    /// Aggregated low / mid / high band peaks for this chunk.
    /// Linear, raw — no smoothing, no normalisation. The fragment
    /// stage mixes them into RGB.
    float3 bands;
    /// Aggregated sub-bass band (`b0`, ≈ 43-86 Hz at 44.1 kHz).
    /// Used only for Serato-style quiet greying: quiet columns
    /// should recede when they are sub-bass/rumble, not when they
    /// contain audible midrange instruments.
    float subBass;
    /// Aggregated broadband peak amplitude for this drawn column.
    /// This is the same peak envelope that drives geometry height,
    /// surfaced to the fragment stage so quiet columns can be
    /// desaturated without confusing "quiet" with "low frequency."
    float peak;
};

/// The loudest sample either side of zero in the column starting at
/// `first`, as `(above, below)`. Chunks off the track count as silence.
static inline float2 columnPeak(int first, constant Uniforms& u, constant PeakChunk* chunks) {
    float2 peak = float2(0.0);
    for (int i = 0; i < int(u.chunksPerColumn); ++i) {
        if (!chunkOnTrack(first + i, u.peaksLen)) { continue; }
        const PeakChunk pc = chunks[uint(first + i) & chunkRingMask];
        peak = max(peak, float2(pc.maxSample, fabs(pc.minSample)));
    }
    return peak;
}

/// How far across the lane a sample value reaches.
///
/// The ends of the range are bent, the middle is as decoded. Quiet: a
/// break or a fade at a twentieth of full scale was a thread of a few
/// pixels, so small values are lifted (0.05 draws as 0.10; silence stays
/// silence). Loud: a limited master sits at full scale almost everywhere
/// and drew as a solid block, so above the knee it closes in on the
/// gutter instead. Same for every song, whatever its level.
static inline float laneReach(float sample, float ceiling) {
    const float lifted = sample + 0.10 * max(1.0 - sample, 0.0) * sample / (sample + 0.04);
    const float knee = 0.55;
    if (lifted <= knee) { return lifted; }
    const float range = ceiling - knee;
    const float over = lifted - knee;
    return min(knee + range * (over / (over + range)), 1.0);
}

/// Vertex shader. Two vertices per column at the middle of its audio:
/// even `vid` = `-min` edge, odd `vid` = `+max` edge. Triangle strip
/// topology stitches them into a continuous envelope.
vertex VertexOut waveformVertex(uint vid                       [[vertex_id]],
                                constant Uniforms& u           [[buffer(0)]],
                                constant PeakChunk* chunks     [[buffer(1)]],
                                constant BandPeakChunk* bands  [[buffer(2)]]) {
    VertexOut out;
    const int column = int(vid >> 1u);
    const bool isMaxEdge = (vid & 1u) == 1u;
    const int agg = int(u.chunksPerColumn);
    const int first = u.firstChunk + column * agg;

    // Each column holds ~3 ms of audio, so neighbours differ wildly and
    // the outline reads as sticks of different heights. A ¼ ½ ¼ average
    // over the neighbours joins them into one shape and keeps the hits.
    const float2 envelope = 0.25 * columnPeak(first - agg, u, chunks)
                          + 0.50 * columnPeak(first, u, chunks)
                          + 0.25 * columnPeak(first + agg, u, chunks);
    out.peak = max(envelope.x, envelope.y);

    // The colour slot whose analysis window is centred nearest the middle
    // of the column. Slot k listens to two slots' worth of samples from
    // its own start, so its centre is at `(k + 1) × chunksPerBand`.
    //
    // Counted in chunks, not samples: this went through the *interface's*
    // sample rate once, and rounding a 44.1 kHz track's chunk to 70 of
    // its 48 kHz samples read the colour 0.5 % too far along — 1.3 s
    // late, four minutes into a song (found 2026-12-27).
    const int perBand = max(int(u.chunksPerBand), 1);
    const int twice = 2 * first + agg - perBand;
    const int slot = min(twice > 0 ? twice / (2 * perBand) : 0, int(u.bandsLen) - 1);
    // Off either end the nearest slot stands in: those columns have no
    // height, and a colour of their own would only bleed into the first
    // or last one that has.
    if (slot >= 0) {
        const BandPeakChunk bc = bands[uint(slot) & bandRingMask];
        out.bands = float3(max(bc.b0, bc.b1),
                           max(max(max(bc.b2, bc.b3), bc.b4), bc.b5 * 0.92),
                           max(max(bc.b5 * 0.35, bc.b6), bc.b7));
        out.subBass = bc.b0;
    } else {
        out.bands = float3(0.0);
        out.subBass = 0.0;
    }

    const float ampNDC = isMaxEdge
        ? laneReach(envelope.x, u.yScale) : -laneReach(envelope.y, u.yScale);
    const float timeNDC =
        0.5 - (u.firstColumnCentre + float(column * agg)) * u.ndcPerChunk;

    // Vertical (default) puts time on y, amplitude on x, the play line at
    // y = +0.5. Horizontal turns it by 90°: the past on the left, the
    // play line at x = -0.5, the `+max` edge up.
    out.position = u.orientation == 0u
        ? float4(ampNDC, timeNDC, 0.0, 1.0)
        : float4(-timeNDC, ampNDC, 0.0, 1.0);
    return out;
}

/// Fragment shader. Brightness comes from the column's loudest band; hue
/// comes from a **calibrated** low/mid/high comparison.
///
/// The calibration is not cosmetic. `dub-spectral`'s RMS-over-log-
/// magnitude bands are structurally bass-heavy: on "Potential
/// Victims" at 1:24-1:28, the raw grouped max classifier produced
/// low/mid/high winners of 338/7/0. Serato shows obvious mid/high
/// colour in the same region, so the renderer must whiten the
/// groups before deciding hue. The bias/gain below is a compressed-
/// domain equal-loudness correction for this analysis path.
fragment float4 waveformFragment(VertexOut in [[stage_in]],
                                 constant Uniforms& u [[buffer(0)]]) {
    // The bands arrive as `ln(1 + λ·|X|)`. Taking the 1 out leaves a true
    // logarithm, where turning the music up is an addition: every record
    // is brought to one level here, so how it was mastered no longer
    // decides its colours (`colourLift`).
    const float3 raw = log(max(exp(max(in.bands, 0.0)) - 1.0, 1e-3)) + u.colourLift;
    const float rawMax = max(max(raw.x, raw.y), raw.z);
    const float peak = in.peak * exp(u.colourLift);

    // Strong music lands around 8-12, a quiet break around 4-6. Anything
    // that sounds is drawn at least at `quietFloor`: a waveform the DJ
    // cannot see is not there.
    const float quietFloor = 0.42;
    const float brightness = mix(quietFloor, 1.0, smoothstep(3.0, 11.0, rawMax))
        * smoothstep(-2.0, 1.0, rawMax);

    // Serato-faithful anchors. After moving the 1.5-3.3 kHz
    // presence band (`b5`) into mid, guitars/strings and many vocal
    // consonants should read green, while true top-end (`b6-b7`)
    // stays cyan/blue.
    const float3 lowColor  = float3(1.00, 0.12, 0.24);
    const float3 midColor  = float3(0.08, 0.94, 0.22);
    const float3 highColor = float3(0.58, 0.36, 1.00);

    // Equal-loudness calibration in the compressed domain. These
    // numbers are deliberately offsets, not multipliers alone: a
    // constant broadband hip-hop loop raises the low band by about
    // two log-loudness units over mid and four over high before
    // there is any useful colour information. Subtract that fixed
    // bias first, then give high a modest gain so hats/brilliance
    // can win instead of just tinting red.
    const float3 bandBias = float3(9.45, 7.75, 5.75);
    const float3 bandGain = float3(1.00, 0.82, 1.00);
    float3 over = raw - bandBias;
    // A passage below every threshold used to come out colourless. It is
    // the same music with the fader down: lift all three alike until the
    // strongest stands `quietChroma` clear, and it keeps its colours.
    const float quietChroma = 1.0;
    over += max(quietChroma - max(max(over.x, over.y), over.z), 0.0);
    float3 calibrated = max(over * bandGain, float3(0.0));

    // Loud, short columns with real low-band content are usually
    // kicks. Give those a modest low-band push so kick transients
    // stay pink/red instead of being pulled green by the broad
    // mid/presence bucket. Quiet strings/guitars do not trigger
    // this because their broadband peak is low and their low band
    // is weak.
    const float kickPush =
        smoothstep(0.18, 0.42, peak) * smoothstep(0.25, 1.10, calibrated.x);
    calibrated.x *= mix(1.0, 1.35, kickPush);
    calibrated.y *= mix(1.0, 0.78, kickPush);
    const float chromaMax = max(max(calibrated.x, calibrated.y), calibrated.z);
    const float3 weights = pow(saturate(calibrated / max(chromaMax, 1e-6)), float3(1.45));
    const float3 mixRgb = weights.x * lowColor
                        + weights.y * midColor
                        + weights.z * highColor;
    const float3 hue = mixRgb / max(max(max(mixRgb.r, mixRgb.g), mixRgb.b), 1e-6);

    return float4(saturate(hue * brightness), 1.0);
}

// MARK: - Beat grid (B-24 Metal pass)

/// Per-vertex data for beat-grid tick quads. Positions are already
/// in clip-space NDC; the vertex shader is a passthrough.
///
/// **M11d.6 round 15 — analytic anti-aliasing.** The original
/// shader returned a flat colour and relied on the quad's
/// geometric edges + MSAA 4× resolve to soften the line. That
/// breaks down when the line is moving faster than its own
/// width on a 60 Hz panel: each frame's "lit region" lands at a
/// different *integer-rounded* pixel set, with a visible gap
/// between consecutive frame positions that the eye reads as
/// "1 px jumps left/right" (sub-logical-pixel lines) or "the
/// grid line ghost-flashes" (super-logical-pixel lines).
///
/// The fix is to decouple the *visible* line width from the
/// *rasterised quad* width. The quad is widened on the host
/// side by 1 px in NDC so the shader has a fade region to
/// work in. The host writes a signed time-axis offset to
/// `signedTimeAxisDistNDC` on each vertex; that varies linearly
/// across the quad along the time axis (constant in the cross
/// axis). The fragment shader uses screen-space derivatives
/// (`fwidth`) to convert NDC distance to *pixels*, and applies
/// a `smoothstep` falloff that produces sub-pixel-perfect
/// coverage at every fractional line position. Combined with
/// MSAA 4×, the line's visible centre advances continuously
/// regardless of integer pixel boundaries.
struct BeatGridVertex {
    float2 position;
    float4 color;
    /// Signed distance from the line's time-axis centre, in
    /// NDC units. Varies linearly across the quad along the
    /// time axis (constant in the cross axis). Reaches
    /// ±`quadHalfNDC` at the quad's edges.
    float signedTimeAxisDistNDC;
    /// Half of the *visible* (post-AA) line width, in NDC. The
    /// alpha falloff starts where `|dist| > visibleHalfNDC`.
    /// Always ≤ `quadHalfNDC`.
    float visibleHalfNDC;
};

struct BeatGridVertexOut {
    float4 position [[position]];
    float4 color;
    float signedTimeAxisDistNDC;
    float visibleHalfNDC;
};

vertex BeatGridVertexOut beatGridVertex(uint vid [[vertex_id]],
                                        constant BeatGridVertex* verts [[buffer(0)]]) {
    BeatGridVertexOut out;
    out.position = float4(verts[vid].position, 0.0, 1.0);
    out.color = verts[vid].color;
    out.signedTimeAxisDistNDC = verts[vid].signedTimeAxisDistNDC;
    out.visibleHalfNDC = verts[vid].visibleHalfNDC;
    return out;
}

fragment float4 beatGridFragment(BeatGridVertexOut in [[stage_in]]) {
    // Analytical line-edge AA. `dist` is the absolute
    // NDC-space distance from this fragment to the line's
    // centre on the time axis. `fwidth` is the change in
    // `signedTimeAxisDistNDC` between adjacent fragments —
    // i.e. one pixel's worth of NDC distance — so the
    // smoothstep transition spans exactly 1 pixel regardless
    // of viewport size, orientation, or per-deck zoom level.
    // The MSAA pass on top of this gives a further factor of
    // 4 sub-pixel positions for the resolve, which lands the
    // line centre at the precise fractional position requested
    // by the host every frame.
    float dist = abs(in.signedTimeAxisDistNDC);
    float aa = fwidth(in.signedTimeAxisDistNDC);
    float alpha = 1.0 - smoothstep(in.visibleHalfNDC - 0.5 * aa,
                                    in.visibleHalfNDC + 0.5 * aa,
                                    dist);
    return float4(in.color.rgb, in.color.a * alpha);
}
