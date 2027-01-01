//
//  ControlRecord.swift
//  Dub
//

import DubCore

/// A control record Dub has recognised under a needle: its timecode is
/// locked, and calibration has named it. Nothing on the interface's other
/// inputs can look like that, so it proves where the turntable is plugged in.
struct ControlRecord: Equatable {
    /// 1 Serato, 2 Traktor MK1, 3 Traktor MK2 (FFI `DeckTelemetry.vinyl`).
    let vinyl: UInt8
    /// 0 while it is not known.
    var rpm: UInt8 = 0
    /// MWM Phase on either of their carriers.
    var synthetic = false

    /// What the deck hears now, if it is one. A signal that is cut off is
    /// believed only with its code: MWM Phase on PHONO looks like a Serato
    /// record without one.
    init?(_ t: DeckTelemetry) {
        guard t.hasTimecodeInput, t.lockState == 1, (1...3).contains(t.vinyl),
              t.vinylPositionCode || !SignalStatus.isTooLoud(max(t.inputRmsLeft, t.inputRmsRight))
        else { return nil }
        self.init(vinyl: t.vinyl, rpm: t.platterRpm, synthetic: t.vinylSynthetic)
    }

    init(vinyl: UInt8, rpm: UInt8 = 0, synthetic: Bool = false) {
        self.vinyl = vinyl
        self.rpm = rpm
        self.synthetic = synthetic
    }

    var words: String {
        guard !synthetic else { return "MWM Phase" }
        let maker = vinyl == 1 ? "Serato" : vinyl == 2 ? "Traktor MK1" : "Traktor MK2"
        return "\(maker) control vinyl" + (rpm == 0 ? "" : ", \(rpm)")
    }
}
