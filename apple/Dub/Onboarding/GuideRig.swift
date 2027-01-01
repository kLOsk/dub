//
//  GuideRig.swift
//  Dub
//
//  The rig as the welcome guide's first step sees it. Values only, so every
//  word it can say is tested without a turntable.
//

struct GuideRig: Equatable {
    enum Hearing: Equatable { case allowed, notAsked, refused }
    /// What Dub ships for this interface.
    enum Map: Equatable {
        case tried
        /// Read off a manual. A place to start from, and the DJ's to correct.
        case untried
        case none
    }

    struct Deck: Equatable {
        var check = DeckSignalCheck.notOpen
        /// Recognised since the interface was opened, needle up or down.
        var record: ControlRecord?

        /// Once right it stays right: the DJ goes on to the other turntable
        /// and this needle comes up. Not while its input is cut off.
        var isRight: Bool { check != .tooLoud && (record != nil || check.isGood) }

        /// A remote on the record, and the needle up.
        var isPhase: Bool { record?.synthetic == true }
    }

    /// The interface, as Dub calls it.
    let name: String
    let map: Map
    /// It has MIDI too and Dub has no map for it: its routing is not asked
    /// for, since one that is routed is no controller any more.
    var isMaybeController = false
    var hearing = Hearing.allowed
    /// The decks run on it.
    var isOpen = true
    var a = Deck()
    /// `nil` on an interface with inputs for one deck.
    var b: Deck?

    /// The DJ says where each deck comes in, on an interface Dub can hear.
    var isRouted: Bool { map != .tried && !isMaybeController && hearing == .allowed && isOpen }

    var isAllRight: Bool { a.isRight && b?.isRight != false }

    var phase: GuidePhase? {
        guard hearing == .allowed, isOpen, !isMaybeController else { return nil }
        let decks = [a] + (b.map { [$0] } ?? [])
        let remotes = decks.filter(\.isPhase).compactMap(\.record)
        guard !remotes.isEmpty else { return decks.contains(where: \.isRight) ? nil : .maybe }
        return remotes.allSatisfy { $0.vinyl == 1 } ? nil : .traktorMode
    }

    var lead: String {
        guard isRouted else {
            return "The turntables stay in your hands and your mixer does the mixing. Dub only has to hear the records."
        }
        if let loud = a.check == .tooLoud ? "Deck A" : b?.check == .tooLoud ? "Deck B" : nil {
            return "\(loud) is far too loud. \(Self.quieter)"
        }
        guard !isAllRight else { return "The \(name) is set up: Dub keeps these channels for it." }
        let drop = "Drop a needle: the meter moves on the inputs that carry its record."
        return map == .none
            ? "Dub has not met the \(name) before. \(drop)" : "These channels are a guess for the \(name). \(drop)"
    }

    var lines: [GuideLine] {
        let needles = GuideLine(
            kind: .wait, head: b == nil ? "Drop the needle" : "Drop both needles",
            text: "A turntable lights up green when its timecode arrives.")
        switch hearing {
        case .notAsked:
            return [interface, GuideLine(
                kind: .ask, head: "Let Dub hear it",
                text: "macOS calls an interface's inputs a microphone. That is where the records come in.",
                ask: .allowInput), needles]
        case .refused:
            return [interface, GuideLine(
                kind: .ask, head: "Dub can't hear it",
                text: "Turn Dub on under Microphone in System Settings, then open Dub again.",
                ask: .openMicrophoneSettings), needles]
        case .allowed:
            guard isOpen else {
                return [interface, GuideLine(kind: .wait, head: "Opening it", text: "This takes a moment."), needles]
            }
            return [interface, Self.line("Deck A", a, isOtherRight: b?.isRight == true)]
                + (b.map { [Self.line("Deck B", $0, isOtherRight: a.isRight)] } ?? [])
        }
    }

    private var interface: GuideLine {
        guard map != .tried else {
            return GuideLine(kind: .good, head: name, text: "Dub knows this one. Nothing to set up.")
        }
        return isMaybeController
            ? GuideLine(
                kind: .ask, head: name,
                text: "A DJ controller? Click MAP in the top bar. An interface? Preferences ▸ Audio has its channels.")
            : GuideLine(kind: .wait, head: name, text: "New to Dub. You show it the channels in a moment.")
    }

    private static let quieter = "Switch its input from PHONO to LINE, or turn its gain down."

    private static func line(_ name: String, _ deck: Deck, isOtherRight: Bool) -> GuideLine {
        guard !deck.isRight else {
            guard !deck.isPhase else {
                return GuideLine(kind: .good, head: "\(name): MWM Phase", text: "The remote arrives. This side is right.")
            }
            return GuideLine(
                kind: .good, head: "\(name): timecode",
                text: (deck.record.map { $0.words + ". " } ?? "") + "This side is right.")
        }
        switch deck.check {
        case .tooLoud:
            return GuideLine(kind: .ask, head: "\(name): far too loud", text: quieter)
        case .music:
            return GuideLine(
                kind: .ask, head: "\(name): music, not timecode",
                text: "Put the control record on. A real record is for THRU, later.")
        case .signal, .timecode, .locked:
            return GuideLine(kind: .wait, head: "\(name): listening", text: "Something arrives. Leave the needle down.")
        case .notOpen, .nothing:
            return isOtherRight
                ? GuideLine(
                    kind: .wait, head: "\(name): nothing yet",
                    text: "Needle down and still nothing? Check this turntable's cable.")
                : GuideLine(
                    kind: .wait, head: "\(name): drop the needle",
                    text: "The turntable lights up green when its timecode arrives.")
        }
    }
}
