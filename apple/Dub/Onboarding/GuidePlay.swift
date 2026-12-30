//
//  GuidePlay.swift
//  Dub
//

/// The last step: what makes a deck play, on the rig there is.
struct GuidePlay: Equatable {
    struct Way: Equatable, Identifiable {
        /// As it is printed on the control or the key.
        let cap: String
        let head: String
        let text: String
        /// What the deck stands on to begin with.
        var isLit = false
        var id: String { cap }
    }

    let ways: [Way]
    let lead: String
    let small: String

    private static let again = "This guide is in Preferences whenever you want it again."

    /// `load` and `cue` are the keys that load the selected track and set
    /// deck A's first hot cue, as they are mapped.
    init(rig: OnboardingRig, load: String?, cue: String?) {
        let load = Way(cap: load ?? "LOAD", head: "Loads the selected track", text: "Onto the deck that is free.")
        switch rig {
        case .turntables:
            ways = [
                Way(cap: "TC", head: "The timecode record plays it", text: "What you will use most.", isLit: true),
                Way(cap: "INT", head: "It plays by itself", text: "Also saves the set when a needle fails."),
                Way(cap: "THRU", head: "A real record plays through", text: "Put any record on, the mixer hears it."),
            ]
            lead = "Dub comes with a tune of its own and fifteen sounds to scratch. Load the tune, drop the needle, and it moves with your hand."
            small = "Each deck measures its record the first time it turns. Its SIGNAL panel opens for that and shuts by itself. " + Self.again
        case .controller:
            ways = [
                load,
                Way(cap: "▶", head: "Plays it, on the controller", text: "Wheels, faders and knobs do what they are named for."),
                Way(cap: "MAP", head: "Shows what every control does", text: "And moves it somewhere else, if you like."),
            ]
            lead = "Dub comes with a tune of its own and fifteen sounds to scratch. Load the tune, press PLAY, and put a hand on the wheel."
            small = Self.again
        case .none:
            ways = [
                load,
                Way(cap: "▶", head: "Plays it, through the Mac", text: "Click the waveform and drag it, as you would a record."),
                Way(cap: cue ?? "CUE", head: "Sets the first cue where you are", text: "It is there when you plug in the rig."),
            ]
            lead = "Dub comes with a tune of its own and fifteen sounds to scratch. Play the tune, and set a cue in it."
            small = Self.again
        }
    }
}
