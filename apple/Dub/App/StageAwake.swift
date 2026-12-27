//
//  StageAwake.swift
//  Dub
//
//  The screen stays on while there is music. A DJ on turntables touches
//  neither keyboard nor trackpad for half an hour, and macOS took that for
//  nobody being there.
//

import Foundation

/// How long it stays on: through the music and twenty minutes after, which
/// is a long talk at the desk and not the whole night.
struct AwakeRule {
    static let afterSecs: TimeInterval = 20 * 60

    private var lastMusic: TimeInterval?

    mutating func isAwake(music: Bool, at now: TimeInterval) -> Bool {
        if music { lastMusic = now }
        guard let lastMusic else { return false }
        return now - lastMusic < Self.afterSecs
    }

    /// How long it has been quiet.
    func quietSecs(at now: TimeInterval) -> TimeInterval {
        lastMusic.map { now - $0 } ?? .infinity
    }
}

@MainActor
final class StageAwake {
    private var rule = AwakeRule()
    private var held: NSObjectProtocol?

    func update(music: Bool, at now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        let awake = rule.isAwake(music: music, at: now)
        guard awake != (held != nil) else { return }
        if awake {
            held = ProcessInfo.processInfo.beginActivity(
                options: [.userInitiated, .idleDisplaySleepDisabled],
                reason: "Dub is playing")
        } else if let held {
            ProcessInfo.processInfo.endActivity(held)
            self.held = nil
        }
    }

    func quietSecs(at now: TimeInterval = ProcessInfo.processInfo.systemUptime) -> TimeInterval {
        rule.quietSecs(at: now)
    }
}

extension WaveformAppModel {
    /// There is music, or a record being taken down.
    var hasMusic: Bool {
        deckA.isPlaying || deckB.isPlaying || ripPhase != .none
            || (isRunning && (deckA.isThru || deckB.isThru))
    }

    /// Looks every few seconds, whether the decks are being read or not.
    func watchTheStage() {
        Task { [weak self] in
            while let model = self {
                model.stageAwake.update(music: model.hasMusic)
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
    }
}
