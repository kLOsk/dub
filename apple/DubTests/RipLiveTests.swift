import DubCore
import SwiftUI
import XCTest

@testable import Dub

final class RipLiveTests: XCTestCase {

    private func status(
        _ phase: RipPhase = .recording, elapsed: Double = 0, peak: Float = 0,
        clipped: Double? = nil, dropouts: [Double] = []
    ) -> RipUiStatus {
        RipUiStatus(RipSessionStatus(
            phase: phase, stopReason: .none, elapsedSecs: elapsed, recordedFrames: 0,
            levelPeak: peak, levelRms: peak / 2, clippedSecsAgo: clipped, dropoutSecs: dropouts,
            error: nil, sideStartSecs: 0, sideEndSecs: 0))
    }

    /// The window is drawn again for what happens, never for the clock.
    func testOnlyWhatHappensIsNews() {
        let now = status(elapsed: 10, peak: 0.2)
        XCTAssertTrue(now.sameButForTheClock(as: status(elapsed: 10.1, peak: 0.7, clipped: 0)))
        XCTAssertFalse(now.sameButForTheClock(as: status(elapsed: 10.1, dropouts: [9])))
        XCTAssertFalse(now.sameButForTheClock(as: status(.stopped, elapsed: 10.1)))
        XCTAssertFalse(status(.armed).sameButForTheClock(as: now))
    }

    func testTheMeterIsEvenInDecibels() {
        XCTAssertEqual(RipMeterScale.fraction(1), 1)
        XCTAssertEqual(RipMeterScale.fraction(2), 1)
        XCTAssertEqual(RipMeterScale.fraction(0), 0)
        XCTAssertEqual(RipMeterScale.fraction(.nan), 0)
        XCTAssertEqual(RipMeterScale.fraction(0.1), 1 - 20.0 / 48, accuracy: 1e-6)
        XCTAssertEqual(RipMeterScale.fraction(0.01), 1 - 40.0 / 48, accuracy: 1e-6)
    }

    /// With the line at the far end the newest sound lies right on it and
    /// the whole strip behind it is what was heard.
    func testARecordingFillsTheStripUpToTheLine() {
        let (pixels, zoom, heard) = (1_600, 2.4, 50_000.0)
        for (line, ndc) in [(0.25, 0.5), (0.5, 0.0), (1.0, -1.0)] {
            let axis = StripAxis(
                playheadChunk: WaveformRenderer.chunkAQuarterIn(
                    playhead: heard, playheadFraction: line, chunksAcross: Double(pixels) * zoom),
                chunksPerPixel: zoom, timeAxisPixels: pixels, chunksPerColumn: 2)
            XCTAssertEqual(axis.ndc(chunk: heard), ndc, accuracy: 1e-9)
        }
    }

    /// The whole Prep surface while a side is recorded, and what its running
    /// clock costs the main thread, against publishing the clock on the
    /// model as it was. For looking only, like
    /// `RigTableSnapshotTests.test_lookAtTheWholeSurface`, and asked for the
    /// same way.
    @MainActor
    func test_lookAtTheRecordingSurface() async throws {
        guard let folder = ProcessInfo.processInfo.environment["DUB_RIG_LOOK"],
              DubDataDir.current != nil
        else { throw XCTSkip("only when asked for") }
        for size in [CGSize(width: 1440, height: 900), CGSize(width: 1280, height: 800)] {
            let model = WaveformAppModel()
            model.engineMode = .prep
            model.markEngineStartedForRipCapture()
            model.ripPhase = .capture
            model.ripStatus = status()
            model.ripLive.status = status(elapsed: 754, peak: 0.4)
            let host = NSHostingView(
                rootView: PerformanceView(model: model, openPreferences: {}, openAbout: {}))
            let window = NSWindow(
                contentRect: CGRect(origin: .zero, size: size), styleMask: [.borderless],
                backing: .buffered, defer: false)
            window.contentView = host
            window.orderFront(nil)
            try await Task.sleep(nanoseconds: 1_500_000_000)
            let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: rep)
            try rep.representation(using: .png, properties: [:])?
                .write(to: URL(fileURLWithPath: folder)
                    .appendingPathComponent("recording-\(Int(size.width)).png"))
            let still = try await mainThreadLoad { _ in }
            let new = try await mainThreadLoad { model.ripLive.status = $0 }
            let old = try await mainThreadLoad { model.ripStatus = $0 }
            print("REC-COST \(Int(size.width)): still \(still) %, now \(new) %, before \(old) %")
            XCTAssertLessThan(new, max(10, old / 2))
            window.orderOut(nil)
        }
    }

    /// Percent of one second's main thread, over three seconds of a clock
    /// that moves ten times a second.
    @MainActor
    private func mainThreadLoad(_ tick: (RipUiStatus) -> Void) async throws -> Int {
        let from = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
        for i in 0..<30 {
            tick(status(elapsed: Double(i) / 10, peak: Float(i % 10) / 10))
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        return Int(Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - from) / 3e7)
    }
}
