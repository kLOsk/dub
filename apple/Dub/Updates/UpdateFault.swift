//
//  UpdateFault.swift
//  Dub
//
//  Why a new version did not go in, in words for the DJ. The Dub they
//  have keeps running in every one of these cases.
//

import Foundation

enum UpdateFault: Error, Equatable {
    case notLoaded
    case damaged
    case notOurs
    case otherVersion
    case needsMacOS(String)
    case notReplaced

    var text: String {
        switch self {
        case .notLoaded: return "The download broke off. Is this Mac online?"
        case .damaged: return "The download arrived damaged. Please try again."
        case .notOurs: return "This download does not carry our signature, so Dub did not install it. Please tell us."
        case .otherVersion: return "The download holds another version than GitHub named, so Dub did not install it."
        case .needsMacOS(let version): return "This version needs macOS \(version) or later."
        case .notReplaced: return "macOS did not let Dub replace itself. Nothing was changed."
        }
    }
}

/// What keeps this copy of Dub from replacing itself, known before
/// anything is downloaded. The download page always works.
enum UpdateObstacle: Equatable {
    case notSigned
    case notMoved
    case notAllowed

    var text: String {
        switch self {
        case .notSigned: return "This copy of Dub is not signed, so it can't update itself. Get the new version from the download page and drag it into Applications."
        case .notMoved: return "Dub can only update itself from the Applications folder. Quit Dub, drag it there and open it again."
        case .notAllowed: return "Your account on this Mac may not replace Dub. Get the new version from the download page."
        }
    }
}
