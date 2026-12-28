//
//  ScratchPrint.swift
//  Dub
//
//  The sound on a Quick Scratch record as it is printed round it: one column
//  to a peak chunk, all of it at once. A sample is a few thousand columns, so
//  it is read whole when the record goes on and never again.
//

import DubCore
import Foundation

/// A pressed record as the drawn one and the scratch line need it.
struct ScratchPrint {
    /// `PrintColumn` in `ScratchRecord.metal`.
    struct Column {
        /// How far the print reaches, 0…1 of its room: the loudest place on
        /// the record fills it, whatever level the sample came at.
        var reach: Float
        var peak: Float
    }

    var columns: [Column] = []
    /// Eight bands to a colour slot, as the engine has them.
    var bands: [Float] = []
    var chunksPerBand: UInt32 = 8
    var chunkSecs: Double = 0
    var colourGain: Float = 1
    /// How the record was pressed.
    var everyTurn = true
    var turns = 1
    var turnSecs: Double = 1.8
    var soundSecs: Double = 0

    var bandSlots: Int { bands.count / 8 }
    /// After how many seconds the sound comes round; `nil` on one that plays
    /// once.
    var roundSecs: Double? { everyTurn ? Double(turns) * turnSecs : nil }

    init() {}

    init?(_ print: RecordPrint?) {
        guard let print else { return nil }
        columns = Self.columns(print.columns.floats())
        bands = print.bands.floats()
        chunkSecs = print.columnSecs
        chunksPerBand = WaveformRenderer.chunksPerBand(
            peakDurSecs: print.columnSecs, bandDurSecs: print.bandSecs)
        colourGain = max(print.colourGain, 1e-3)
        everyTurn = print.record.everyTurn
        turns = max(1, Int(print.record.turns))
        turnSecs = print.record.turnSecs
        soundSecs = print.record.soundSecs
        guard columns.count > 1, chunkSecs > 0, turnSecs > 0 else { return nil }
    }

    /// `peaks` holds min, max and RMS to a chunk. A column is a little over a
    /// millisecond, so neighbours differ wildly: a ¼ ½ ¼ average joins them
    /// into one shape, as on the strips.
    static func columns(_ peaks: [Float]) -> [Column] {
        let raw = stride(from: 0, to: peaks.count - 2, by: 3).map {
            max(abs(peaks[$0]), abs(peaks[$0 + 1]))
        }
        let top = max(raw.max() ?? 0, 1e-4)
        return raw.indices.map { i in
            let before = i > 0 ? raw[i - 1] : 0
            let after = i + 1 < raw.count ? raw[i + 1] : 0
            return Column(
                reach: (0.25 * before + 0.5 * raw[i] + 0.25 * after) / top, peak: raw[i])
        }
    }

    /// Where on the record `secs` is, as the DJ sees it: on one that comes
    /// round, just before the start rather than long after the end.
    func place(_ secs: Double) -> Double {
        guard let round = roundSecs else { return secs }
        let at = secs - (secs / round).rounded(.down) * round
        return at > (soundSecs + round) / 2 ? at - round : at
    }

    /// How loud the record is at `place`, 0…1 of its loudest, over the
    /// hundredth of a second around it.
    func level(at place: Double) -> Float {
        guard place >= 0, place < soundSecs, chunkSecs > 0 else { return 0 }
        let middle = Int(place / chunkSecs)
        let low = max(0, middle - 3)
        let high = min(columns.count - 1, middle + 3)
        guard low <= high else { return 0 }
        return columns[low...high].reduce(0) { max($0, $1.reach) }
    }
}

extension Data {
    /// The engine's packed little-endian floats.
    func floats() -> [Float] {
        withUnsafeBytes { raw in
            (0..<raw.count / 4).map {
                Float(bitPattern: UInt32(littleEndian: raw.loadUnaligned(
                    fromByteOffset: $0 * 4, as: UInt32.self)))
            }
        }
    }
}
