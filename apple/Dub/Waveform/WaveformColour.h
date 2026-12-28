//
//  WaveformColour.h
//  Dub
//
//  What a sound looks like: one function for the strips and for the record a
//  Quick Scratch puts on the deck, so the same hit has the same colour on
//  both.
//

#pragma once

#include <metal_stdlib>
using namespace metal;

/// Low, middle and high out of a colour slot's eight bands (`b0` lowest).
static inline float3 waveformBands(float b0, float b1, float b2, float b3,
                                   float b4, float b5, float b6, float b7) {
    return float3(max(b0, b1),
                  max(max(max(b2, b3), b4), b5 * 0.92),
                  max(max(b5 * 0.35, b6), b7));
}

/// Brightness comes from the column's loudest band; hue
/// comes from a **calibrated** low/mid/high comparison.
///
/// The calibration is not cosmetic. `dub-spectral`'s RMS-over-log-
/// magnitude bands are structurally bass-heavy: on "Potential
/// Victims" at 1:24-1:28, the raw grouped max classifier produced
/// low/mid/high winners of 338/7/0. Serato shows obvious mid/high
/// colour in the same region, so the renderer must whiten the
/// groups before deciding hue. The bias/gain below is a compressed-
/// domain equal-loudness correction for this analysis path.
///
/// `bands` as they are stored, `columnPeak` the loudest sample there, `lift`
/// the natural log of the gain that brings this music to the level the
/// colours are tuned for (`peaksColourGain`).
static inline float3 waveformColour(float3 bands, float columnPeak, float lift) {
    // The bands arrive as `ln(1 + λ·|X|)`. Taking the 1 out leaves a true
    // logarithm, where turning the music up is an addition: every record
    // is brought to one level here, so how it was mastered no longer
    // decides its colours (`colourLift`).
    const float3 raw = log(max(exp(max(bands, 0.0)) - 1.0, 1e-3)) + lift;
    const float rawMax = max(max(raw.x, raw.y), raw.z);
    const float peak = columnPeak * exp(lift);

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

    return saturate(hue * brightness);
}
