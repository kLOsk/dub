//
//  RigTableView.swift
//  Dub
//
//  The table under the mouse: `RigBoard`'s layers, scaled to fit, and the
//  hands on them. A key goes down on the press and up on the release, so a
//  siren is held as long as the button is; a knob is dragged, or scrolled.
//

import AppKit
import DubCore

/// Everything the table's controls do. Closures, so the view knows neither
/// the engine nor the model.
struct RigHands {
    var press: (RigKey) -> Void = { _ in }
    /// Only a key that was pressed comes up.
    var letGo: (RigKey) -> Void = { _ in }
    var turn: (RigKnob, _ position: Double) -> Void = { _, _ in }
    var reset: (RigKnob) -> Void = { _ in }
    /// A sound file dropped on a pad.
    var drop: (_ pad: Int, URL) -> Void = { _, _ in }
    var rename: (_ pad: Int) -> Void = { _ in }
    var unload: (_ pad: Int) -> Void = { _ in }
}

final class RigTableView: NSView {
    private let board: RigBoard
    private var art: RigArt { board.art }
    private(set) var look = RigLook()
    var hands = RigHands()
    /// Read at the display's pace while the table is on screen.
    var read: () -> RigReading = { RigReading() }

    private var timer: Timer?
    private var lastTick: TimeInterval = 0
    private var scale: CGFloat = 1
    private var origin = CGPoint.zero

    /// The key under the finger, and the knob being turned: where the hand
    /// started and where the knob stood.
    private var down: RigKey?
    private var turning: (knob: RigKnob, from: CGPoint, position: Double)?
    private var spots: [NSAccessibilityElement] = []

    init(art: RigArt) {
        board = RigBoard(art: art)
        super.init(frame: CGRect(origin: .zero, size: art.size))
        wantsLayer = true
        layer?.masksToBounds = true
        layer?.addSublayer(board.root)
        registerForDraggedTypes([.fileURL])
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel("DUB FX rig")
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is unused") }

    override var isFlipped: Bool { true }
    override var isOpaque: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    func apply(_ next: RigLook) {
        guard next != look else { return }
        look = next
        board.show(next, pressed: pressed)
    }

    private var pressed: Set<RigKey> { down.map { [$0] } ?? [] }

    // MARK: Size

    /// The table as large as it goes, in the middle; the wood runs on past
    /// its edges when the shape of the window leaves any.
    static func fit(_ table: CGSize, in room: CGSize) -> (scale: CGFloat, origin: CGPoint) {
        let scale = min(room.width / table.width, room.height / table.height)
        return (
            scale,
            CGPoint(x: (room.width - table.width * scale) / 2, y: (room.height - table.height * scale) / 2)
        )
    }

    override func layout() {
        super.layout()
        place()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        place()
    }

    private func place() {
        guard bounds.width > 0, bounds.height > 0 else { return }
        (scale, origin) = Self.fit(art.size, in: bounds.size)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        board.root.setAffineTransform(CGAffineTransform(scaleX: scale, y: scale))
        board.root.position = origin
        board.setPixels(perPoint: scale * (window?.backingScaleFactor ?? 2))
        CATransaction.commit()
        spots = []
    }

    private func onTable(_ p: CGPoint) -> CGPoint {
        CGPoint(x: (p.x - origin.x) / scale, y: (p.y - origin.y) / scale)
    }

    private func onTable(_ event: NSEvent) -> CGPoint {
        onTable(convert(event.locationInWindow, from: nil))
    }

    // MARK: Running

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        timer?.invalidate()
        timer = nil
        guard window != nil else { return }
        lastTick = ProcessInfo.processInfo.systemUptime
        let t = Timer(timeInterval: 1.0 / 60, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    private func tick() {
        let now = ProcessInfo.processInfo.systemUptime
        board.tick(read(), dt: now - lastTick)
        lastTick = now
    }

    /// One moment of it, for a picture that has to come out the same.
    func freeze(_ reading: RigReading) {
        timer?.invalidate()
        timer = nil
        for _ in 0..<40 { board.tick(reading, dt: 0.05) }
    }

    // MARK: Hands

    override func mouseDown(with event: NSEvent) {
        switch art.target(at: onTable(event)) {
        case .key(let key):
            down = key
            board.show(look, pressed: pressed)
            hands.press(key)
        case .knob(let knob):
            if event.clickCount == 2 {
                hands.reset(knob)
            } else {
                turning = (knob, event.locationInWindow, look.position(knob))
            }
        case nil:
            super.mouseDown(with: event)
        }
    }

    override func mouseDragged(with event: NSEvent) {
        guard let turning else { return }
        let moved = event.locationInWindow
        // Up or to the right turns it up; ⇧ turns it finely.
        let way = (moved.y - turning.from.y) + (moved.x - turning.from.x)
        let fine = event.modifierFlags.contains(.shift) ? 0.2 : 1
        hands.turn(turning.knob, turning.position + Double(way / turning.knob.travel) * fine)
    }

    override func mouseUp(with event: NSEvent) {
        turning = nil
        guard let key = down else { return }
        down = nil
        board.show(look, pressed: pressed)
        hands.letGo(key)
    }

    private var scrolled: (knob: RigKnob, position: Double, at: TimeInterval)?

    override func scrollWheel(with event: NSEvent) {
        guard case .knob(let knob)? = art.target(at: onTable(event)) else {
            return super.scrollWheel(with: event)
        }
        // A knob with clicks has to collect a scroll until it makes one.
        var from = look.position(knob)
        if let scrolled, scrolled.knob == knob, event.timestamp - scrolled.at < 0.4 { from = scrolled.position }
        let points = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY : event.scrollingDeltaY * 8
        let way = event.isDirectionInvertedFromDevice ? -points : points
        let to = min(max(from + Double(way / knob.travel) * 0.6, 0), 1)
        scrolled = (knob, to, event.timestamp)
        hands.turn(knob, to)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard case .key(.pad(let i))? = art.target(at: onTable(event)), look.pads[i].name != nil else { return nil }
        let menu = NSMenu()
        menu.addItem(RigMenuItem("Rename…") { [weak self] in self?.hands.rename(i) })
        menu.addItem(RigMenuItem("Unload") { [weak self] in self?.hands.unload(i) })
        return menu
    }

    override func resetCursorRects() {
        super.resetCursorRects()
        for spot in Array(art.knobs.values) + art.keys.map(\.spot) {
            addCursorRect(frame(of: spot), cursor: .pointingHand)
        }
    }

    /// Where a spot is in this view.
    private func frame(of spot: RigArt.Spot) -> CGRect {
        CGRect(
            x: origin.x + (spot.at.x - spot.half.width) * scale,
            y: origin.y + (spot.at.y - spot.half.height) * scale,
            width: spot.half.width * 2 * scale, height: spot.half.height * 2 * scale)
    }

    // MARK: A file on a pad

    private func pad(under info: NSDraggingInfo) -> Int? {
        let p = onTable(convert(info.draggingLocation, from: nil))
        guard case .key(.pad(let i))? = art.target(at: p) else { return nil }
        return i
    }

    override func draggingUpdated(_ info: NSDraggingInfo) -> NSDragOperation {
        let over = pad(under: info).map { RigKey.pad($0) }
        if over != down {
            down = over
            board.show(look, pressed: pressed)
        }
        return over == nil ? [] : .copy
    }

    override func draggingExited(_ info: NSDraggingInfo?) {
        down = nil
        board.show(look, pressed: pressed)
    }

    override func performDragOperation(_ info: NSDraggingInfo) -> Bool {
        draggingExited(info)
        guard let i = pad(under: info),
            let url = NSURL(from: info.draggingPasteboard) as URL?, url.isFileURL
        else { return false }
        hands.drop(i, url)
        return true
    }

    // MARK: Without looking

    override func accessibilityChildren() -> [Any]? {
        if spots.isEmpty {
            spots = art.keys.map { key, _, spot in
                RigSpotElement(self, spot: frame(of: spot), role: .button, label: key.label) { [weak self] in
                    self?.hands.press(key)
                    self?.hands.letGo(key)
                }
            }
            spots += RigKnob.allCases.compactMap { knob in
                art.knobs[knob].map { spot in
                    RigSpotElement(self, spot: frame(of: spot), role: .slider, label: knob.label) { [weak self] in
                        self?.hands.reset(knob)
                    }
                }
            }
        }
        for (knob, element) in zip(RigKnob.allCases, spots.suffix(RigKnob.allCases.count)) {
            element.setAccessibilityValue(Int((look.position(knob) * 100).rounded()))
        }
        return spots
    }
}

/// A knob or a button for VoiceOver, which cannot see a picture.
private final class RigSpotElement: NSAccessibilityElement {
    private let act: () -> Void

    init(_ parent: NSView, spot: CGRect, role: NSAccessibility.Role, label: String, act: @escaping () -> Void) {
        self.act = act
        super.init()
        setAccessibilityParent(parent)
        setAccessibilityRole(role)
        setAccessibilityLabel(label)
        setAccessibilityFrameInParentSpace(
            CGRect(x: spot.minX, y: parent.bounds.height - spot.maxY, width: spot.width, height: spot.height))
    }

    override func accessibilityPerformPress() -> Bool {
        act()
        return true
    }
}

private final class RigMenuItem: NSMenuItem {
    private let act: () -> Void

    init(_ title: String, act: @escaping () -> Void) {
        self.act = act
        super.init(title: title, action: #selector(run), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) { fatalError("init(coder:) is unused") }

    @objc private func run() { act() }
}
