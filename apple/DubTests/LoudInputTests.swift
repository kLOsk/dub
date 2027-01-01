//
//  LoudInputTests.swift
//  DubTests
//

@testable import Dub
import XCTest

/// A deck named off a signal that was cut off is calibrated again once the DJ
/// has put the input right, and never because of anything that happens in a set.
final class LoudInputTests: XCTestCase {

    private struct Second {
        var rms: Float
        var locked = true
        var pitch = 0.0
    }

    /// Runs the seconds, four polls each, and counts the calibrations.
    private func calibrations(_ seconds: [Second]) -> Int {
        var input = LoudInput()
        let start = Date(timeIntervalSinceReferenceDate: 0)
        return seconds.enumerated().reduce(0) { count, second in
            count + (0..<4).filter { quarter in
                input.observe(
                    rms: second.element.rms, locked: second.element.locked, pitchPercent: second.element.pitch,
                    at: start.addingTimeInterval(Double(second.offset) + Double(quarter) / 4))
            }.count
        }
    }

    private func times(_ n: Int, _ second: Second) -> [Second] { Array(repeating: second, count: n) }

    /// PHONO to LINE with Phase on it: −0.1 dB, a moment of nothing, −12.5.
    func testTheSwitchIsFlipped() {
        let flipped = times(5, .init(rms: 0.99)) + [.init(rms: 0, locked: false)] + times(10, .init(rms: 0.24))
        XCTAssertEqual(calibrations(flipped), 1, "once")
        XCTAssertEqual(calibrations(flipped + flipped), 2, "and the next time too")
    }

    /// Deck B on the rig, 2026-12-31: on PHONO it was named PHASE · 45, was
    /// still for twenty seconds, and came back on LINE at 33.
    func testAWrongNameDoesNotStandInTheWay() {
        let still = times(20, .init(rms: 0.001, locked: false))
        for pitch in [-26.0, 35] {
            XCTAssertEqual(
                calibrations(times(3, .init(rms: 0.99, pitch: -6)) + still + times(5, .init(rms: 0.234, pitch: pitch))),
                1, "\(pitch) %")
        }
    }

    func testANormalSetNeverCalibrates() {
        XCTAssertEqual(calibrations(times(60, .init(rms: 0.27))), 0)
        XCTAssertEqual(
            calibrations(times(5, .init(rms: 0.27)) + [.init(rms: 0.9)] + times(10, .init(rms: 0.27))), 0,
            "a needle that lands hard")
    }

    /// A cartridge so hot that it is cut off all the time: the panel says so,
    /// and the record slowing down under a hand is no switch.
    func testAHotCartridgeIsLeftAlone() {
        let hot = times(5, .init(rms: 0.8))
        XCTAssertEqual(calibrations(hot + times(4, .init(rms: 0.3, pitch: -60)) + hot), 0, "held back")
        XCTAssertEqual(calibrations(hot + times(6, .init(rms: 0.6)) + hot), 0, "a quieter spot")
    }
}
