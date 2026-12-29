//
//  StandIns.swift
//  Dub
//
//  Out of all that is plugged in, who plays Dub: a DJ interface with
//  turntables on it, or a controller in their place (PRD §5.6). The DDJ-FLX2
//  does by itself; any other once one of its wheels or a PLAY is mapped, or
//  while MAP is open for it.
//

import DubCore
import Foundation

struct StandIns: Equatable {
    /// With turntables on them.
    private(set) var interfaces: [AudioDeviceInfo] = []
    /// In the place of turntables and mixer. One with no sound card is in
    /// here with a card of no channels.
    private(set) var controllers: [AudioDeviceInfo] = []
    /// What MIDI calls the controller behind each of both, by uid. An
    /// interface in here is one Dub does not know and might be a controller.
    private(set) var boxes: [String: String] = [:]

    init() {}

    /// `boxes` are the controllers there are over MIDI. `held` is the card of
    /// a session that is not to change sides now, and whether it is a
    /// controller's.
    init(
        cards: [AudioDeviceInfo], boxes: [String],
        isByItself: (AudioDeviceInfo) -> Bool,
        isKnown: (AudioDeviceInfo) -> Bool,
        plays: (_ box: String) -> Bool,
        held: OpenInterface? = nil
    ) {
        var left = boxes
        for card in cards where card.category == .performanceInterface {
            let byItself = isByItself(card)
            let box = left.first { Self.isSame($0, card.name) }
            guard byItself || !isKnown(card), let name = box ?? (byItself ? card.name : nil) else {
                interfaces.append(card)
                // Its own MIDI port does not stand in for it.
                left.removeAll { $0 == box }
                continue
            }
            left.removeAll { $0 == name }
            self.boxes[card.uid] = name
            let isController = held?.uid == card.uid ? held?.isController == true : byItself || plays(name)
            if isController { controllers.append(card) } else { interfaces.append(card) }
        }
        for box in left where plays(box) {
            let small = cards.first { $0.category == .otherOutput && Self.isSame($0.name, box) }
            let card = small ?? AudioDeviceInfo(
                uid: "midi:\(box)", name: box, manufacturer: "", inputChannels: 0, outputChannels: 0,
                category: .otherOutput)
            // One that plays by itself is not there before its card is.
            guard !isByItself(card) else { continue }
            self.boxes[card.uid] = box
            controllers.append(card)
        }
    }

    /// A sound card and a MIDI port of the same controller: one name may have
    /// the maker or a word more.
    static func isSame(_ a: String, _ b: String) -> Bool {
        let (a, b) = (a.lowercased(), b.lowercased())
        return a == b || min(a.count, b.count) >= 4 && (a.contains(b) || b.contains(a))
    }
}
