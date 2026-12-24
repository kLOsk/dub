//
//  PerformanceLayoutTests.swift
//  DubTests
//
//  Does the content fit the space the layout gives it?
//
//  A snapshot test cannot answer that. `snap(_:width:height:)` forces
//  `.frame(width:height:)` onto the view, so it renders whatever size
//  the test author picked and passes — an overflowing column simply
//  renders smaller and looks fine. That is how the pad column shipped
//  needing ~478 pt of a ~330 pt pane, with its bottom rows painted over
//  by the opaque bar declared after it in the same `VStack`.
//
//  These ask `NSHostingView` for the view's real `fittingSize` and
//  compare it against the tokens. No pixels, so no machine or
//  OS-version sensitivity, and they run in milliseconds.
//

@testable import Dub
import DubCore
import SwiftUI
import XCTest

final class PerformanceLayoutTests: XCTestCase {

    /// The view's intrinsic size when offered `width`.
    private func fittingSize(_ view: some View, width: CGFloat) -> CGSize {
        let host = NSHostingView(rootView: view.frame(width: width))
        host.layoutSubtreeIfNeeded()
        return host.fittingSize
    }

    // MARK: - The pad column

    /// A loaded deck with cues set — the tallest the column gets in a
    /// shipping configuration.
    private static let columnFixture = DeckColumnState(
        side: .a,
        header: DeckColumnHeader(DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "Baddadan (extended mix) (feat. IRah, Flowdan)",
            trackArtist: "Chase & Status",
            bpm: 176.0, pitchPercent: -1.2, timecodeLockState: 1,
            key: "7A", formatChip: "MP3 · 44.1 kHz · stereo",
            timeRow: .remainingOnly,
            isMaster: true, isPlaying: true,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)),
        cues: (0..<8).map {
            CueSlotState(
                index: $0,
                mark: CueMark(positionSecs: Double($0) * 30, name: "MARK", color: "aqua"))
        },
        activeLoopBeats: 2, loopEngaged: true,
        echoEnabled: true, echoEngaged: false,
        hasTrack: true, isPlaying: true)

    /// The regression test for the reported bug. The column's height
    /// now depends on exactly two booleans — the siren left for the
    /// global rack bar — so the shipping space is cheap to cover
    /// exhaustively.
    ///
    /// This is the assertion that would have gone red the day the siren
    /// row landed in M16, instead of the sampler quietly disappearing
    /// under the FX bar a milestone later.
    /// The width a 1440 × 900 window actually gives each column: the
    /// pane less the two capped strips and the centre gutter, halved.
    /// This is the configuration to hold, not the column's floor — the
    /// floor only happens on a 960 pt window, where the pane is shorter
    /// too, and asserting a narrow width against a wide window's height
    /// is a configuration nobody runs.
    private var columnWidthAt1440: CGFloat {
        (1440 - DubLayout.performanceWaveformWidthCap * 2
            - DubLayout.phaseMeterGutterWidth - 2) / 2
    }

    /// The column fits the pane a 1440 × 900 window produces.
    ///
    /// It did not, briefly: the cue bank chose its column count with a
    /// `ViewThatFits` ladder, and at a narrow width it fell to a single
    /// column of eight rows — 128 pt taller than the pane. The bank is
    /// two columns at every width now, which is both what the surface
    /// wants and what makes this assertion hold without a scroll
    /// fallback underneath it.
    /// Rig, 2026-09-24: "I don't understand how to finish a review —
    /// there's no button." There was: Encode & Import sat in the
    /// review panel's footer, and the Prep region reserved only the pad
    /// bar's height for the panel that replaces the pads, so the footer
    /// was drawn under the library. The region has to ask for what the
    /// panel needs.
    func test_ripReviewPanel_fitsThePrepRegion() {
        for count in 1...8 {
            let segments = (0..<count).map {
                RipSegmentUi(
                    index: UInt32($0), startSecs: Double($0) * 300, endSecs: Double($0 + 1) * 300,
                    title: "A title long enough to crowd the row", artist: "An artist",
                    album: "An album", genre: "Dub", year: "1976")
            }
            let state = RipReviewPanelState(
                mode: .review, sideDurationSecs: Double(count) * 300, segments: segments)
            let needed = fittingSize(RipReviewPanel(state: state), width: 1100).height
            XCTAssertLessThanOrEqual(
                needed, RipReviewPanel.preferredHeight(rows: count) + 0.5,
                "\(count) tracks: the review panel needs \(needed) pt")
        }
    }

    /// The deck region is cut to the columns' own height (2026-11-14),
    /// so the column fits by construction; what has to hold is the rest:
    /// on a 1440 × 900 window the column, the rack bar under it and the
    /// library's floor must all fit.
    func test_deckColumn_fitsThePane_onALaptopScreen() {
        let size = fittingSize(
            DeckColumn(state: Self.columnFixture) {
                // The overview at its drawn height: a bare `Color.clear`
                // measures 0 pt and under-measured the column by 56.
                Color.clear.frame(height: DubLayout.deckColumnOverviewHeight)
            },
            width: columnWidthAt1440)
        let total = 900 - DubLayout.statusStripHeight - 1
        XCTAssertLessThanOrEqual(
            size.height + DubLayout.rackBarHeight + 1 + DubLayout.libraryMinHeight, total + 0.5,
            "the deck column and the rack bar leave the library less than its floor at 1440 × 900")
    }

    /// The deck pane is cut to the column's height, and the SIGNAL panel
    /// lies over it, so the panel has to fit that height with its scope
    /// still readable. Rig, 2026-11-26: it needed 490 pt of a 438 pt
    /// pane, stretched its deck's row, pushed the other deck down and
    /// hid CALIBRATE. The scope gives way now; this holds the floor.
    @MainActor
    func test_signalPanel_fitsTheDeckColumn_withItsScope() {
        let column = fittingSize(
            DeckColumn(state: Self.columnFixture) {
                Color.clear.frame(height: DubLayout.deckColumnOverviewHeight)
            },
            width: columnWidthAt1440).height
        let floor = fittingSize(
            DeckSignalPanel(engine: DubEngine(), side: .a, deckIdx: 0),
            width: DubLayout.deckSignalPanelWidth).height
        XCTAssertGreaterThanOrEqual(floor, SignalScopeView.minHeight, "the panel measured short of its rows")
        XCTAssertLessThanOrEqual(
            floor + SignalScopeView.scopeLeast, column + 0.5,
            "the panel needs \(floor) pt and a \(SignalScopeView.scopeLeast) pt scope in a \(column) pt deck column")
    }

    /// Shut, the drawer keeps its panel's width with nothing in it: the
    /// offset that hides the panel moves the tab by that width, and when
    /// the width went with the content the tab went off the screen
    /// (2026-11-26).
    @MainActor
    func test_shutSignalDrawer_keepsItsTabOnTheEdge() {
        let host = NSHostingView(rootView: DeckSignalSlideOut(
            engine: DubEngine(), side: .a, deckIdx: 0, drawer: SignalDrawer()))
        host.layoutSubtreeIfNeeded()
        XCTAssertEqual(
            host.fittingSize.width, DubLayout.deckSignalPanelWidth + DubLayout.deckSignalTabWidth,
            accuracy: 0.5)
    }

    /// The SIGNAL tab stands clear above the overview, whose outer end is
    /// the jump-to-start button: side by side, a press meant for one could
    /// land on the other (Daniel, 2026-12-23).
    @MainActor
    func test_signalTab_standsClearOfTheJumpToStartButton() {
        final class Found { var top: CGFloat? }
        let found = Found()
        let width = columnWidthAt1440
        let host = NSHostingView(rootView: DeckColumn(state: Self.columnFixture) {
            GeometryReader { geo -> Color in
                found.top = geo.frame(in: .named("column")).minY
                return Color.clear
            }
            .frame(height: DubLayout.deckColumnOverviewHeight)
        }
        .coordinateSpace(name: "column")
        .frame(width: width))
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        host.layoutSubtreeIfNeeded()
        let tabFoot = DubLayout.deckSignalTabTop + DubLayout.deckSignalTabHeight
        XCTAssertGreaterThanOrEqual(
            found.top ?? 0, tabFoot + DubSpacing.sm,
            "the tab ends at \(tabFoot), the overview starts at \(String(describing: found.top))")
    }

    /// The column's floor has to hold the trigger row — the scratch
    /// pads, the loop at its narrowest and the echo — because the three
    /// never wrap. If any floor grows or the column's shrinks, the ×2
    /// stepper clips — which the pad column did for a whole milestone,
    /// rendering labels as "UE" and "OOP".
    func test_deckColumn_floorHoldsTheTriggerRow() {
        // The column's own padding at its widest: the signal tab's
        // inset on the outer edge, `md` on the inner.
        let padding = DubLayout.deckSignalTabWidth + DubSpacing.sm + DubSpacing.md
        XCTAssertGreaterThanOrEqual(
            DubLayout.performanceDeckColumnMinWidth - padding,
            DubLayout.deckColumnScratchRowMinWidth + DubSpacing.md
                + LoopEngine.minWidth + DubSpacing.md + DubLayout.deckColumnEchoWidth,
            "the column floor no longer fits scratch · loop · echo on one row")
    }

    /// The readouts are read while beatmatching, so a digit arriving
    /// in one slot must not move its neighbours. Every value the row
    /// can print — the dashes of an empty deck, a two-digit BPM, a
    /// pitch that gained a sign and a digit, a scratch's runaway rate
    /// — has to lay out at exactly the same width.
    func test_readouts_holdTheirWidth_acrossEveryValue() {
        func width(bpm: Double?, key: String?, pitch: Double?, trailing: Bool) -> CGFloat {
            let state = DeckHeaderState(
                isLive: true, source: .file,
                trackTitle: nil, trackArtist: nil,
                bpm: bpm, pitchPercent: pitch,
                key: key, formatChip: nil, timeRow: nil,
                isMaster: false, isPlaying: pitch != nil,
                isPanicPlay: false, useTimecodeToggle: false,
                gridLocked: false, gridDriftQuality: nil)
            let host = NSHostingView(
                rootView: DeckReadouts(header: DeckColumnHeader(state), trailing: trailing))
            host.layoutSubtreeIfNeeded()
            return host.fittingSize.width
        }
        let cases: [(Double?, String?, Double?)] = [
            (92.5, "7A", 0.4),
            (133.0, "12B", -12.3),
            (176.0, "1A", 8.0),
            (261.0, "6A", -250.7),
        ]
        // Both decks: A hangs the slots from the right, B from the left.
        for trailing in [false, true] {
            let empty = width(bpm: nil, key: nil, pitch: nil, trailing: trailing)
            for (bpm, key, pitch) in cases {
                XCTAssertEqual(
                    width(bpm: bpm, key: key, pitch: pitch, trailing: trailing), empty,
                    accuracy: 0.5,
                    "\(String(describing: bpm)) · \(String(describing: key)) · "
                        + "\(String(describing: pitch)) trailing=\(trailing)")
            }
        }
    }

    /// A row of loop controls as tall as the echo beside it — the pair
    /// has to read as one row, which is the point of the shared token.
    /// `NSHostingView` sizes the row itself, so this holds the drawn
    /// height and not just the parameter.
    func test_loopRow_standsAsTallAsTheEcho() {
        let size = fittingSize(
            LoopEngine(
                activeBeats: 2, engaged: true, hasTrack: true,
                onLoop: { _ in }, onScale: { _ in }, onExit: {}),
            width: 400)
        XCTAssertEqual(size.height, DubLayout.deckColumnEchoHeight, accuracy: 0.5)
    }

    // MARK: - The DUB FX channel

    /// Every unit in: the rack at its tallest.
    private static let fxRackFixture: FxChannelState = {
        var s = FxChannelState()
        s.side = .b
        s.input = .send
        s.inputPair = "3–4"
        s.active = [true, true, true, true]
        s.motion = false
        return s
    }()

    private final class ReportedHeight { var height: CGFloat = 0 }

    /// What a view reports under `DeckColumnHeightKey` once laid out,
    /// in a host far taller than it so nothing is squeezed.
    @MainActor
    private func reportedDeckColumnHeight(_ view: some View, width: CGFloat) -> CGFloat {
        let reported = ReportedHeight()
        let host = NSHostingView(
            rootView: view.frame(width: width)
                .onPreferenceChange(DeckColumnHeightKey.self) { reported.height = $0 })
        host.frame = CGRect(x: 0, y: 0, width: width, height: 2000)
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        return reported.height
    }

    /// With a deck on DUB FX the rack stands where that deck's column
    /// would, and the deck region is cut to what the columns report. The
    /// rack reported nothing (rig, 2026-11-27): the region shrank to deck
    /// A's THRU column, the rack ran off its foot below the Space Echo's
    /// knobs, and the row, as tall as the rack, centred deck A in it —
    /// ~85 pt down, its TEMPO row and ECHO OUT cut off.
    @MainActor
    func test_fxRack_reportsItsHeightToTheDeckRegion() {
        let natural = fittingSize(FxRackColumn(state: Self.fxRackFixture), width: columnWidthAt1440).height
        let reported = reportedDeckColumnHeight(FxRackColumn(state: Self.fxRackFixture), width: columnWidthAt1440)
        XCTAssertGreaterThan(natural, 0)
        XCTAssertEqual(
            reported, natural, accuracy: 1,
            "the rack reported \(reported) pt to the deck region and needs \(natural) pt")
    }

    /// The rack, the rack bar under it and the library's floor fit a
    /// 1440 × 900 window, as the deck column does.
    func test_fxRack_fitsThePane_onALaptopScreen() {
        let size = fittingSize(FxRackColumn(state: Self.fxRackFixture), width: columnWidthAt1440)
        let total = 900 - DubLayout.statusStripHeight - 1
        XCTAssertLessThanOrEqual(
            size.height + DubLayout.rackBarHeight + 1 + DubLayout.libraryMinHeight, total + 0.5,
            "the FX rack needs \(size.height) pt; with the rack bar it leaves the library less than "
                + "its floor at 1440 × 900")
    }

    // MARK: - The global rack bar

    func test_rackBar_fitsItsHeightToken() {
        let size = fittingSize(
            GlobalRackBar(state: .fixture(focus: .a)), width: 1440)
        XCTAssertLessThanOrEqual(
            size.height, DubLayout.rackBarHeight + 0.5,
            "rack bar content is taller than rackBarHeight")
    }

    /// Folded, the bar is its one-line strip and no taller.
    func test_rackBar_foldedFitsItsHeightToken() {
        let size = fittingSize(
            GlobalRackBar(state: .fixture(focus: .a), folded: true), width: 1440)
        XCTAssertLessThanOrEqual(
            size.height, DubLayout.rackBarFoldedHeight + 0.5,
            "folded rack strip is taller than rackBarFoldedHeight")
    }

    /// Folding the rack hands its height to the library and to nothing
    /// else: the deck side shrinks by exactly the bar's difference, so
    /// the waveform region keeps its height and nothing above the fold
    /// moves.
    func test_foldingTheRackGivesTheLibraryTheSpace() {
        let total: CGFloat = 900 - DubLayout.statusStripHeight
        let budget = DubLayout.rackBarHeight + 1
        let open = DeckLibrarySplit<EmptyView, EmptyView>.deckHeight(
            mode: .timecode, total: total,
            deckChrome: budget, deckChromeBudget: budget,
            deckMinimum: DubLayout.waveformMinHeight)
        let folded = DeckLibrarySplit<EmptyView, EmptyView>.deckHeight(
            mode: .timecode, total: total,
            deckChrome: DubLayout.rackBarFoldedHeight + 1, deckChromeBudget: budget,
            deckMinimum: DubLayout.waveformMinHeight)
        let freed = DubLayout.rackBarHeight - DubLayout.rackBarFoldedHeight
        XCTAssertEqual(open - folded, freed, accuracy: 0.5,
                       "the library should gain exactly what the bar gave up")
        XCTAssertEqual(open - budget, folded - (DubLayout.rackBarFoldedHeight + 1), accuracy: 0.5,
                       "the waveform region must not move when the rack folds")
    }

    func test_rackBar_fitsTheNarrowestSupportedWindow() {
        let size = fittingSize(
            GlobalRackBar(state: .fixture(focus: .a)),
            width: DubLayout.mainWindowMinWidth)
        XCTAssertLessThanOrEqual(
            size.width, DubLayout.mainWindowMinWidth + 0.5,
            "rack bar overflows the minimum window width")
    }

    // MARK: - The Prep grid

    /// Three columns must fit the narrowest supported window, or the
    /// LOOP row clips — which is why the grid is a plain `HStack` with
    /// measured widths rather than a `LazyVGrid` distributing equal
    /// ones.
    ///
    /// The margin here is small by design (the columns are sized to
    /// their content), so if a future Prep section is wider than its
    /// column this fails immediately rather than shipping a clipped
    /// pad. The documented remedy at that point is a two-column
    /// `ViewThatFits` candidate — not a bigger minimum window.
    /// `prepPadBarMinHeight`'s doc comment asks for a re-measure whenever a
    /// Prep section changes, and `PrepRack` replaced every section at once.
    /// This asserts the floor is derived from what the surface actually
    /// needs — including the 56 pt rip lane, which renders *inside*
    /// `prepPadRows` and which three separate estimates have dropped.
    /// Prep hands the library everything the deck does not draw. The
    /// drag handle that used to decide this is gone; the rule replacing
    /// it has to be checked, because getting it wrong silently starves
    /// one half.
    func test_prepGivesTheLibraryEverythingLeftOver() {
        let total: CGFloat = 900
        let chrome: CGFloat = 0
        let deck = DeckLibrarySplit<EmptyView, EmptyView>.deckHeight(
            mode: .prep, total: total,
            deckChrome: chrome, deckMinimum: DubLayout.prepRegionMinHeight)
        XCTAssertEqual(deck, DubLayout.prepRegionMinHeight,
                       "Prep's deck should size to its content, not a fraction")
        XCTAssertGreaterThan(total - deck, DubLayout.libraryMinHeight,
                             "the library takes the remainder")
    }

    /// Performance sizes the deck region to the deck columns and gives
    /// the rest to the library — the strip as tall as the controls beside
    /// it, the rack bar straight under them (2026-11-14). It held 68 %
    /// for the decks before, which left a third of the strip running past
    /// the columns over a starved library.
    func test_performanceSizesTheDeckToItsColumns() {
        let total: CGFloat = 900
        let columns: CGFloat = 390
        let chrome = DubLayout.rackBarHeight + 1
        let deck = DeckLibrarySplit<EmptyView, EmptyView>.deckHeight(
            mode: .timecode, total: total,
            deckChrome: chrome, deckMinimum: columns)
        XCTAssertEqual(deck, columns + chrome, accuracy: 0.5)
        XCTAssertGreaterThan(total - deck, DubLayout.libraryMinHeight)
    }

    /// On a window too short for both, the deck yields first and the
    /// library keeps its floor — the same degradation order the drag
    /// used to enforce.
    func test_shortWindowProtectsTheLibraryFloor() {
        let total: CGFloat = 420
        for mode in [EngineMode.prep, .timecode] {
            let deck = DeckLibrarySplit<EmptyView, EmptyView>.deckHeight(
                mode: mode, total: total,
                deckChrome: 0, deckMinimum: DubLayout.prepRegionMinHeight)
            XCTAssertGreaterThanOrEqual(
                total - deck, DubLayout.libraryMinHeight, "\(mode)")
        }
    }

    func test_prepRackFitsItsHeightFloor() {
        let rack = fittingSize(
            PrepRack(state: PrepRackState(hasTrack: true)),
            width: DubLayout.mainWindowMinWidth - DubSpacing.lg * 2)
        // The bar is the rack plus its own vertical padding. The rip
        // lane is *not* reserved for: it renders only during a capture,
        // and it is leaving Prep for its own surface. Reserving for it
        // permanently cost ~110 pt of every session.
        let needed = rack.height + DubSpacing.sm * 2
        XCTAssertLessThanOrEqual(
            needed, DubLayout.prepPadBarMinHeight,
            "the Prep bar's floor no longer covers what it draws — "
                + "rack \(rack.height), needed \(needed)")
        // And it must not be wildly generous either: a floor far above the
        // content is height taken from the waveform for nothing.
        XCTAssertGreaterThan(
            needed + 30, DubLayout.prepPadBarMinHeight,
            "the floor is over-reserved — give the height back to the strip")
    }

    /// The three sections have to fit side by side at the narrowest
    /// supported window, or the surface starts scrolling sideways.
    func test_prepRackFitsTheNarrowestWindow() {
        let size = fittingSize(
            PrepRack(state: PrepRackState(hasTrack: true)),
            width: DubLayout.mainWindowMinWidth - DubSpacing.lg * 2)
        // Two sections, one gap: Prep dropped the reserved loop
        // gutter and the cue bank took the width.
        XCTAssertLessThanOrEqual(
            DubLayout.prepCueColumn + DubLayout.prepSampleShelfMin + DubSpacing.xl,
            DubLayout.mainWindowMinWidth - DubSpacing.lg * 2,
            "cue + shelf no longer fit at 960")
        XCTAssertGreaterThan(size.width, 0)
    }

    func test_prepGrid_fitsTheNarrowestSupportedWindow() {
        let available = DubLayout.mainWindowMinWidth - 2 * DubSpacing.lg
        XCTAssertLessThanOrEqual(
            DubLayout.prepPadGridIntrinsicWidth, available,
            "Prep's three columns overflow the minimum window")
    }

    // MARK: - The library sidebar

    /// The one pane boundary the DJ places. It opens at the default
    /// until dragged, and only a real width counts as having been.
    func test_librarySidebar_opensAtItsDefaultUntilDragged() {
        let suite = "PerformanceLayoutTests.librarySidebar"
        guard let defaults = UserDefaults(suiteName: suite) else {
            return XCTFail("no defaults suite")
        }
        defaults.removePersistentDomain(forName: suite)

        XCTAssertEqual(
            LibrarySidebarDivider.storedWidth(from: defaults),
            DubLayout.librarySidebarDefaultWidth)

        LibrarySidebarDivider.store(312, to: defaults)
        XCTAssertEqual(LibrarySidebarDivider.storedWidth(from: defaults), 312)

        for junk in [CGFloat(0), -40, .nan, .infinity] {
            LibrarySidebarDivider.store(junk, to: defaults)
            XCTAssertEqual(
                LibrarySidebarDivider.storedWidth(from: defaults), 312,
                "\(junk) should not have been written")
        }
        defaults.removePersistentDomain(forName: suite)
    }

    /// Wherever the handle is dragged at the narrowest supported
    /// window, the sidebar stays inside its tokens and the track list
    /// keeps its floor.
    func test_librarySidebar_clampsToItsTokens_atTheMinimumWindow() {
        let total = DubLayout.mainWindowMinWidth
        for wanted in stride(from: CGFloat(-200), through: 2_000, by: 20) {
            let width = LibrarySidebarDivider.width(wanted: wanted, total: total)
            XCTAssertGreaterThanOrEqual(
                width, DubLayout.librarySidebarMinWidth, "at \(wanted)")
            XCTAssertLessThanOrEqual(
                width, DubLayout.librarySidebarMaxWidth, "at \(wanted)")
            XCTAssertGreaterThanOrEqual(
                total - 1 - width, DubLayout.libraryTrackPaneMinWidth,
                "track list lost its floor at \(wanted)")
        }
        // Inside the band the request is honoured, or the handle would
        // not follow the pointer — to the point, so the pane edge sits
        // on a pixel.
        XCTAssertEqual(LibrarySidebarDivider.width(wanted: 250, total: total), 250)
        XCTAssertEqual(LibrarySidebarDivider.width(wanted: 250.4, total: total), 250)
        XCTAssertEqual(LibrarySidebarDivider.width(wanted: 250.6, total: total), 251)
    }

    /// The property that keeps the panes from overlapping: the sidebar
    /// never asks for more than there is, whatever it is offered.
    func test_librarySidebar_neverExceedsTheSpace() {
        for total in [CGFloat(0), 40, 300, 700, 960, 1_440, 5_000] {
            for wanted in [CGFloat(-1), 0, 200, 420, 10_000, .nan] {
                let width = LibrarySidebarDivider.width(wanted: wanted, total: total)
                XCTAssertGreaterThanOrEqual(width, 0, "\(total)/\(wanted)")
                XCTAssertLessThanOrEqual(width, total, "\(total)/\(wanted)")
            }
        }
        // A non-finite offer is not a layout; fall back rather than
        // propagate the NaN into a frame.
        for total in [CGFloat.nan, .infinity] {
            XCTAssertEqual(
                LibrarySidebarDivider.width(wanted: 200, total: total),
                DubLayout.librarySidebarDefaultWidth)
        }
    }

    // MARK: - Token coupling

    /// The sidebar's ceiling, its divider and the track list's floor
    /// have to fit the minimum window together, or the clamp starts
    /// trading one floor against the other on a supported screen.
    func test_librarySidebar_tokensFitTheMinimumWindow() {
        XCTAssertLessThanOrEqual(
            DubLayout.librarySidebarMaxWidth + 1 + DubLayout.libraryTrackPaneMinWidth,
            DubLayout.mainWindowMinWidth,
            "sidebar ceiling plus track-list floor exceed the minimum window")
        XCTAssertGreaterThanOrEqual(
            DubLayout.librarySidebarDefaultWidth, DubLayout.librarySidebarMinWidth)
        XCTAssertLessThanOrEqual(
            DubLayout.librarySidebarDefaultWidth, DubLayout.librarySidebarMaxWidth)
    }

    /// The deck pane has to hold the pad column, the overview, its gap
    /// and a waveform no narrower than the floor. If a token grows past
    /// that, this fails before anyone sees a clipped pane.
    func test_deckPane_tokensFitTheMinimumWindow() {
        let pane = (DubLayout.mainWindowMinWidth
            - DubLayout.phaseMeterGutterWidth - 2) / 2
        let fixed = DubLayout.performancePadColumnWidth
            + DubLayout.deckOverviewWidth
            + DubLayout.deckOverviewGap
        XCTAssertLessThanOrEqual(
            fixed + DubLayout.performanceWaveformMinWidth, pane + 0.5,
            "deck pane cannot fit its fixed columns plus a minimum "
                + "waveform at the smallest supported window")
    }

    /// The loop row never slides under a press (Daniel, 2026-11-16): idle
    /// it shows 1 · 2 · 4 · 8 (start 3), and engaging any of those keeps
    /// it there. A resize past an end moves it the least that shows the
    /// loop, and never past the ladder's ends.
    func testTheLoopRowStaysPutUnderAPress() {
        let sizes = LoopEngine.sizes
        for beats in [1.0, 2, 4, 8] {
            let idx = try! XCTUnwrap(sizes.firstIndex(of: beats))
            XCTAssertEqual(LoopEngine.window(base: 3, showing: idx), 3, "pressing \(beats)")
        }
        // ×2 from 8 → 16: one step right. ÷2 from 1 → 1/2: one step left.
        XCTAssertEqual(LoopEngine.window(base: 3, showing: sizes.firstIndex(of: 16)!), 4)
        XCTAssertEqual(LoopEngine.window(base: 3, showing: sizes.firstIndex(of: 0.5)!), 2)
        XCTAssertEqual(LoopEngine.window(base: 0, showing: 0), 0)
        XCTAssertEqual(LoopEngine.window(base: 9, showing: 7), sizes.count - LoopEngine.windowSize)
    }
}
