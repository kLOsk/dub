//
//  ScrollOrPinch.swift
//  Dub
//
//  Two fingers on the trackpad, or the wheel, over a view: SwiftUI on the
//  Mac has neither outside a scroll view. It watches the window's events
//  while the pointer is over the view and takes no clicks.
//

import AppKit
import SwiftUI

extension View {
    /// `scroll` is given how far to move along the view, in points, left to
    /// right; `pinch` whether to go closer, once for each doubling, and
    /// where.
    func onScrollOrPinch(
        scroll: @escaping (CGFloat) -> Void,
        pinch: @escaping (_ closer: Bool, _ x: CGFloat) -> Void
    ) -> some View {
        background(ScrollOrPinchReader(scroll: scroll, pinch: pinch))
    }
}

private struct ScrollOrPinchReader: NSViewRepresentable {
    let scroll: (CGFloat) -> Void
    let pinch: (Bool, CGFloat) -> Void

    func makeNSView(context: Context) -> ScrollOrPinchView { ScrollOrPinchView() }

    func updateNSView(_ view: ScrollOrPinchView, context: Context) {
        view.scroll = scroll
        view.pinch = pinch
    }
}

final class ScrollOrPinchView: NSView {
    var scroll: (CGFloat) -> Void = { _ in }
    var pinch: (Bool, CGFloat) -> Void = { _, _ in }

    private var monitor: Any?
    private var pinched: CGFloat = 0

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        guard window != nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.scrollWheel, .magnify]) {
            [weak self] event in
            self?.take(event) == true ? nil : event
        }
    }

    private func take(_ event: NSEvent) -> Bool {
        guard event.window === window else { return false }
        let at = convert(event.locationInWindow, from: nil)
        guard bounds.contains(at) else { return false }
        if event.type == .magnify {
            zoom(event, atX: at.x)
        } else {
            let points = Self.points(
                x: event.scrollingDeltaX, y: event.scrollingDeltaY,
                precise: event.hasPreciseScrollingDeltas)
            if points != 0 { scroll(points) }
        }
        return true
    }

    /// The way the hand goes along the view. A mouse wheel only turns up and
    /// down, and counts in lines.
    static func points(x: CGFloat, y: CGFloat, precise: Bool) -> CGFloat {
        let along = abs(x) >= abs(y) ? x : y
        return precise ? along : along * 24
    }

    private func zoom(_ event: NSEvent, atX x: CGFloat) {
        if event.phase == .began { pinched = 0 }
        pinched += event.magnification
        guard abs(pinched) >= Self.pinchStep else { return }
        pinch(pinched > 0, x)
        pinched = 0
    }

    private static let pinchStep: CGFloat = 0.35
}
