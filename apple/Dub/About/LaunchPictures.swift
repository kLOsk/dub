//
//  LaunchPictures.swift
//  Dub
//
//  The launch screen's record and its label, unpacked while the rest of Dub
//  starts: they take 0.2 s, and the window waited for them.
//

import CoreGraphics
import Foundation
import os

final class LaunchPictures: Sendable {
    let record: CGImage?
    let label: CGImage?

    private init() {
        record = LaunchLabel.picture("record")
        label = LaunchLabel.ofThisDub()
    }

    private static let kept = OSAllocatedUnfairLock<LaunchPictures?>(initialState: nil)

    /// Whoever asks second waits for the first.
    static func get() -> LaunchPictures {
        kept.withLock { kept in
            if let kept { return kept }
            let made = LaunchPictures()
            kept = made
            return made
        }
    }

    /// The launch screen is gone: nearly forty megabytes less.
    static func drop() { kept.withLock { $0 = nil } }
}
