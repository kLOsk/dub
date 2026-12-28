//
//  MapKey.swift
//  Dub
//
//  What a key means to map mode, before it means anything to Dub.
//

import Foundation

enum MapKey: Equatable {
    /// Escape on the surface: out of map mode, and whatever waited keeps
    /// what it had.
    case leave
    /// Escape in Preferences, where one action waits and map mode need not
    /// be on.
    case stopWaiting
    case unbind
    case bind
    /// A modifier by itself: the key is still to come.
    case notYet

    /// `nil` for a key that is not map mode's. `isOnSurface` is `false` for
    /// one pressed in a page over it, whose own Escape closes that page.
    init?(code: UInt16, isMapping: Bool, isArmed: Bool, isOnSurface: Bool) {
        switch code {
        case Self.escape where isMapping && isOnSurface: self = .leave
        case _ where !isArmed: return nil
        case Self.escape: self = .stopWaiting
        case 51, 117: self = .unbind
        case 54...63: self = .notYet
        default: self = .bind
        }
    }

    static let escape: UInt16 = 53
}
