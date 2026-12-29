//
//  ControllerWords.swift
//  Dub
//
//  What the picture asks a hand to do, in the cap on the part and in the
//  column beside it.
//

import DubCore

struct ControllerWords: Equatable {
    /// On the part itself: a knob or a fader is no wider than two words.
    let cap: String
    let what: String
    var how: String?

    init(_ ask: ControllerAsk, for kind: RigPart.Kind) {
        switch (ask, kind) {
        case (.press, _):
            (cap, what) = ("PRESS IT", "Press it")
        case (.touch, _):
            (cap, what, how) = ("TOUCH THE TOP", "Touch the top", "Lay a finger on it, then lift off.")
        case (.round, _):
            (cap, what) = ("ONCE ROUND", "Turn it once round")
            how = "One full turn forwards by the top, at any speed, then let go. "
                + "Dub counts the steps, because every wheel has its own."
        case (.nudge, _):
            (cap, what, how) = ("NUDGE THE EDGE", "Nudge the edge", "One short push at the side.")
        case (.toZero, .crossfader): (cap, what) = ("ALL THE WAY TO A", "Push it all the way to A")
        case (.toOne, .crossfader): (cap, what) = ("ALL THE WAY TO B", "Push it all the way to B")
        // Slowest at the top.
        case (.toZero, .tempo), (.toOne, .volume): (cap, what) = ("FULL UP", "Push it all the way up")
        case (.toOne, .tempo):
            (cap, what, how) =
                ("FULL DOWN", "Pull it all the way down", "Towards you is faster, as on a turntable.")
        case (.toZero, .volume): (cap, what) = ("FULL DOWN", "Pull it all the way down")
        case (.toZero, _): (cap, what) = ("FULL LEFT", "Turn it all the way left")
        case (.toOne, _): (cap, what) = ("FULL RIGHT", "Turn it all the way right")
        }
    }

    /// Said under an ask for one end, as a fader that stands there already
    /// has nothing to say.
    static let already = "Already there? Pull it back a little and push again."
}
