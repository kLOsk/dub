//
//  ScratchRecord.metal
//  Dub
//
//  The record a Quick Scratch puts on the deck, and the scratch written down
//  beside it (`ScratchRecordRenderer`, `ScratchLineRenderer`).
//
//  Both are drawn in points: the drawing Daniel approved (2026-12-28) is
//  measured in them.
//

#include <metal_stdlib>
#include "../Waveform/WaveformColour.h"
using namespace metal;

/// A triangle over the whole view; the picture is in the fragment.
vertex float4 scratchWholeView(uint vid [[vertex_id]]) {
    return float4(vid == 1u ? 3.0 : -1.0, vid == 2u ? 3.0 : -1.0, 0.0, 1.0);
}

/// How much of a pixel lies inside an edge, `inside` points into it.
static inline float cover(float inside, float pointsPerPixel) {
    return saturate(inside / pointsPerPixel + 0.5);
}

// MARK: - The record

/// `ScratchRecordRenderer.Uniforms`.
struct RecordUniforms {
    float2 size;
    float pointsPerPixel;
    float radius;
    /// Where the needle is, in seconds of the record. On one that comes
    /// round, within its first round.
    float playhead;
    /// How far the platter is turned from where the marker was under the
    /// needle, in turns.
    float turned;
    float turnSecs;
    /// 0 for a record that plays once.
    float roundSecs;
    float soundSecs;
    float chunkSecs;
    float colourLift;
    uint chunks;
    uint bandSlots;
    uint chunksPerBand;
    /// Whether the sound starts at the marker this time round.
    uint markerIsStart;
    float markerWide;
    /// 0 on a pad: a record of 44 points, with no needle over it.
    uint onTheDeck;
};

/// `ScratchPrint.Column`: how far the print reaches here, 0…1, and the
/// loudest sample.
struct PrintColumn {
    float reach;
    float peak;
};

struct PrintBands {
    float b0; float b1; float b2; float b3;
    float b4; float b5; float b6; float b7;
};

constant float3 kVinyl = float3(5, 5, 6) / 255.0;
constant float3 kRim = float3(58, 62, 71) / 255.0;
constant float3 kMarker = float3(255, 180, 92) / 255.0;
constant float3 kNeedle = float3(240, 232, 216) / 255.0;
constant float3 kHole = float3(11, 12, 15) / 255.0;

/// Light standing on the grooves: two soft wedges across from each other,
/// still while the record turns.
static inline float sheen(float2 at) {
    const float a = fract((atan2(at.y, at.x) - 0.5) / (2.0 * M_PI_F) + 1.0);
    const float half_ = fract(a * 2.0) * 0.5;
    return 0.1 * saturate(min(half_ / 0.06, (0.13 - half_) / 0.07));
}

/// A `width`-wide arrowhead whose base is at `y`, `length` towards `down`.
static inline float arrowhead(float2 at, float y, float down, float pointsPerPixel) {
    const float along = (at.y - y) * down;
    const float half_ = 8.0 * (1.0 - along / 10.0);
    return cover(along, pointsPerPixel) * cover(10.0 - along, pointsPerPixel)
        * cover((half_ - fabs(at.x)) * 0.78, pointsPerPixel);
}

fragment float4 scratchRecordFragment(float4 position [[position]],
                                      constant RecordUniforms& u [[buffer(0)]],
                                      constant PrintColumn* print [[buffer(1)]],
                                      constant PrintBands* bands [[buffer(2)]],
                                      texture2d<float> label [[texture(0)]]) {
    constexpr sampler smooth_(filter::linear, mip_filter::linear, address::clamp_to_edge);
    const float px = u.pointsPerPixel;
    // Points from the middle of the record, y down.
    const float2 at = position.xy * px - 0.5 * u.size;
    const float r = length(at);
    const float R = u.radius;
    // `ScratchLabel.share`.
    const float lab = 0.36 * R;

    float3 ink = kVinyl;
    // Grooves and the light on them, over the part with sound.
    const float groove = fabs(fract((r - lab - 5.0) / 3.1 + 0.5) - 0.5) * 3.1;
    const bool grooved = u.onTheDeck != 0u && r > lab + 4.0 && r < R - 4.0;
    ink += (grooved ? 0.045 : 0.0) * cover(0.3 - groove, px);
    ink = mix(ink, float3(1.0), sheen(at));
    ink = mix(ink, kRim, cover(0.5 - fabs(r - R + 0.5), px));

    // The sound, printed round the record. Its seconds go anticlockwise from
    // the needle at the top, because the record turns clockwise under it.
    const float turn = atan2(-at.x, -at.y) / (2.0 * M_PI_F);
    float t = u.playhead + turn * u.turnSecs;
    if (u.roundSecs > 0.0) { t -= floor(t / u.roundSecs) * u.roundSecs; }
    if (t >= 0.0 && t < u.soundSecs && u.chunks > 1u) {
        const float x = clamp(t / u.chunkSecs - 0.5, 0.0, float(u.chunks - 1u));
        const uint i = min(uint(x), u.chunks - 2u);
        const float reach = mix(print[i].reach, print[i + 1u].reach, x - float(i));
        const float high = max(0.6, reach * 0.255 * R);
        const float on = cover(high - fabs(r - 0.695 * R), px);
        if (on > 0.0) {
            const int perBand = max(int(u.chunksPerBand), 1);
            const int twice = 2 * int(x) + 1 - perBand;
            const int slot = min(twice > 0 ? twice / (2 * perBand) : 0, int(u.bandSlots) - 1);
            float3 colour = float3(0.6);
            if (slot >= 0) {
                const PrintBands b = bands[slot];
                colour = waveformColour(
                    waveformBands(b.b0, b.b1, b.b2, b.b3, b.b4, b.b5, b.b6, b.b7),
                    print[i].peak, u.colourLift);
            }
            ink = mix(ink, colour, on);
        }
    }

    // What turns with the platter: the marker and the label.
    const float angle = u.turned * 2.0 * M_PI_F;
    const float2 own = float2(at.x * cos(angle) + at.y * sin(angle),
                              at.y * cos(angle) - at.x * sin(angle));
    if (own.y < 0.0) {
        const float up = -own.y;
        const float out = saturate((up - lab) / (R - lab));
        const float wide = mix(0.72, 1.0, out) * u.markerWide;
        const float along = min(up - lab + 1.0, R - 1.5 - r);
        const float across = min(own.x, wide - own.x);
        if (u.markerIsStart != 0u) {
            ink = mix(ink, kMarker, cover(min(along, across), px));
        } else {
            const float dash = cover(2.0 - fabs(fract(up / 8.0) * 8.0 - 4.0), px);
            const float outline = cover(0.75 - fabs(across), px) * cover(along, px) * dash;
            ink = mix(ink, kMarker, 0.5 * outline);
        }
    }
    const float onLabel = cover(lab - r, px);
    if (onLabel > 0.0) {
        const float3 paper = label.sample(smooth_, own / (2.0 * lab) + 0.5).rgb;
        ink = mix(ink, paper, onLabel);
    }
    ink = mix(ink, kHole, cover((u.onTheDeck != 0u ? 4.0 : 1.5) - r, px));

    // The needle, as the strips draw their play line. Outside the record
    // there is only that: the column shows through.
    const float on = cover(R - r, px);
    if (u.onTheDeck == 0u) { return float4(ink * on, on); }
    const float needle = cover(1.0 - fabs(at.x), px)
        * cover(-at.y - lab - 4.0, px);
    const float line = max(needle, max(arrowhead(at, -R - 0.5, 1.0, px),
                                       arrowhead(at, -lab - 4.0, -1.0, px)));
    return float4(mix(ink * on, kNeedle, line), max(on, line));
}

// MARK: - The scratch line

/// `ScratchLineRenderer.Uniforms`.
struct LineUniforms {
    float2 size;
    float pointsPerPixel;
    /// Beats across, 0 with no tune to count by.
    uint beats;
    /// Where the bar is, 0…1.
    float now;
    /// The height of the sound's start, from the top.
    float startLine;
    /// The strip along the foot with the beats' numbers.
    float foot;
    float pad;
    float4 tint;
};

/// The lines and numbers behind the scratch. `digits` holds 1…8 side by side.
fragment float4 scratchLineGround(float4 position [[position]],
                                  constant LineUniforms& u [[buffer(0)]],
                                  texture2d<float> digits [[texture(0)]]) {
    constexpr sampler smooth_(filter::linear, address::clamp_to_zero);
    const float px = u.pointsPerPixel;
    const float2 at = position.xy * px;
    const float body = u.size.y - u.foot;
    float3 ink = float3(11, 12, 15) / 255.0;
    if (u.beats > 0u) {
        const float wide = u.size.x / float(u.beats);
        const uint beat = min(uint(max(at.x, 0.0) / wide), u.beats - 1u);
        const uint nowBeat = min(uint(u.now * float(u.beats)), u.beats - 1u);
        const float x = at.x - float(beat) * wide;
        const bool lit = beat == nowBeat;
        if (at.y < body) {
            ink = mix(ink, float3(28, 31, 38) / 255.0, cover(0.5 - fabs(x - 0.5 * wide), px));
            const float3 line = beat == 0u ? u.tint.rgb * 0.55 : float3(43, 47, 56) / 255.0;
            ink = mix(ink, line, cover(0.5 - fabs(x - 0.5), px));
        } else {
            if (lit) { ink = beat == 0u ? u.tint.rgb : float3(54, 58, 68) / 255.0; }
            const float2 cell = float2((x - 4.0) / 11.0, (at.y - body) / u.foot);
            if (cell.x > 0.0 && cell.x < 1.0 && beat < 8u) {
                const float on = digits.sample(
                    smooth_, float2((float(beat) + cell.x) / 8.0, cell.y)).r;
                const float3 number = lit
                    ? (beat == 0u ? float3(16, 18, 22) : float3(230, 232, 236)) / 255.0
                    : float3(144, 153, 163) / 255.0;
                ink = mix(ink, number, on);
            }
        }
    }
    if (at.y < body) {
        const float dash = cover(1.0 - fabs(fract(at.x / 5.0) * 5.0 - 1.0), px);
        ink = mix(ink, u.tint.rgb * 0.55, cover(0.5 - fabs(at.y - u.startLine), px) * dash);
        ink = mix(ink, kNeedle, cover(0.5 - fabs(at.x - u.now * u.size.x), px));
    }
    return float4(ink, 1.0);
}

/// `ScratchLineRenderer.Stroke`: a round-ended line from `a` to `b`.
struct Stroke {
    float2 a;
    float2 b;
    float halfWidth;
    float pad;
    float2 pad2;
    float4 colour;
};

struct StrokeOut {
    float4 position [[position]];
    float2 at;
    float2 a [[flat]];
    float2 b [[flat]];
    float halfWidth [[flat]];
    float4 colour [[flat]];
};

vertex StrokeOut scratchStrokeVertex(uint vid [[vertex_id]], uint iid [[instance_id]],
                                     constant LineUniforms& u [[buffer(0)]],
                                     constant Stroke* strokes [[buffer(1)]]) {
    const Stroke s = strokes[iid];
    const float room = s.halfWidth + u.pointsPerPixel;
    const float2 low = min(s.a, s.b) - room;
    const float2 high = max(s.a, s.b) + room;
    const float2 at = float2(vid & 1u ? high.x : low.x, vid & 2u ? high.y : low.y);
    StrokeOut out;
    out.position = float4(at.x / u.size.x * 2.0 - 1.0, 1.0 - at.y / u.size.y * 2.0, 0.0, 1.0);
    out.at = at;
    out.a = s.a;
    out.b = s.b;
    out.halfWidth = s.halfWidth;
    out.colour = s.colour;
    return out;
}

/// Laid down by the brightest (`max`), so a faded line has no dots where its
/// pieces meet.
fragment float4 scratchStrokeFragment(StrokeOut in [[stage_in]],
                                      constant LineUniforms& u [[buffer(0)]]) {
    const float2 along = in.b - in.a;
    const float where = saturate(dot(in.at - in.a, along) / max(dot(along, along), 1e-6));
    const float away = length(in.at - in.a - along * where);
    const float on = cover(in.halfWidth - away, u.pointsPerPixel)
        * cover(u.size.y - u.foot - in.at.y, u.pointsPerPixel);
    return float4(in.colour.rgb * in.colour.a * on, 1.0);
}
