//
//  LaunchScreen.swift
//  Dub
//
//  What is over the window while Dub opens, and when it goes.
//

import AppKit
import Combine

@MainActor
final class LaunchScreen: ObservableObject {
    @Published private(set) var isUp = true

    /// The last Dub never closed: it crashed, or was ended by force. Then the
    /// DJ may be standing in front of a crowd, and the decks come as soon as
    /// they are there, without the record.
    let inAHurry: Bool

    private weak var record: LaunchRecordView?
    private let calm: Bool
    private var closing: NSObjectProtocol?
    private let center: NotificationCenter

    static let openKey = "dub.isOpen"

    init(
        defaults: UserDefaults? = QuitGuard.underTest ? nil : .standard,
        calm: Bool = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion,
        center: NotificationCenter = .default
    ) {
        self.calm = calm
        self.center = center
        inAHurry = defaults?.bool(forKey: Self.openKey) ?? false
        guard let defaults else { return }
        defaults.set(true, forKey: Self.openKey)
        closing = center.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { _ in defaults.set(false, forKey: Self.openKey) }
    }

    deinit {
        if let closing { center.removeObserver(closing) }
    }

    func show(_ record: LaunchRecordView) {
        self.record = record
        record.show(LaunchPictures.get())
        if !calm { record.turned = -LaunchTurn.turns }
    }

    /// Dub is open: let the record come round, then show the decks.
    func opened() async {
        if !inAHurry {
            await fullScreen()
            if !calm { record?.turn() }
            await sleep((calm ? 0 : LaunchTurn.secs) + LaunchTurn.restSecs)
        }
        record?.fade()
        await sleep(LaunchTurn.fadeSecs)
        isUp = false
        LaunchPictures.drop()
    }

    /// While a window goes full screen, macOS shows a still of it for a
    /// second and a half: a record turning under it jumped back and then
    /// ahead. If it does not go full screen, the record turns all the same.
    private func fullScreen() async {
        for _ in 0..<100 where !FullScreenState.shared.isFullScreen { await sleep(0.025) }
    }

    private func sleep(_ secs: Double) async {
        try? await Task.sleep(nanoseconds: UInt64(secs * 1e9))
    }
}
