//
//  ControllerSound.swift
//  Dub
//
//  Where a controller's session plays: the master out of one pair of a sound
//  card, the headphones out of another pair of the same one. By itself that
//  is the controller's own card, MASTER on 1+2 and PHONES on 3+4 as nearly
//  all are built, and the Mac for one that has none.
//

import DubCore
import Foundation

/// What the DJ picked; `nil` for as it comes.
struct ControllerSoundChoice: Codable, Equatable {
    enum Card: Codable, Hashable {
        case own
        /// Whatever the Mac plays through.
        case mac
        case other(uid: String)
    }
    /// A pair of a card, 0 for 1+2.
    struct Place: Codable, Hashable {
        var card: Card
        var pair = 0
    }
    enum Phones: Codable, Hashable {
        case pair(Int)
        case nowhere
    }

    var room: Place?
    var phones: Phones?
}

/// The two menus, and what the engine is told.
struct ControllerSound: Equatable {
    struct Option<Value: Hashable>: Hashable {
        let value: Value
        let title: String
    }

    let rooms: [Option<ControllerSoundChoice.Place>]
    let room: ControllerSoundChoice.Place
    let phones: [Option<ControllerSoundChoice.Phones>]
    let phone: ControllerSoundChoice.Phones

    /// The card to open; without a name and a uid the Mac's.
    let cardName: String
    let cardUid: String?
    let outs: ControllerOuts

    /// `own` is the controller's sound card, `cards` every one there is.
    init(own: AudioDeviceInfo?, cards: [AudioDeviceInfo], choice: ControllerSoundChoice) {
        typealias Place = ControllerSoundChoice.Place
        typealias Phones = ControllerSoundChoice.Phones
        func pairs(_ card: AudioDeviceInfo) -> Range<Int> { 0..<max(1, Int(card.outputChannels) / 2) }
        func title(_ name: String, _ pair: Int, of count: Int) -> String {
            count > 1 ? "\(name), \(Self.channels(pair))" : name
        }

        var rooms: [Option<Place>] = []
        if let own {
            rooms += pairs(own).map {
                Option(value: Place(card: .own, pair: $0), title: title("This controller", $0, of: pairs(own).count))
            }
        }
        rooms.append(Option(value: Place(card: .mac), title: "The Mac's output"))
        for card in cards where card.uid != own?.uid {
            rooms += pairs(card).map {
                Option(value: Place(card: .other(uid: card.uid), pair: $0), title: title(card.name, $0, of: pairs(card).count))
            }
        }
        self.rooms = rooms
        // One that was unplugged is not in the list.
        let room = choice.room.flatMap { wanted in rooms.first { $0.value == wanted }?.value }
            ?? Place(card: own == nil ? .mac : .own)
        self.room = room

        let card: AudioDeviceInfo?
        switch room.card {
        case .own: card = own
        case .mac: card = nil
        case .other(let uid): card = cards.first { $0.uid == uid }
        }
        let others = card.map { card in pairs(card).filter { $0 != room.pair } } ?? []
        let name = room.card == .own ? "This controller" : card?.name ?? ""
        phones = others.map { Option(value: .pair($0), title: "\(name), \(Self.channels($0))") }
            + [Option(value: .nowhere, title: "Nowhere")]
        // Another card's second pair may be on a mixer: not unasked.
        let byItself: Phones = room.card == .own ? others.first.map(Phones.pair) ?? .nowhere : .nowhere
        let options = phones
        phone = choice.phones.flatMap { wanted in options.first { $0.value == wanted }?.value } ?? byItself

        cardName = card?.name ?? ""
        cardUid = card?.uid
        var phonesFirst: UInt32?
        if case .pair(let pair) = phone { phonesFirst = UInt32(pair * 2) }
        outs = ControllerOuts(room: UInt32(room.pair * 2), phones: phonesFirst)
    }

    var roomTitle: String { rooms.first { $0.value == room }?.title ?? "" }
    var phoneTitle: String { phones.first { $0.value == phone }?.title ?? "" }

    private static func channels(_ pair: Int) -> String { "\(pair * 2 + 1)+\(pair * 2 + 2)" }
}
