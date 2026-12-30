//
//  AlphaFeature.swift
//  Dub
//

import Foundation

/// A feature that works but is not finished: off until the DJ turns it on in
/// Preferences ▸ Alpha.
enum AlphaFeature: String, CaseIterable {
    case dubFx = "dub.dubFxEnabled"
    case followingGrid = "dub.followingGrid"

    func stored(in settings: UserDefaults = .standard) -> Bool {
        settings.bool(forKey: rawValue)
    }

    func store(_ on: Bool, in settings: UserDefaults = .standard) {
        settings.set(on, forKey: rawValue)
    }

    /// Until 2026-12-30 one switch over all of them had to be on as well.
    /// Whoever turned that one off meant every feature under it, so they
    /// stay off now that it is gone.
    static func retireMasterSwitch(in settings: UserDefaults = .standard) {
        guard settings.object(forKey: masterSwitch) as? Bool == false else { return }
        allCases.forEach { $0.store(false, in: settings) }
        settings.removeObject(forKey: masterSwitch)
    }

    private static let masterSwitch = "dub.alphaFeatures"
}
