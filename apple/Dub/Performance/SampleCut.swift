//
//  SampleCut.swift
//  Dub
//
//  A piece of the loaded track marked to become a sample, and the stretch of
//  the track that is on show around it. Seconds in, seconds out: no engine
//  and no view, so the rules a hand meets are tested without either.
//

import CoreGraphics
import Foundation

struct SampleCut: Equatable {

    enum Edge: Equatable { case start, end }

    /// Below this it is a click, and two edges are one line to grab.
    static let shortestSecs = 0.03

    /// How near an edge has to come to a beat line to jump to it. Points, so
    /// it lets go as the DJ zooms in.
    static let magnetPoints = 6.0

    /// What is on show, as the strip's zoom; the first shows least. Powers
    /// of two around the one Prep's moving strip has, out to a sixteen-bar loop.
    static let zooms: [Double] = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16]

    let durationSecs: Double
    /// The track's beat lines, in order. Empty where Dub found none.
    let beats: [Double]
    private(set) var inSecs: Double
    private(set) var outSecs: Double
    /// Where in the track the left edge of the picture is.
    private(set) var leftSecs: Double = 0
    private(set) var zoomIndex = 4
    private(set) var width: CGFloat = 0
    private(set) var scale: CGFloat = 2

    // MARK: Where a cut begins

    /// A bar to begin with, or two seconds where there are no beats. What it
    /// is a bar *of* follows what the DJ was doing: a loop that is running is
    /// the piece already; on a playing track it is the bar just heard, which
    /// is what made them press; on a stopped one it starts where the
    /// playhead stands.
    init(
        durationSecs: Double, beats: [Double], playhead: Double, isPlaying: Bool,
        loop: ClosedRange<Double>? = nil
    ) {
        self.durationSecs = max(durationSecs, Self.shortestSecs)
        self.beats = beats
        let from: Double
        let to: Double
        if let loop {
            (from, to) = (loop.lowerBound, loop.upperBound)
        } else {
            let bar = Self.beatSecs(beats, near: playhead).map { $0 * 4 } ?? 2
            let end = isPlaying ? Self.nearest(beats, to: playhead) ?? playhead : playhead + bar
            (from, to) = (end - bar, end)
        }
        inSecs = 0
        outSecs = 0
        place(from: from, to: to)
    }

    /// Both edges at once, inside the track and in the right order.
    private mutating func place(from a: Double, to b: Double) {
        let length = min(max(abs(b - a), Self.shortestSecs), durationSecs)
        inSecs = min(max(0, min(a, b)), durationSecs - length)
        outSecs = inSecs + length
    }

    // MARK: What a hand does to it

    var lengthSecs: Double { outSecs - inSecs }

    mutating func move(_ edge: Edge, to secs: Double) {
        let at = onTheBeat(secs)
        switch edge {
        case .start: inSecs = min(max(0, at), outSecs - Self.shortestSecs)
        case .end: outSecs = max(min(durationSecs, at), inSecs + Self.shortestSecs)
        }
    }

    /// Slide the piece along the track without changing its length.
    mutating func slide(startTo secs: Double) {
        let length = lengthSecs
        let start = onTheBeat(secs)
        place(from: start, to: start + length)
    }

    /// Mark a new piece between where the drag began and where it is now.
    mutating func mark(from a: Double, to b: Double) {
        place(from: onTheBeat(a), to: onTheBeat(b))
    }

    /// The same length, starting somewhere else in the track: a click on the
    /// overview, or a hot cue.
    mutating func restart(at secs: Double) {
        place(from: secs, to: secs + lengthSecs)
        show()
    }

    private func onTheBeat(_ secs: Double) -> Double {
        guard let beat = Self.nearest(beats, to: secs),
              abs(beat - secs) <= Self.magnetPoints * secsPerPoint
        else { return secs }
        return beat
    }

    // MARK: What is on show

    var secsPerPoint: Double {
        WaveformRenderer.secsPerPoint(
            timeAxisZoom: Self.zooms[zoomIndex], displayScale: Double(scale))
    }

    var windowSecs: Double { Double(width) * secsPerPoint }

    /// What the strip has to be told to stand at to show this stretch.
    var heldSecs: Double { leftSecs + WaveformRenderer.pastRegionFraction * windowSecs }

    func x(_ secs: Double) -> CGFloat { CGFloat((secs - leftSecs) / secsPerPoint) }

    func secs(atX x: CGFloat) -> Double { leftSecs + Double(x) * secsPerPoint }

    /// The strip's size, once it is known and whenever it changes.
    mutating func fit(width: CGFloat, scale: CGFloat) {
        guard width > 0, scale > 0, width != self.width || scale != self.scale else { return }
        let first = self.width == 0
        self.width = width
        self.scale = scale
        if first { show() }
    }

    /// The piece in the middle, as large as leaves room beside it to drag
    /// its edges outwards.
    private mutating func show() {
        guard width > 0 else { return }
        for index in Self.zooms.indices {
            zoomIndex = index
            if lengthSecs <= windowSecs / 2 { break }
        }
        look(at: (inSecs + outSecs) / 2, underX: width / 2)
    }

    mutating func pan(by points: CGFloat) {
        look(at: leftSecs, underX: points)
    }

    var canZoomIn: Bool { zoomIndex > 0 }
    var canZoomOut: Bool { zoomIndex < Self.zooms.count - 1 }

    /// One step in or out. What is under `x` stays under it; without one,
    /// the middle of the piece does, or of the picture where the piece is
    /// out of sight.
    mutating func zoom(in closer: Bool, aroundX x: CGFloat? = nil) {
        guard closer ? canZoomIn : canZoomOut else { return }
        let middle = self.x((inSecs + outSecs) / 2)
        let pivot = x ?? ((0...width).contains(middle) ? middle : width / 2)
        let there = secs(atX: pivot)
        zoomIndex += closer ? -1 : 1
        look(at: there, underX: pivot)
    }

    /// Bring `secs` under `x`, letting no more than a quarter of the picture
    /// hang over either end of the track.
    private mutating func look(at secs: Double, underX x: CGFloat) {
        let left = secs - Double(x) * secsPerPoint
        let over = windowSecs / 4
        leftSecs = max(-over, min(left, durationSecs + over - windowSecs))
        if windowSecs > durationSecs + 2 * over { leftSecs = (durationSecs - windowSecs) / 2 }
    }

    // MARK: How long it is

    /// `4 beats`, `½ beat` — only where it is, which is where it loops.
    var beatsText: String? {
        guard let beat = Self.beatSecs(beats, near: inSecs) else { return nil }
        let count = lengthSecs / beat
        for (value, name) in [(0.25, "¼ beat"), (0.5, "½ beat"), (1, "1 beat")]
        where abs(count - value) < 0.02 * value {
            return name
        }
        let whole = count.rounded()
        guard whole >= 2, abs(count - whole) < 0.03 else { return nil }
        return "\(Int(whole)) beats"
    }

    var lengthText: String { String(format: "%.2f s", lengthSecs) }

    // MARK: Beats

    /// The spacing of the beats around `secs`: a record that drifts has its
    /// own there.
    private static func beatSecs(_ beats: [Double], near secs: Double) -> Double? {
        guard beats.count > 1 else { return nil }
        let next = min(max(firstIndex(beats, atOrAfter: secs), 1), beats.count - 1)
        let from = max(0, next - 2)
        let to = min(beats.count - 1, next + 2)
        let spacing = (beats[to] - beats[from]) / Double(to - from)
        return spacing > 0 ? spacing : nil
    }

    private static func nearest(_ beats: [Double], to secs: Double) -> Double? {
        let next = firstIndex(beats, atOrAfter: secs)
        return [next - 1, next]
            .filter(beats.indices.contains)
            .map { beats[$0] }
            .min { abs($0 - secs) < abs($1 - secs) }
    }

    private static func firstIndex(_ beats: [Double], atOrAfter secs: Double) -> Int {
        var low = 0
        var high = beats.count
        while low < high {
            let middle = (low + high) / 2
            if beats[middle] < secs { low = middle + 1 } else { high = middle }
        }
        return low
    }
}
