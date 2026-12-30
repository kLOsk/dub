//
//  InterfaceReport.swift
//  Dub
//
//  What a DJ can tell Dub's makers about an interface Dub has no tried map
//  for (Daniel, 2026-12-30): its name, how many channels it has, and which
//  of them each turntable turned out to be on. That is an entry in
//  `devices.toml`, and with the entry the next DJ with this box sets nothing
//  up. Nothing in it says whose box it is: no serial number, which macOS
//  has in the device's uid, so the uid stays out.
//

import DubCore
import Foundation

struct InterfaceReport: Equatable, Identifiable {
    struct Deck: Equatable {
        let side: DeckSide
        /// The first channel of its pair, as printed on the back.
        let comesIn: UInt32
        let goesOut: UInt32
        let record: ControlRecord
    }

    var id: String { name }
    let name: String
    let maker: String
    let inputs: UInt32
    let outputs: UInt32
    let routing: AudioRouting
    let decks: [Deck]
    let dub: DubAsItIs

    /// The Dub and the Mac it was found out with.
    struct DubAsItIs: Equatable {
        let version: String
        let build: String
        let isRelease: Bool
        let macOS: String

        static let now: DubAsItIs = {
            func plist(_ key: String) -> String { Bundle.main.object(forInfoDictionaryKey: key) as? String ?? "?" }
            let mac = ProcessInfo.processInfo.operatingSystemVersion
            #if DEBUG
            let isRelease = false
            #else
            let isRelease = true
            #endif
            return DubAsItIs(
                version: plist("CFBundleShortVersionString"), build: plist("CFBundleVersion"),
                isRelease: isRelease, macOS: "\(mac.majorVersion).\(mac.minorVersion).\(mac.patchVersion)")
        }()
    }

    /// `nil` until there is something to say: both decks routed, and a
    /// control record recognised on each.
    init?(
        device: AudioDeviceInfo, inputs: UInt32, routing: AudioRouting, heard: [DeckSide: ControlRecord],
        dub: DubAsItIs = .now
    ) {
        guard routing.twoDeck, routing.problem(inputs: inputs, outputs: device.outputChannels) == nil,
              let a = heard[.a], let b = heard[.b]
        else { return nil }
        name = device.name
        maker = device.manufacturer
        self.inputs = inputs
        outputs = device.outputChannels
        self.routing = routing
        decks = [
            Deck(side: .a, comesIn: routing.deckAIn, goesOut: routing.deckAOut, record: a),
            Deck(side: .b, comesIn: routing.deckBIn, goesOut: routing.deckBOut, record: b),
        ]
        self.dub = dub
    }

    /// All of it, for the DJ to read before it goes.
    var facts: [(label: String, value: String)] {
        [("Interface", maker.isEmpty ? name : "\(name), by \(maker)"), ("Channels", "\(inputs) in, \(outputs) out")]
            + decks.map { deck in
                (
                    deck.side == .a ? "Deck A" : "Deck B",
                    "in on \(AudioRouting.label(deck.comesIn)), out on \(AudioRouting.label(deck.goesOut)), \(deck.record.words)"
                )
            }
            + [
                ("Dub", "\(dub.version) (\(dub.build))" + (dub.isRelease ? "" : ", own build")),
                ("macOS", dub.macOS),
            ]
    }
}
