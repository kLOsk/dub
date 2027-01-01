//
//  HandCursor.swift
//  Dub
//

import AppKit
import SwiftUI

/// The pointing hand over what it is laid on, for a button among text fields,
/// where the pointer has just been a text cursor. macOS keeps the area
/// itself, so a button that goes away under the pointer takes the hand along;
/// `onHover` would leave it behind.
struct HandCursor: NSViewRepresentable {
    func makeNSView(context: Context) -> Area { Area() }

    func updateNSView(_ view: Area, context: Context) {}

    final class Area: NSView {
        override func resetCursorRects() {
            super.resetCursorRects()
            addCursorRect(bounds, cursor: .pointingHand)
        }

        override func hitTest(_ point: NSPoint) -> NSView? { nil }
    }
}
