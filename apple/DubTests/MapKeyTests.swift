import SwiftUI
import XCTest

@testable import Dub

/// What the keyboard says to map mode before it says anything to Dub.
final class MapKeyTests: XCTestCase {

    private func read(_ code: UInt16, mapping: Bool = true, armed: Bool = false, onSurface: Bool = true) -> MapKey? {
        MapKey(code: code, isMapping: mapping, isArmed: armed, isOnSurface: onSurface)
    }

    /// It used to reach macOS, which left full screen.
    func testEscapeLeavesMapMode() {
        XCTAssertEqual(read(53), .leave)
        XCTAssertEqual(read(53, armed: true), .leave, "at once, not first the control and then the mode")
        XCTAssertNil(read(53, mapping: false), "not mapping: it is not ours")
    }

    /// Preferences lies over the surface: there it closes the page, or stops
    /// what waits on it.
    func testEscapeInPreferencesIsForPreferences() {
        XCTAssertNil(read(53, onSurface: false))
        XCTAssertEqual(read(53, armed: true, onSurface: false), .stopWaiting)
        XCTAssertEqual(read(53, mapping: false, armed: true, onSurface: false), .stopWaiting)
    }

    func testWhatAWaitingControlTakes() {
        XCTAssertEqual(read(38, armed: true), .bind)
        XCTAssertEqual(read(51, armed: true), .unbind)
        for modifier: UInt16 in 54...63 { XCTAssertEqual(read(modifier, armed: true), .notYet) }
        XCTAssertNil(read(38), "nothing waits: the key plays")
    }
}

/// The same through the monitor the app listens with: what of Escape is
/// left for the window, which macOS takes out of full screen with it.
@MainActor
final class MapEscapeTests: XCTestCase {

    private func window(_ content: some View) -> NSWindow {
        let window = NSWindow(contentRect: .init(x: 0, y: 0, width: 80, height: 80), styleMask: .titled, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: content)
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    private func listener(in window: NSWindow) throws -> KeyEventMonitorHost.Listener {
        func look(_ view: NSView?) -> KeyEventMonitorHost.Listener? {
            view as? KeyEventMonitorHost.Listener ?? view?.subviews.lazy.compactMap(look).first
        }
        return try XCTUnwrap(look(window.contentView))
    }

    private func key(
        _ code: UInt16, _ characters: String, _ flags: NSEvent.ModifierFlags = [], in window: NSWindow,
        _ type: NSEvent.EventType = .keyDown, again: Bool = false
    ) throws -> NSEvent {
        try XCTUnwrap(NSEvent.keyEvent(
            with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, characters: characters,
            charactersIgnoringModifiers: characters, isARepeat: again, keyCode: code))
    }

    func testEscapeStaysInDubWhileMapping() throws {
        let model = WaveformAppModel()
        let surface = window(KeyEventMonitorHost(showingPreferences: .constant(false), model: model))
        let page = window(EmptyView())
        defer { surface.contentView = nil }
        let dub = try listener(in: surface)
        /// Whether the window gets to hear of it, which leaves full screen.
        func escape(in window: NSWindow, _ type: NSEvent.EventType = .keyDown, again: Bool = false) throws -> Bool {
            dub.hear(try key(MapKey.escape, "\u{1b}", in: window, type, again: again)) != nil
        }
        model.mapMode = true
        model.armForMapping(.keyLock(.a))
        XCTAssertNotNil(model.mapArmed)

        XCTAssertFalse(try escape(in: page))
        XCTAssertTrue(model.mapMode, "a page over the surface has its own")
        XCTAssertNil(model.mapArmed)
        model.armForMapping(.keyLock(.a))

        XCTAssertFalse(try escape(in: surface))
        XCTAssertFalse(model.mapMode)
        XCTAssertNil(model.mapArmed)
        XCTAssertFalse(try escape(in: surface, again: true), "held a little long, it must not go on")
        XCTAssertFalse(try escape(in: surface, again: true))
        _ = try escape(in: surface, .keyUp)
        XCTAssertTrue(try escape(in: surface), "not mapping, it is the window's as ever")
    }

    /// The search has the cursor when Dub opens, and what waits for a key
    /// would never hear it.
    func testAWaitingControlTakesTheCursorOutOfTheSearch() {
        let model = WaveformAppModel()
        var left = 0
        model.leaveTextField = { left += 1 }
        model.mapMode = true
        XCTAssertEqual(left, 0)
        model.armForMapping(.keyLock(.a))
        XCTAssertEqual(left, 1)
        model.armFromPreferences(.keyLock(.b))
        XCTAssertEqual(left, 2)
        model.mapper.show("Dub Test 2000")
        model.mapper.arm(.on(.b, .high))
        XCTAssertEqual(left, 3)
        XCTAssertTrue(model.isMapWaiting)
        model.mapMode = false
        XCTAssertFalse(model.isMapWaiting)
    }

    /// ⇧← moves a selected split by a second and loads deck A everywhere
    /// else. macOS asks the two listeners in any order it likes.
    func testASelectedSplitKeepsItsKeys() throws {
        let surface = window(KeyEventMonitorHost(showingPreferences: .constant(false), model: WaveformAppModel()))
        let dub = try listener(in: surface)
        let left = try key(123, "\u{F702}", .shift, in: surface)
        for isSelected in [true, false] {
            let splits = window(RipSplitKeyCapture(isActive: isSelected, onNudge: { _ in }, onDelete: {}))
            XCTAssertEqual(dub.hear(left) != nil, isSelected)
            splits.contentView = nil
        }
        surface.contentView = nil
    }
}
