//
//  GuideKey.swift
//  Dub
//

import CoreGraphics

/// One key of the Mac keyboard in the guide: where it is, what is printed on
/// it, and what Dub does with it.
struct GuideKey: Equatable, Identifiable {
    enum Side: Equatable { case a, b, both }

    /// Its macOS key code; `nil` for one Dub cannot be given.
    let code: UInt16?
    let cap: String
    let frame: CGRect
    /// Printed small in a corner, as on delete and shift.
    var corner = Corner.none
    /// ⌃ ⌥ ⌘ at the top right.
    var sign = ""
    var side: Side?
    var word: String?

    enum Corner: Equatable { case none, left, right }
    var id: String { "\(Int(frame.minX)) \(Int(frame.minY))" }

    /// The keyboard with the map as it stands. A key with ⌘ or ⇧ to it is a
    /// second thing a key does, and there is room for one.
    static func all(_ map: [DubBinding]) -> [GuideKey] {
        var bound: [UInt16: DubBinding] = [:]
        for one in map where one.isLive && !one.requiresCommand && !one.hasArgumentModifiers {
            if case .code(let code) = one.match { bound[code] = one }
        }
        return plain.map { key in
            guard let action = key.code.flatMap({ bound[$0] })?.action else { return key }
            var key = key
            key.side = action.guideSide
            key.word = key.frame.height < rowHeight ? nil : key.code == 49 ? action.guideWord.long : action.guideWord.short
            return key
        }
    }

    // MARK: The keys

    /// Within the picture's 860 × 330.
    static let board = CGRect(x: 33, y: 12, width: 794, height: 296)
    static let radius: CGFloat = 6
    private static let origin = CGPoint(x: 41.4, y: 23.3)
    private static let unit: CGFloat = 53.6
    private static let gap: CGFloat = 5
    private static let rowHeight: CGFloat = 45

    /// A US keyboard, which is what the caps of Dub's own map are named after.
    private static let plain: [GuideKey] = {
        typealias Cap = (code: UInt16?, cap: String, width: CGFloat)
        func letters(_ caps: String, _ codes: [UInt16]) -> [Cap] {
            zip(caps, codes).map { ($1, String($0), 1) }
        }
        let functions: [Cap] = [(nil, "esc", 1.5)]
            + zip(1..., [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111] as [UInt16]).map { ($1, "F\($0)", 1) }
            + [(nil, "", 1)]
        let rows: [[Cap]] = [
            letters("`1234567890-=", [50, 18, 19, 20, 21, 23, 22, 26, 28, 25, 29, 27, 24]) + [(nil, "delete", 1.5)],
            [(nil, "tab", 1.5)] + letters("QWERTYUIOP[]\\", [12, 13, 14, 15, 17, 16, 32, 34, 31, 35, 33, 30, 42]),
            [(nil, "caps lock", 1.75)] + letters("ASDFGHJKL;'", [0, 1, 2, 3, 5, 4, 38, 40, 37, 41, 39]) + [(nil, "return", 1.75)],
            [(nil, "shift", 2.25)] + letters("ZXCVBNM,./", [6, 7, 8, 9, 11, 45, 46, 43, 47, 44]) + [(nil, "shift", 2.25)],
            [(nil, "fn", 1), (nil, "control", 1), (nil, "option", 1), (nil, "command", 1.25), (49, "", 5),
             (nil, "command", 1.25), (nil, "option", 1)],
        ]
        var keys = row(functions, top: origin.y, height: 24)
        for (i, caps) in rows.enumerated() {
            keys += row(caps, top: origin.y + 24 + gap + CGFloat(i) * (rowHeight + gap), height: rowHeight)
        }
        return keys + arrows
    }()

    private static func row(
        _ caps: [(code: UInt16?, cap: String, width: CGFloat)], top: CGFloat, height: CGFloat
    ) -> [GuideKey] {
        var x: CGFloat = 0
        let signs = ["control": "⌃", "option": "⌥", "command": "⌘"]
        return caps.map { cap in
            defer { x += cap.width }
            let frame = CGRect(
                x: origin.x + x * unit + gap / 2, y: top, width: cap.width * unit - gap, height: height)
            let isWord = cap.cap.count > 1 && height == rowHeight
            return GuideKey(
                code: cap.code, cap: cap.cap, frame: frame,
                corner: !isWord ? .none : x < 7 ? .left : .right, sign: height == rowHeight ? signs[cap.cap] ?? "" : "")
        }
    }

    private static let arrows: [GuideKey] = {
        let top = origin.y + 24 + gap + 4 * (rowHeight + gap), half = (rowHeight - 1) / 2
        func key(_ code: UInt16, _ cap: String, column: CGFloat, lower: Bool) -> GuideKey {
            GuideKey(
                code: code, cap: cap,
                frame: CGRect(
                    x: origin.x + (11.5 + column) * unit + gap / 2, y: top + (lower ? half + 1 : 0),
                    width: unit - gap, height: half))
        }
        return [
            key(123, "◀", column: 0, lower: true), key(126, "▲", column: 1, lower: false),
            key(125, "▼", column: 1, lower: true), key(124, "▶", column: 2, lower: true),
        ]
    }()
}

extension DubAction {
    var guideSide: GuideKey.Side {
        guard let onDecks else { return .both }
        return self == onDecks.a ? .a : .b
    }

    /// As much of its name as goes on a key, and on the space bar.
    var guideWord: (short: String, long: String) {
        switch self {
        case .loadSelection: return ("Load", "Load the selected track")
        case .loadInto(let side): return ("Load", "Load into deck \(side == .a ? "A" : "B")")
        case .deckCue(_, let i), .hotCue(let i): return ("Cue \(i + 1)", "Hot cue \(i + 1)")
        case .tapTempo: return ("Tap", "Tap the BPM")
        case .keyLock: return ("Lock", "Key lock")
        case .loopToggle: return ("Loop", "Loop on and off")
        case .loopScale(_, let double): return double ? ("×2", "Loop ×2") : ("÷2", "Loop ÷2")
        case .loopSize(_, let i):
            let size = LoopEngine.sizes.indices.contains(i) ? LoopEngine.label(LoopEngine.sizes[i]) : ""
            return ("Lp \(size)", "Loop \(size)")
        case .echoOut: return ("Echo", "Echo out")
        case .quickScratch(_, let i): return ("Scr \(i + 1)", "Quick Scratch \(i + 1)")
        case .sampler(let i): return ("Pad \(i + 1)", "Sample \(i + 1)")
        case .toStart: return ("Start", "Jump to start")
        case .instantDouble: return ("Dbl", "Double the other deck")
        case .sirenPreset, .knob(.sirenDub): return ("Siren", "Dub siren")
        case .fxToggle, .fxKick, .fxChange, .fxBin, .fxTopsOut, .fxHead, .fxSource, .fxHold, .fxTap, .knob:
            return ("FX", "DUB FX")
        case .browse, .sidebar, .folder, .focusSearch: return ("List", "Library")
        case .openPreferences: return ("Prefs", "Preferences")
        }
    }
}
