//
//  RipSnapshotTests.swift
//  DubTests
//
//  M26a — snapshot coverage for the vinyl-rip chrome: the recording
//  panel, the review/encode panel, the per-segment card, and
//  the split-marker overlay over a synthetic bucket field. All the
//  rip views are pure functions of value structs (no FFI), so the
//  suite renders them without the engine.
//
//  First run records new references and reports them as failures;
//  the committed PNGs make subsequent runs pass (same contract as
//  PerformanceSnapshotTests).
//

import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

final class RipSnapshotTests: XCTestCase {

    /// Render a SwiftUI view at a fixed size to a deterministic PNG.
    /// (Mirrors `PerformanceSnapshotTests.snap` — kept local because
    /// the helper is deliberately file-private there.)
    private func snap(
        _ view: some View,
        width: CGFloat,
        height: CGFloat,
        named name: String,
        file: StaticString = #filePath,
        testName: String = #function,
        line: UInt = #line
    ) {
        let sized = view.frame(width: width, height: height)
        let host = NSHostingView(rootView: sized)
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(
        // Anti-aliasing is not reproducible across machines or OS
        // versions. Eight baselines here were failing with a *visually
        // identical* render — 310 differing bytes out of 1.25 MB, max
        // delta 16/255 — and were misdiagnosed as views that had moved.
        // `PixelDiff.view` passes over that per-pixel noise; a real
        // layout change moves far more than this and still fails.
            of: host, as: PixelDiff.view(), named: name,
            file: file, testName: testName, line: line)
    }

    private func deckBg<V: View>(_ v: V) -> some View {
        v.padding(DubSpacing.md).background(DubColor.surface0)
    }

    // MARK: - RipRecordPanel

    private func snapPanel(_ state: RipRecordState, named name: String, testName: String = #function) {
        snap(deckBg(RipRecordPanel(state: state)),
             width: 1_280, height: RipRecordPanel.height + 24, named: name, testName: testName)
    }

    /// Waiting for the needle. The meter is live, so a silent input is
    /// visibly silent before anything has started.
    func test_ripRecordPanel_armed() {
        snapPanel(RipRecordState(armed: true, levelPeak: 0.02, levelRms: 0.01), named: "armed")
    }

    /// A side from before waits to be imported: offered on the note's line,
    /// so the panel is as high as without it, and still whole where the
    /// window is narrow.
    func test_ripRecordPanel_unfinished() {
        let state = RipRecordState(
            armed: true, levelPeak: 0.02, levelRms: 0.01,
            unfinished: RipUnfinished(recordedSecs: 834, others: 1))
        snapPanel(state, named: "unfinished")
        snap(deckBg(RipRecordPanel(state: state)),
             width: 928, height: RipRecordPanel.height + 24, named: "unfinished-narrow")
        XCTAssertEqual(
            RipUnfinished(recordedSecs: 1_324, wasInterrupted: true).text, "Interrupted rip · 22:04")
    }

    func test_ripRecordPanel_recording() {
        snapPanel(
            RipRecordState(elapsedSecs: 754, levelPeak: 0.62, levelRms: 0.21), named: "recording")
    }

    /// Latched off when it last hit full scale, not off this poll's peak.
    func test_ripRecordPanel_clipping() {
        snapPanel(
            RipRecordState(
                elapsedSecs: 61, levelPeak: 0.995, levelRms: 0.55, clippedSecsAgo: 0.4),
            named: "clipping")
    }

    /// The Mac did not keep up twice: said while the record still turns,
    /// and it stays until the side is over.
    func test_ripRecordPanel_dropouts() {
        var state = RipRecordState(
            elapsedSecs: 2_399, levelPeak: 0.5, levelRms: 0.18, dropoutSecs: [461.2])
        XCTAssertEqual(state.dropoutText, "DROPOUT 7:41")
        state.dropoutSecs.append(700)
        snapPanel(state, named: "dropouts")
    }

    func test_ripFailedBar() {
        snap(deckBg(RipFailedBar(message: "Input lost — the interface was disconnected.")),
             width: 720, height: 64, named: "failed")
    }

    // MARK: - RipReviewPanel

    private var threeSegments: [RipSegmentUi] {
        [
            RipSegmentUi(index: 0, startSecs: 0, endSecs: 452,
                         title: "King Tubby Meets Rockers Uptown",
                         artist: "Augustus Pablo",
                         album: "King Tubbys Meets Rockers Uptown",
                         genre: "Dub", year: "1976"),
            RipSegmentUi(index: 1, startSecs: 452, endSecs: 878,
                         title: "Stop Them Jah",
                         artist: "Augustus Pablo",
                         album: "", genre: "Dub", year: ""),
            RipSegmentUi(index: 2, startSecs: 878, endSecs: 1361),
        ]
    }

    func test_ripReviewPanel_threeSegments() {
        // Track 2 is the one rolling: exactly one card shows a pause
        // glyph, and which one is the playhead's business.
        let state = RipReviewPanelState(
            mode: .review,
            sideDurationSecs: 1361,
            segments: threeSegments,
            playingIndex: 1)
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1200, height: 300, named: "review-3-segments")
    }

    /// Where sound is missing, by track; a place no file will have is
    /// not mentioned.
    func test_ripReviewPanel_dropouts() {
        var state = RipReviewPanelState(
            mode: .review,
            sideDurationSecs: 1361,
            segments: threeSegments,
            dropoutSecs: [461.2, 1200])
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1200, height: 300, named: "review-dropouts")
        XCTAssertEqual(state.dropoutNote, "Sound missing at 7:41 (track 2), 20:00 (track 3)")
        state.segments[2].dropped = true
        XCTAssertEqual(state.dropoutNote, "Sound missing at 7:41 (track 2)")
        state.segments[1].dropped = true
        XCTAssertNil(state.dropoutNote)
    }

    func test_ripReviewPanel_encodingOneFailed() {
        let state = RipReviewPanelState(
            mode: .failed,
            sideDurationSecs: 1361,
            segments: threeSegments,
            jobDots: [.done, .failed, .done],
            overallStatus: "Track 2 failed: encoder error.")
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1200, height: 300, named: "encoding-one-failed")
    }

    func test_ripReviewPanel_encodingRunning() {
        let state = RipReviewPanelState(
            mode: .encoding,
            sideDurationSecs: 1361,
            segments: threeSegments,
            jobDots: [.running, .running, .running],
            overallStatus: "Encoding 3 tracks…")
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1200, height: 300, named: "encoding-running")
    }

    func test_ripReviewPanel_done() {
        let state = RipReviewPanelState(
            mode: .done,
            sideDurationSecs: 1361,
            segments: threeSegments,
            jobDots: [.done, .done, .done])
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1200, height: 300, named: "done")
    }

    // MARK: - Tracklist rows

    func test_ripTrackRow_empty() {
        let segment = RipSegmentUi(index: 1, startSecs: 452, endSecs: 878)
        snap(deckBg(RipTrackRow(segment: segment, position: "2")),
             width: 1100, height: 70, named: "empty")
    }

    func test_ripTrackRow_filledPlaying() {
        let segment = RipSegmentUi(
            index: 0, startSecs: 0, endSecs: 452,
            title: "King Tubby Meets Rockers Uptown",
            artist: "Augustus Pablo",
            album: "King Tubbys Meets Rockers Uptown",
            genre: "Dub", year: "1976")
        snap(deckBg(RipTrackRow(segment: segment, position: "1", isPlaying: true)),
             width: 1100, height: 70, named: "filled-playing")
    }

    /// Identify came back: the names sit in amber where the placeholders
    /// were, with Use in the title field — nothing is the track's name
    /// until it is taken.
    func test_ripTrackRow_suggested() {
        let segment = RipSegmentUi(index: 3, startSecs: 887, endSecs: 1370)
        let suggestion = RipSegmentMetadata(
            title: "Skanking Easy", artist: "Augustus Pablo",
            album: "King Tubbys Meets Rockers Uptown", genre: "Dub", year: "1976")
        snap(deckBg(RipTrackRow(segment: segment, position: "4", suggestion: suggestion)),
             width: 1100, height: 70, named: "suggested")
    }

    /// A nine-second piece at the head of the side: the length reads
    /// amber and the row asks — it never decides.
    func test_ripTrackRow_shortPiece() {
        let segment = RipSegmentUi(index: 0, startSecs: 0, endSecs: 9)
        snap(deckBg(RipTrackRow(
                segment: segment, position: "1", shortReason: "probably the lead-in")),
             width: 1100, height: 70, named: "short-piece")
    }

    /// Left out: a thin hatched line, not a full row.
    func test_ripDroppedRow() {
        let segment = RipSegmentUi(index: 0, startSecs: 0, endSecs: 9, dropped: true)
        snap(deckBg(RipDroppedRow(segment: segment, position: "1", reason: "probably the lead-in")),
             width: 1100, height: 70, named: "dropped")
    }

    // MARK: - Split-marker overlay

    /// Deterministic synthetic side envelope so the overlay is
    /// judged against a realistic bucket field.
    private var syntheticBuckets: [OverviewBucket] {
        (0..<480).map { i in
            let t = Float(i) / 480
            let a = 0.25 + 0.6 * abs(sin(t * 23)) * (0.5 + 0.5 * t)
            return OverviewBucket(peak: a, rms: a * 0.7)
        }
    }

    private func overlayField(
        selected: RipOverlaySelection? = nil,
        trim: RipTrimUi? = nil,
        dropouts: [Double] = [],
        names: [String] = ["", "", ""]
    ) -> some View {
        ZStack {
            RipLiveOverviewCanvas(buckets: syntheticBuckets)
            RipSplitMarkerOverlay(
                markers: [
                    RipMarkerUi(id: 1, secs: 452, label: names[1]),
                    RipMarkerUi(id: 2, secs: 878, label: names[2]),
                ],
                durationSecs: 1361,
                openingLabel: names[0],
                trim: trim,
                dropoutSecs: dropouts,
                initialSelection: selected)
        }
        .frame(height: DubLayout.deckOverviewHeight)
    }

    /// The untrimmed case, which also proves a `nil` trim renders
    /// exactly as it did before trims existed.
    func test_ripSplitOverlay_twoMarkers() {
        snap(overlayField(),
             width: 900, height: DubLayout.deckOverviewHeight,
             named: "two-markers")
    }

    /// The first track has a name too, though no marker begins it (Daniel,
    /// 2026-12-31), and a long one stops where the next track starts.
    func test_ripSplitOverlay_names() {
        snap(overlayField(trim: Self.sideTrim, names: [
                "Cypress Hill — Looking Through the Eye of a Pig (Instrumental Version)",
                "Cypress Hill — Checkmate", "Cypress Hill — From the Window of My Room",
             ]),
             width: 900, height: DubLayout.deckOverviewHeight,
             named: "names")
    }

    func test_ripSplitOverlay_dropouts() {
        snap(overlayField(dropouts: [461.2, 1200]),
             width: 900, height: DubLayout.deckOverviewHeight,
             named: "dropouts")
    }

    func test_ripSplitOverlay_selected() {
        snap(overlayField(selected: .split(2)),
             width: 900, height: DubLayout.deckOverviewHeight,
             named: "selected")
    }

    private static let sideTrim = RipTrimUi(startSecs: 21, endSecs: 1290)

    func test_ripSplitOverlay_trimmed() {
        snap(overlayField(trim: Self.sideTrim),
             width: 900, height: DubLayout.deckOverviewHeight,
             named: "trimmed")
    }

    /// Paired with `test_ripSplitOverlay_selected`, this is the gate
    /// on "a trim bracket is visually distinct from a split marker".
    func test_ripSplitOverlay_trimStartSelected() {
        snap(overlayField(selected: .trimStart, trim: Self.sideTrim),
             width: 900, height: DubLayout.deckOverviewHeight,
             named: "trim-start-selected")
    }

    func test_ripSplitOverlay_trimEndSelected() {
        snap(overlayField(selected: .trimEnd, trim: Self.sideTrim),
             width: 900, height: DubLayout.deckOverviewHeight,
             named: "trim-end-selected")
    }
    // MARK: - Past rips ("Real Records")

    private static let pastRips = [
        RipPastSessionUi(sessionDir: "/rips/20260828-221148", name: "20260828-221148",
                         recordedSecs: 2263, trackCount: 10, artist: "Lack of Afro",
                         titles: ["Press On", "Touch My Soul", "Wait a Minute", "Roderigo",
                                  "Pure Filth", "The Outsider", "Cold Soul", "Closing In"],
                         splitGeneration: 1),
        RipPastSessionUi(sessionDir: "/rips/20260822-124412", name: "20260822-124412",
                         recordedSecs: 1483, trackCount: 4, titles: ["Checkmate", "A to the K"],
                         splitGeneration: 2),
        RipPastSessionUi(sessionDir: "/rips/20260614-093001", name: "20260614-093001",
                         recordedSecs: 444, trackCount: 1, splitGeneration: 1),
    ]

    /// A side goes by what is on it, and its date is the DJ's own clock: the
    /// folder is named in UTC, and one recorded at 14:49 in Berlin said 13:49.
    func testASideGoesByItsNamesAndTheClockOnTheWall() throws {
        let berlin = try XCTUnwrap(TimeZone(identifier: "Europe/Berlin"))
        XCTAssertEqual(
            Self.pastRips[2].dateText(in: berlin), "14 Jun 2026, 11:30")
        XCTAssertEqual(Self.pastRips[1].nameText, "Checkmate, A to the K")
        XCTAssertTrue(Self.pastRips[0].nameText.hasPrefix("Lack of Afro — Press On, Touch My Soul"))
        XCTAssertEqual(Self.pastRips[2].nameText, Self.pastRips[2].dateText())
    }

    func test_realRecordsCaption() {
        for shown in [RealRecordsCaption.Shown.tracks, .sides] {
            snap(RealRecordsCaption(shown: shown), width: 700, height: 32, named: "\(shown)")
        }
    }

    func test_ripPastSessions_list() {
        snap(RipPastSessionsPane(state: RipPastSessionsPaneState(sessions: Self.pastRips)),
             width: 700, height: 220, named: "list")
    }

    func test_ripPastSessions_blockedByMode() {
        snap(RipPastSessionsPane(
                state: RipPastSessionsPaneState(
                    sessions: Self.pastRips,
                    blockedReason: "Switch to PREP to re-split a side.")),
             width: 700, height: 220, named: "blocked-by-mode")
    }

    /// The state most users see first.
    func test_ripPastSessions_empty() {
        snap(RipPastSessionsPane(state: RipPastSessionsPaneState()),
             width: 700, height: 140, named: "empty")
    }

    /// A trimmed side names what it is dropping. The note is
    /// conditional on a non-zero trim, so the four untrimmed panel
    /// baselines are unchanged.
    func test_ripReviewPanel_trimmed() {
        let state = RipReviewPanelState(
            mode: .review,
            sideDurationSecs: 1218,
            trimmedSecs: 143,
            segments: threeSegments)
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1200, height: 300, named: "trimmed")
    }

    /// After Identify, at the width of Daniel's 16-inch screen: the names in
    /// amber, Use beside the title and not on it, and the way to the next
    /// side.
    func test_ripReviewPanel_identified() {
        var segments = threeSegments
        for i in segments.indices {
            segments[i].title = ""
            segments[i].artist = ""
            segments[i].album = ""
            segments[i].genre = ""
        }
        segments[1].genre = "Dub - Tubby"
        let found = (0..<3).map { i in
            RipSegmentMetadata(
                title: ["King Tubby Meets Rockers Uptown", "Stop Them Jah",
                        "Young Generation Dub, the Long Version off the Twelve Inch"][i],
                artist: "Augustus Pablo", album: "King Tubbys Meets Rockers Uptown",
                genre: "Dub", year: "1976")
        }
        let state = RipReviewPanelState(
            mode: .review,
            sideDurationSecs: 1361,
            segments: segments,
            overallStatus: "Side ended — stopped in the run-out.",
            recognition: RipRecognitionUi(
                finished: true, named: 3, total: 3,
                suggestions: [0: found[0], 1: found[1], 2: found[2]]),
            canRecordNext: true)
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1500, height: 300, named: "identified")
    }

    /// A committed rip reopened with Re-split: "Leave re-split" where a
    /// new recording has "Discard side…".
    func test_ripReviewPanel_resplit() {
        let state = RipReviewPanelState(
            mode: .review,
            sideDurationSecs: 1218,
            trimmedSecs: 143,
            segments: threeSegments,
            isResplit: true)
        snap(deckBg(RipReviewPanel(state: state)),
             width: 1200, height: 300, named: "resplit")
    }

}
