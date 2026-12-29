//
//  ControllerSetups.swift
//  Dub
//
//  What Dub keeps about each controller, by the name macOS has for it: which
//  of its controls is which part, and where its sound goes. The engine writes
//  and reads the map (`controllerMap`); here it is only text.
//

import Foundation

struct ControllerSetup: Codable, Equatable {
    /// Empty for a controller that is as it came.
    var map = ""
    var sound = ControllerSoundChoice()
}

@MainActor
final class ControllerSetups {
    /// A test never sees the DJ's own.
    static let shared = ControllerSetups(defaults: QuitGuard.underTest ? nil : .standard)
    static let key = "dub.controllers.v1"

    private let defaults: UserDefaults?
    private(set) var all: [String: ControllerSetup]

    /// `nil` keeps them only as long as this lives.
    init(defaults: UserDefaults?) {
        self.defaults = defaults
        all = (defaults?.object(forKey: Self.key) as? Data)
            .flatMap { try? JSONDecoder().decode([String: ControllerSetup].self, from: $0) } ?? [:]
    }

    subscript(device: String) -> ControllerSetup {
        get { all[device] ?? ControllerSetup() }
        set {
            guard newValue != self[device] else { return }
            all[device] = newValue == ControllerSetup() ? nil : newValue
            if all.isEmpty {
                defaults?.removeObject(forKey: Self.key)
            } else if let data = try? JSONEncoder().encode(all) {
                defaults?.set(data, forKey: Self.key)
            }
        }
    }
}
