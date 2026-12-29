//
//  ControllerPlateState.swift
//  Dub
//
//  The plain controller as it is to be drawn: what every part has and where
//  it stands, and the one that is being asked for.
//

import DubCore

struct ControllerPlateState: Equatable {
    var parts: [RigPart: ControllerMapper.Stand] = [:]
    /// What a mapped part's cap says: the control's printed name on a
    /// controller Dub knows, else its MIDI number.
    var caps: [RigPart: String] = [:]
    var armed: RigPart?
    /// What the armed part is asked for now.
    var ask: ControllerAsk?
    /// The armed wheel's steps so far.
    var count = 0

    func ask(of part: RigPart) -> ControllerAsk? { part == armed ? ask : nil }

    /// Where a part stands; before it has moved, where most would.
    func at(_ part: RigPart) -> Double {
        if let at = parts[part]?.at { return at }
        switch part.kind {
        case .wheel, .play, .cue, .phones: return 0
        case .volume: return 0.82
        default: return 0.5
        }
    }
}

extension ControllerPlateState {
    @MainActor
    init(_ mapper: ControllerMapper) {
        let asks = mapper.lesson?.asks ?? [], step = Int(mapper.lesson?.step ?? 0)
        parts = mapper.parts
        caps = mapper.parts.compactMapValues { part in
            let printed = mapper.device == Flx2.device ? Flx2.printed[part.label] : nil
            return printed ?? (part.label.isEmpty ? nil : part.label)
        }
        armed = mapper.armed
        ask = asks.indices.contains(step) ? asks[step] : nil
        count = Int(mapper.lesson?.count ?? 0)
    }
}
