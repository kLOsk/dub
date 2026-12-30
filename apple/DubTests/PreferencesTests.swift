//
//  PreferencesTests.swift
//  DubTests
//
//  The rules behind the pages, and how the plain ones look.
//

import DubCore
import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

@MainActor
final class PreferencesTests: XCTestCase {

    /// Only the apps that are on are put in order, and moving one up passes
    /// the app above it on the screen, whatever sits hidden between them.
    func testTheOrderIsOfTheAppsThatAreOn() {
        let all = ["serato", "rekordbox", "traktor"]
        XCTAssertFalse(ImportOrder(all: all, on: []).isChoice)
        XCTAssertFalse(ImportOrder(all: all, on: ["traktor", "itunes"]).isChoice, "Apple Music has no grids")
        let two = ImportOrder(all: all, on: ["serato", "traktor"])
        XCTAssertTrue(two.isChoice)
        XCTAssertEqual(two.shown, ["serato", "traktor"])
        XCTAssertEqual(two.names, "Serato, then Traktor")
        XCTAssertEqual(two.raising("traktor"), ["traktor", "rekordbox", "serato"])
        XCTAssertEqual(two.raising("serato"), all, "already first")
        XCTAssertEqual(two.raising("rekordbox"), all, "not shown")
    }

    /// The one switch over all alpha features is gone (2026-12-30): where it
    /// was off they stay off, where it was on each stays as it was.
    func testTheAlphaSwitchThatIsGoneIsStillHeard() throws {
        for (master, dubFx, after) in [(false, true, false), (true, true, true), (true, false, false)] {
            let settings = SettingsInMemory()
            settings.set(master, forKey: "dub.alphaFeatures")
            AlphaFeature.dubFx.store(dubFx, in: settings)
            AlphaFeature.retireMasterSwitch(in: settings)
            XCTAssertEqual(AlphaFeature.dubFx.stored(in: settings), after)
        }
        let settings = SettingsInMemory()
        settings.set(false, forKey: "dub.alphaFeatures")
        AlphaFeature.retireMasterSwitch(in: settings)
        AlphaFeature.followingGrid.store(true, in: settings)
        AlphaFeature.retireMasterSwitch(in: settings)
        XCTAssertTrue(AlphaFeature.followingGrid.stored(in: settings), "turned on afterwards, it stays on")
    }

    func testAStepStopsAtTheEnds() {
        XCTAssertEqual(BrowsingPage.moved(24.0, by: 1, in: 12...24), 24)
        XCTAssertEqual(BrowsingPage.moved(12.0, by: -1, in: 12...24), 12)
        XCTAssertEqual(BrowsingPage.moved(3.0, by: 0.5, in: MatchWindow.bpmRange), 3.5)
        XCTAssertEqual(BrowsingPage.keyStepsLabel(0), "Same key")
        XCTAssertEqual(BrowsingPage.rangeLabel(78), "78–156 BPM")
    }

    /// Every action there is a key for stands in one section, once, and a
    /// deck's beside the same one of the other deck.
    func testTheKeysPageNamesAnActionOnce() {
        let listed = DubKeymapStore.shared.listed
        XCTAssertEqual(Set(listed).count, listed.count)
        XCTAssertFalse(listed.contains(.openPreferences), "⌘, is not to be moved")
        XCTAssertTrue(Set(listed).isSuperset(of: DubKeymap.buttonless))
        let lines = KeySection.allCases.flatMap { $0.lines(of: listed) }
        let shown = lines.flatMap { [$0.first, $0.deckB].compactMap { $0 } }
        XCTAssertEqual(Set(shown).count, shown.count)
        XCTAssertTrue(Set(shown).isSuperset(of: listed))
    }

    func testAKeySectionIsInOrderWithBothDecks() {
        let given: [DubAction] = [.echoOut(.b), .loopScale(.a, double: true), .tapTempo(.b), .sampler(3), .tapTempo(.a)]
        XCTAssertEqual(
            KeySection.tempo.lines(of: given).map(\.first), [.tapTempo(.a), .loopScale(.a, double: true), .echoOut(.a)])
        XCTAssertEqual(KeySection.tempo.lines(of: given).map(\.deckB), [.tapTempo(.b), .loopScale(.b, double: true), .echoOut(.b)])
        XCTAssertEqual(KeySection.samples.lines(of: given).map(\.deckB), [nil])
        XCTAssertTrue(KeySection.library.lines(of: given).isEmpty)
        XCTAssertEqual(KeySection.siren.lines(of: [.knob(.sirenDub), .knob(.trim)]).map(\.first), [.knob(.sirenDub)])
    }

    func testTheRows() {
        let view = LazyVStack(alignment: .leading, spacing: DubSpacing.xs) {
            PreferenceGroup("The library") {
                PreferenceStepper("Text size", "How big names are.", value: "18 pt") { _ in }
                PreferenceSwitch("Browse mode", "The library slides up.", isOn: .constant(true), last: true)
            }
            PreferenceGroup("Which app comes first") {
                PreferenceNote("For a track that is in more than one of them.")
                ImportOrderRows(order: ImportOrder(all: ["traktor", "rekordbox", "serato"], on: ["traktor", "serato"])) { _ in }
            }
            PreferenceGroup("Identify ripped tracks") {
                PreferenceField("AcoustID key", "Free from acoustid.org.", text: .constant(""))
                PreferenceSwitch("Also identify the pressing", "Slower.", isOn: .constant(false), enabled: false, last: true)
            }
        }
        .padding(DubSpacing.lg)
        .frame(width: 560, height: 470, alignment: .topLeading)
        .background(DubColor.surface0)
        .environment(\.colorScheme, .dark)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(x: 0, y: 0, width: 560, height: 470)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: PixelDiff.view(), named: "rows")
    }
}
