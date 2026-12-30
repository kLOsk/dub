//
//  GuidePrep.swift
//  Dub
//

/// The first step with nothing plugged in.
enum GuidePrep {
    static let lead =
        "Then Dub opens in Prep: one deck, played by the Mac itself. Set beat grids, cues and loops, and cut samples before the gig."

    /// `box` is a controller that is plugged in and that Dub knows nothing of.
    static func lines(box: String?) -> [GuideLine] {
        [
            GuideLine(
                kind: .wait, head: "Plug in your interface",
                text: "One with four inputs and four outputs. Dub changes to two decks by itself."),
            box.map {
                GuideLine(
                    kind: .ask, head: $0,
                    text: "If it is a DJ controller, click MAP in the top bar and show Dub its wheels and faders.")
            } ?? GuideLine(
                kind: .wait, head: "Or a DJ controller",
                text: "Dub knows the \(Flx2.device). Show it any other one with MAP."),
            GuideLine(
                kind: .wait, head: "Or record your vinyl",
                text: "A turntable on any interface: Dub cuts and names the tracks."),
        ]
    }
}
