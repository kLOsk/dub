//
//  DebugRig.swift
//  Dub
//
//  What a Debug build plays on when it is not to follow the hardware. One
//  choice (Daniel, 2026-12-26): a mode, a source and an input were three
//  menus, and most of their combinations meant nothing.
//

#if DEBUG
import Foundation

enum DebugRig: Hashable {
    /// What is plugged in, as a build that ships.
    case automatic
    case prep
    /// Two decks on the Mac's own sound, each on its own clock.
    case noHardware
    /// This one of several that are plugged in.
    case interface(uid: String)

    /// The mode it stands on whatever is plugged in; `nil` to follow that.
    var mode: EngineMode? {
        switch self {
        case .automatic, .interface: return nil
        case .prep: return .prep
        case .noHardware: return .timecode
        }
    }

    /// `-dubForceMode perf|prep` on the command line, for profiling and for
    /// driving the surface from a script: Performance is what costs time to
    /// draw, and would want an interface and a hand to click.
    static func fromArguments(_ defaults: UserDefaults = .standard) -> DebugRig {
        guard let mode = defaults.string(forKey: "dubForceMode") else { return .automatic }
        return mode.lowercased().hasPrefix("perf") ? .noHardware : .prep
    }
}
#endif
