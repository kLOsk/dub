//
//  GuideController.swift
//  Dub
//

/// The first step with a controller in place of turntables and mixer.
struct GuideController: Equatable {
    let name: String
    /// Dub has a map for it. Any other one the DJ has shown Dub with MAP, or
    /// it would not stand in for the rig.
    let isKnown: Bool
    /// Where it plays, as Preferences ▸ Audio says it.
    let speakers: String
    let headphones: String
    /// Out of its own two sockets, as it does unless the DJ chose otherwise.
    let isOnItsOwn: Bool

    init(name: String, isKnown: Bool, sound: ControllerSound?) {
        self.name = name
        self.isKnown = isKnown
        speakers = sound?.roomTitle ?? ""
        headphones = sound?.phoneTitle ?? ""
        isOnItsOwn = sound.map { $0.room.card == .own && $0.phone != .nowhere } ?? true
    }

    static let lead = "It stands in for two turntables and a mixer. No timecode, nothing to calibrate."

    var lines: [GuideLine] {
        let knows = GuideLine(kind: .good, head: name, text: "Dub knows this one. Every control has its job.")
        if isKnown, isOnItsOwn {
            return [
                knows,
                GuideLine(kind: .good, head: "Speakers", text: "Into MASTER, on the back of the controller."),
                GuideLine(
                    kind: .good, head: "Headphones",
                    text: "Into PHONES, on the front. They hear the deck whose headphone button is lit."),
            ]
        }
        return [
            isKnown ? knows : GuideLine(kind: .good, head: name, text: "It does what you showed Dub. MAP in the top bar changes it."),
            GuideLine(kind: .good, head: "Speakers", text: "\(speakers). You can change it beside the picture in MAP."),
            headphones == "Nowhere"
                ? GuideLine(kind: .wait, head: "Headphones", text: "Nowhere yet. You choose it beside the picture in MAP.")
                : GuideLine(kind: .good, head: "Headphones", text: "\(headphones). They hear the deck you switch on."),
        ]
    }
}
