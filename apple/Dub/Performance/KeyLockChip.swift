//
//  KeyLockChip.swift
//  Dub
//

import SwiftUI

/// Key lock, on the thing it locks: the key itself is the button (Daniel,
/// 2026-12-26). In the deck's top row, in words beside the source, it read as
/// one more source.
///
/// The padlock is open while the pitch rides the platter; shut, and the key
/// lit in its own colour, while the track keeps its key. It says what the DJ
/// set and nothing else: whether the engine holds a pitch at this very moment
/// changes with every scratch, and a chip that flickers asks to be looked at.
struct KeyLockChip: View {
    /// Camelot. `nil` on an empty deck or a track not analysed: the switch
    /// still works, so it says what it is for instead.
    let key: String?
    let on: Bool
    /// On a strip too narrow for the full size.
    var compact = false
    /// `nil` where it is only a picture of itself (Preferences).
    var action: (() -> Void)?

    static let height: CGFloat = 19

    var body: some View {
        let own = DubColor.camelotKeyLit(key)
        let fill = own ?? DubColor.controlAccent
        let shape = RoundedRectangle(cornerRadius: 5, style: .continuous)
        HStack(spacing: compact ? 1 : 3) {
            Image(systemName: on ? "lock.fill" : "lock.open")
                .font(.system(size: compact ? 8 : 9, weight: .semibold))
                .foregroundStyle(on ? DubColor.surface0 : DubColor.textSecondary)
                // One width for both, so the key does not step aside.
                .frame(width: compact ? 9 : 11)
            Text(key ?? "KEY")
                .font(.system(size: compact ? 12 : 13, weight: .bold, design: .monospaced))
                .foregroundStyle(on ? DubColor.surface0 : own ?? DubColor.textSecondary)
        }
        .fixedSize()
        .padding(.horizontal, compact ? 3 : 5)
        .frame(height: Self.height)
        .background(on ? fill : DubColor.surface2, in: shape)
        .overlay(shape.strokeBorder(on ? fill : DubColor.divider, lineWidth: 1))
        .contentShape(Rectangle())
        .onPressDown(enabled: action != nil) { action?() }
        .help(on
              ? "Key lock on — the track keeps its key while the platter moves the tempo"
              : "Key lock off — the pitch rides the platter, like a record. Click to keep the key")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Key lock")
        .accessibilityValue((on ? "on" : "off") + (key.map { ", key \($0)" } ?? ""))
        .accessibilityAddTraits(.isButton)
    }
}

#Preview {
    VStack(alignment: .leading) {
        ForEach(["8A", "12B", nil], id: \.self) { key in
            HStack {
                KeyLockChip(key: key, on: false)
                KeyLockChip(key: key, on: true)
                KeyLockChip(key: key, on: true, compact: true)
            }
        }
    }
    .padding()
    .background(DubColor.surface1)
}
