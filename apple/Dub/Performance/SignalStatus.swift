//
//  SignalStatus.swift
//  Dub
//
//  What the signal panel says about a deck's control record, in the
//  DJ's words: one state, one line of advice, levels in dB. Pure, so the
//  rules are tested rather than eyeballed (`SignalStatusTests`).
//
//  The panel used to print the decoder's own numbers — CONFIDENCE 0.00,
//  AMPLITUDE 0.000 — which answer a question nobody at a gig asks. The
//  one they ask is "is my needle and cable all right, and is it locked?"
//  (redesign, 2026-11-15; canvas "Dub Signal Panel").
//

import DubCore
import SwiftUI

struct SignalStatus: Equatable {
    enum Kind: Equatable { case locked, lost, loud, weak, noLock, noSignal, noInput }

    let kind: Kind
    /// The big word.
    let word: String
    /// One line of what is going on, or what to check.
    let advice: String
    /// The cables are the wrong way round and Dub is putting it right:
    /// the deck is fine, and there is still something to fix.
    var miswired = false

    /// Below this RMS a channel carries nothing worth calling a signal
    /// (about −50 dBFS).
    static let silence: Float = 0.003
    /// One channel this far under the other is a fault, not a balance:
    /// a cartridge wire, a headshell pin, a cable.
    static let imbalanceDb: Float = 12
    /// A sine that fits has an RMS of 0.707 at the very most. Over that its
    /// tops are cut off, which is what a line source does to a PHONO input.
    /// Control vinyl and MWM Phase both arrive near 0.24 on the right one.
    static let tooLoud: Float = 0.74

    static func isTooLoud(_ rms: Float) -> Bool { rms > tooLoud }

    /// - Parameters:
    ///   - hasInput: an input is routed to the deck.
    ///   - lockState: the decoder's lock — 0 none, 1 locked, 2 degraded,
    ///     3 no lock / scratching.
    ///   - weakChannel: the last calibration refused a weak side — 0
    ///     none, 1 left, 2 right.
    ///   - rms: the input's RMS, left and right, linear.
    ///   - pitchPercent: the deck's pitch, for the direction.
    ///   - wiring: what calibration found wrong with the cables and
    ///     corrected — 0 nothing, 1 left and right swapped, 2 one side
    ///     backward, 3 one of the two.
    ///   - phaseLost: MWM Phase went silent at speed and stayed silent.
    static func of(
        hasInput: Bool, lockState: UInt8, weakChannel: UInt8, wiring: UInt8,
        rms: (left: Float, right: Float), pitchPercent: Double, phaseLost: Bool
    ) -> SignalStatus {
        guard hasInput else {
            return SignalStatus(
                kind: .noInput, word: "NO INPUT",
                advice: "No input for this deck. Pick one in Preferences ▸ Audio.")
        }
        guard !phaseLost else {
            return SignalStatus(
                kind: .lost, word: "PHASE LOST",
                advice: "Check the receiver's power and the remote's battery.")
        }
        if let side = weakSide(weakChannel: weakChannel, rms: rms) {
            return SignalStatus(
                kind: .weak, word: "WEAK",
                advice: "\(side) channel is low. Check the cable and the needle.")
        }
        // Ahead of the lock: a cut-off carrier still turns the deck, and
        // calibration takes it for another record.
        guard !isTooLoud(max(rms.left, rms.right)) else {
            return SignalStatus(
                kind: .loud, word: "TOO LOUD",
                advice: "The signal is cut off. Set this input to LINE, or its gain lower.")
        }
        switch lockState {
        case 1:
            if let fault = wiringAdvice(wiring) {
                return SignalStatus(kind: .locked, word: "LOCKED", advice: fault, miswired: true)
            }
            let rate = 1 + pitchPercent / 100
            let direction = abs(rate) < 0.02 ? "stopped" : rate < 0 ? "reverse" : "forward"
            return SignalStatus(kind: .locked, word: "LOCKED", advice: "Timecode · \(direction)")
        case 2:
            return SignalStatus(
                kind: .weak, word: "WEAK",
                advice: "The signal is noisy. Check the needle and the cable.")
        case 3:
            return SignalStatus(
                kind: .noLock, word: "NO LOCK", advice: "Scratching, or the record is stopped.")
        default:
            return SignalStatus(
                kind: .noSignal, word: "NO SIGNAL",
                advice: "Needle down, record turning? Check the PHONO/LINE switch.")
        }
    }

    static func of(_ t: DeckTelemetry) -> SignalStatus {
        of(
            hasInput: t.hasTimecodeInput, lockState: t.lockState, weakChannel: t.weakChannel,
            wiring: t.wiring, rms: (t.inputRmsLeft, t.inputRmsRight),
            pitchPercent: t.pitchPercent, phaseLost: t.phaseLost)
    }

    /// What is wrong with the cables, and why it is worth putting right
    /// on a deck that plays: a real record on THRU goes past the
    /// correction. Swapped it plays mirrored; with one side backward it
    /// loses its bass on a mono system.
    static func wiringAdvice(_ wiring: UInt8) -> String? {
        switch wiring {
        case 1: return "Left and right plugs are swapped. Fixed here, not on THRU."
        case 2: return "One side is wired backward. Fixed here, not on THRU."
        case 3: return "Plugs swapped, or a side backward. Fixed here, not on THRU."
        default: return nil
        }
    }

    /// "Left" or "Right" when one side is failing — from the last
    /// calibration's refusal, or live: both sides heard, one far under.
    static func weakSide(weakChannel: UInt8, rms: (left: Float, right: Float)) -> String? {
        switch weakChannel {
        case 1: return "Left"
        case 2: return "Right"
        default: break
        }
        let loud = max(rms.left, rms.right)
        guard loud >= silence * 4 else { return nil }
        let quiet = min(rms.left, rms.right)
        guard decibels(quiet) < decibels(loud) - imbalanceDb else { return nil }
        return rms.left < rms.right ? "Left" : "Right"
    }

    /// dBFS of a linear level; −120 for silence.
    static func decibels(_ linear: Float) -> Float {
        linear > 1e-6 ? 20 * log10(linear) : -120
    }

    /// A level meter's figure: `−9 dB`, or `—` for nothing.
    static func levelFigure(_ linear: Float) -> String {
        linear < 1e-5 ? "—" : "\(Int(decibels(linear).rounded())) dB"
            .replacingOccurrences(of: "-", with: "−")
    }

    /// How full a level meter is: −60 dBFS empty, 0 full.
    static func levelFraction(_ linear: Float) -> Double {
        Double(min(1, max(0, (decibels(linear) + 60) / 60)))
    }

    /// The advice line's colour: amber when it asks for something the big
    /// word doesn't show.
    var adviceColour: Color { miswired ? DubColor.stateTentative : DubColor.textSecondary }

    /// The closed drawer's dot. It has no words, so it is amber for
    /// anything the DJ should open it for.
    var dotColour: Color { miswired ? DubColor.stateTentative : colour }

    var colour: Color {
        switch kind {
        case .locked: return DubColor.stateLocked
        case .loud, .lost: return DubColor.stateError
        case .weak: return DubColor.stateTentative
        case .noLock: return DubColor.textSecondary
        case .noSignal, .noInput: return DubColor.textTertiary
        }
    }

    /// The record calibration named, as the DJ says it — `SERATO · 33` —
    /// or `nil` before it has named one. `vinyl`: 1 Serato · 2 Traktor
    /// MK1 · 3 Traktor MK2 (FFI `DeckTelemetry.vinyl`); `synthetic`, MWM
    /// Phase on either of their carriers, which is named for what it is.
    static func vinylName(vinyl: UInt8, rpm: UInt8, synthetic: Bool = false) -> String? {
        let name: String
        switch vinyl {
        case 1: name = synthetic ? "PHASE" : "SERATO"
        case 2: name = synthetic ? "PHASE" : "TRAKTOR MK1"
        case 3: name = synthetic ? "PHASE" : "TRAKTOR MK2"
        default: return nil
        }
        return rpm == 0 ? name : "\(name) · \(rpm)"
    }

    /// The VINYL row: what is on the platter, named at calibration, and
    /// whether the deck reads where the needle is on it or only how fast
    /// it turns. Speed only (Traktor MK2, Phase, a worn record) means
    /// nothing pulls a sample back under the sticker, so it says so.
    ///
    /// MWM Phase has no code either, but Dub counts its signal, and its
    /// own cycles hold the sticker in its Serato mode, the factory setting
    /// (the engine takes out the 0.56 % it reads fast there). In Traktor
    /// mode the count drifted through juggling, so the line asks for
    /// Serato mode instead of promising the sticker.
    ///
    /// A signal that is cut off is not named without a code to go by: Phase
    /// on a PHONO input came out as SERATO.
    static func vinyl(
        hasInput: Bool, vinyl: UInt8, rpm: UInt8, positionCode: Bool, detecting: Bool,
        synthetic: Bool = false, tooLoud: Bool = false
    ) -> (name: String, note: String, colour: Color) {
        guard hasInput else { return ("—", "", DubColor.textTertiary) }
        if tooLoud, !positionCode { return ("—", "Too loud to tell", DubColor.stateTentative) }
        if detecting { return ("…", "Listening to the record", DubColor.stateTentative) }
        guard let name = vinylName(vinyl: vinyl, rpm: rpm, synthetic: synthetic) else {
            return ("—", "Named when it calibrates", DubColor.textTertiary)
        }
        if synthetic {
            return vinyl == 1
                ? (name, "Counted · the sticker holds", DubColor.textSecondary)
                : (name, "Set Phase Manager to Serato", DubColor.stateTentative)
        }
        return positionCode
            ? (name, "Position · the sticker holds", DubColor.textSecondary)
            : (name, "Speed only · no sticker hold", DubColor.stateTentative)
    }

    /// Whether the VINYL line asks the DJ to do something, rather than
    /// saying what the record is: Phase in its Traktor mode. Speed only on a Traktor MK2 is what that record is, and asks
    /// nothing. Keeps the SIGNAL drawer open (`SignalDrawer`).
    static func vinylAsks(vinyl: UInt8, synthetic: Bool) -> Bool {
        synthetic && vinyl != 1
    }

    /// A TC deck is still measuring the needle — the whitening capture,
    /// then the platter's wobble — and holds its track until it is done.
    /// The engine says settled for every mode but TC, so a recalibration
    /// on INT is `calibrating` without this, and has no progress to show.
    static func measuring(hasInput: Bool, pitchSettled: Bool) -> Bool {
        hasInput && !pitchSettled
    }

    /// The calibration line: what the deck is doing about it now. It
    /// measures by itself the first time it hears a turning record each
    /// session, so a date would say nothing.
    ///
    /// The capture and the wobble fit are one job to the DJ, and both
    /// need the record turning: while either runs it says *Calibrating*,
    /// and what it needs when it cannot go on (rig, 2026-11-14). A
    /// calibration refused for a weak side says which side.
    ///
    /// - Parameters:
    ///   - turning: the record is turning under the needle (locked or
    ///     degraded).
    ///   - weakChannel: the side a calibration refused — 0 none, 1 left,
    ///     2 right.
    static func calibration(
        hasInput: Bool, pitchSettled: Bool, calibrating: Bool, calibrated: Bool,
        turning: Bool = true, weakChannel: UInt8 = 0
    ) -> (text: String, colour: Color) {
        guard hasInput else { return ("", DubColor.textTertiary) }
        if calibrating || measuring(hasInput: hasInput, pitchSettled: pitchSettled) {
            if weakChannel != 0 {
                let side = weakChannel == 1 ? "left" : "right"
                return ("Can't calibrate · \(side) channel weak", DubColor.stateError)
            }
            return turning
                ? ("Calibrating…", DubColor.stateTentative)
                : ("Calibrating · play the record", DubColor.stateTentative)
        }
        if calibrated { return ("Calibrated", DubColor.stateLocked) }
        return ("Measures by itself at needle-down", DubColor.textTertiary)
    }
}
