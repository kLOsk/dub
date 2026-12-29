//
//  ControllerMapView.swift
//  Dub
//
//  The controller's picture with the real one behind it. It alone watches
//  `ControllerMapper`, which speaks thirty times a second while a fader
//  moves; the decks above do not have to be drawn for that.
//

import SwiftUI

struct ControllerMapView: View {
    /// To be told what was picked. It is not watched here: what it says that
    /// may change comes in as `session`.
    let model: WaveformAppModel
    @ObservedObject var mapper: ControllerMapper
    let session: Session

    struct Session: Equatable {
        /// Where the controller's session plays, `nil` while none is open.
        var sound: ControllerSound?
        var canForget = false
    }

    var body: some View {
        ControllerPicture(
            guide: guide, plate: ControllerPlateState(mapper),
            sound: session.sound, canForget: mapper.hasOwnMap || session.canForget,
            onPick: { mapper.arm($0) },
            onHasNone: { mapper.hasNone() },
            onRoom: { model.chooseControllerSound(room: $0) },
            onPhones: { model.chooseControllerSound(phones: $0) },
            onForget: { model.forgetController() })
    }

    private var guide: ControllerGuide.State {
        let parts = mapper.parts
        return ControllerGuide.State(
            device: mapper.device ?? "",
            isKnown: mapper.device == Flx2.device && !mapper.hasOwnMap,
            mapped: parts.count,
            last: mapper.last.flatMap { part in parts[part].map { Self.report(part, $0) } },
            armed: mapper.armed, asks: mapper.lesson?.asks ?? [], step: Int(mapper.lesson?.step ?? 0),
            isHeld: mapper.lesson?.held ?? false,
            playsAfter: session.sound == nil && parts.keys.contains { $0.kind == .wheel || $0.kind == .play })
    }

    /// What was just learned.
    static func report(_ part: RigPart, _ stand: ControllerMapper.Stand) -> String {
        guard part.kind == .wheel else { return "\(part.whole) is mapped." }
        return stand.feels
            ? "\(part.whole) is mapped: \(stand.steps) steps to a turn."
            : "\(part.whole) is mapped. It only nudges, because it can't feel a hand on top."
    }
}
