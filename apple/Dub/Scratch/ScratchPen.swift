//
//  ScratchPen.swift
//  Dub
//
//  The scratch as it is written: where the needle was, when in the bar.
//

import Foundation

/// The paper: where a place in the sound lies on it.
struct ScratchPage {
    var size: SIMD2<Float>
    /// The strip along the foot with the beats' numbers.
    var foot: Float

    private static let above: Float = 9
    private static let below: Float = 8

    init(size: SIMD2<Float>, numbered: Bool) {
        self.size = size
        foot = numbered ? 15 : 0
    }

    /// 0 is the start of the sound, 1 the end of what one height holds.
    func y(_ height: Float) -> Float {
        let low = size.y - foot - Self.below
        return low - (low - Self.above) * height
    }
}

struct ScratchPen {
    struct Point {
        /// Bars of the tune, whole and part.
        var bars: Double
        /// 0 at the start of the sound, 1 at the end of one height.
        var height: Float
        /// How loud it is and how fast it goes, 0…1.
        var force: Float
        /// Not joined to the point before it: the needle went round the
        /// record, or the tune jumped.
        var lifts: Bool
    }

    private(set) var points: [Point] = []
    private(set) var bars: Double = 0
    private(set) var beats = 0
    private var last: (secs: Double, at: Double)?

    /// What has been written over long enough is gone.
    private static let most = 1300

    /// The needle is at `secs` of the record as `now` passes.
    mutating func move(to secs: Double, at now: ScratchBarClock.Now, on printed: ScratchPrint) {
        let place = printed.place(secs)
        let height = Self.height(of: place, on: printed)
        // A jump in the tune is a new page. The parked tune's clock may step
        // back by a hair, and then the pen waits for it.
        if beats != now.beats || now.bars < bars - 0.02 || now.bars > bars + 0.25 {
            points.removeAll(keepingCapacity: true)
            bars = now.bars
        }
        bars = max(bars, now.bars)
        beats = now.beats
        var speed = 0.0
        if let last, now.secs > last.at {
            speed = abs(secs - last.secs) / (now.secs - last.at)
        }
        last = (secs, now.secs)
        let level = printed.level(at: place)
        // As fast as it sounds: under a half of the record's own speed a
        // scratch gets quieter as well as deeper.
        let force = level * Float(min(1, speed * 1.6))
        let before = points.last
        let crossed = before.map { abs($0.height - height) > 0.5 || floor($0.bars) != floor(bars) }
        points.append(Point(bars: bars, height: height, force: force, lifts: crossed ?? true))
        while let first = points.first, bars - first.bars > 1 || points.count > Self.most {
            points.removeFirst()
        }
    }

    /// The whole sound is one height, up to a turn of the record. A longer
    /// one takes a height to each turn: a scratch moves a part of a turn, and
    /// would be a flat line on a scale of ten seconds.
    static func height(of place: Double, on printed: ScratchPrint) -> Float {
        guard printed.soundSecs > 0 else { return 0 }
        guard printed.soundSecs > printed.turnSecs else {
            return Float(min(max(place / printed.soundSecs, -0.12), 1.08))
        }
        guard place >= 0 else { return Float(max(place / printed.turnSecs, -0.12)) }
        let turns = min(place, printed.soundSecs) / printed.turnSecs
        return Float(turns - turns.rounded(.down))
    }

    /// Oldest first. What is about to be written over has faded.
    func forEachStroke(on page: ScratchPage, _ body: (ScratchLinePicture.Stroke) -> Void) {
        var before: Point?
        for point in points {
            defer { before = point }
            guard let from = before, !point.lifts else { continue }
            let age = Float(bars - point.bars)
            let fade = 1 - Self.smooth(0.55, 1, age) * 0.8
            let sounds = point.force > 0.02
            func at(_ p: Point) -> SIMD2<Float> {
                SIMD2(Float(p.bars - p.bars.rounded(.down)) * page.size.x, page.y(p.height))
            }
            body(ScratchLinePicture.Stroke(
                a: at(from), b: at(point), halfWidth: (1.3 + 6 * point.force) / 2,
                colour: sounds ? SIMD4(1, 180 / 255, 92 / 255, fade)
                    : SIMD4(91 / 255, 97 / 255, 108 / 255, fade)))
        }
    }

    private static func smooth(_ from: Float, _ to: Float, _ x: Float) -> Float {
        let t = min(max((x - from) / (to - from), 0), 1)
        return t * t * (3 - 2 * t)
    }
}
