import XCTest

@testable import Dub

final class StageAwakeTests: XCTestCase {
    func testTheScreenIsLeftAloneUntilThereIsMusic() {
        var rule = AwakeRule()
        XCTAssertFalse(rule.isAwake(music: false, at: 10))
        XCTAssertEqual(rule.quietSecs(at: 10), .infinity)
    }

    func testItStaysOnThroughTheMusicAndTwentyMinutesMore() {
        var rule = AwakeRule()
        for minute in 0..<180 {
            XCTAssertTrue(rule.isAwake(music: true, at: Double(minute) * 60))
        }
        let end = 179.0 * 60
        XCTAssertTrue(rule.isAwake(music: false, at: end + 19 * 60))
        XCTAssertFalse(rule.isAwake(music: false, at: end + 21 * 60))
        XCTAssertEqual(rule.quietSecs(at: end + 30), 30, accuracy: 0.001)
    }

    func testTheNextRecordBringsItBack() {
        var rule = AwakeRule()
        _ = rule.isAwake(music: true, at: 0)
        XCTAssertFalse(rule.isAwake(music: false, at: 4_000))
        XCTAssertTrue(rule.isAwake(music: true, at: 4_001))
    }
}
