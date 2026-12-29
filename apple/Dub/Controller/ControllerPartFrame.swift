//
//  ControllerPartFrame.swift
//  Dub
//
//  What lies over every part in a controller's picture: the ring that says it
//  can be mapped, the cap with what it has or what it waits for, and the
//  click. As `DubMappable` has it for the controls above.
//

import SwiftUI

struct ControllerPartFrame<Face: View>: View {
    let part: RigPart
    let state: ControllerPlateState
    /// The picture's scale: every measure in it is of 396 points of height.
    let u: CGFloat
    /// `nil` for a round one.
    var radius: CGFloat? = 6
    /// The cap's place from the top left corner.
    var capAt = CGPoint(x: 3, y: 3)
    /// One frame of the armed ring, for a snapshot.
    var motion = true
    let onPick: (RigPart) -> Void
    @ViewBuilder let face: Face

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let isArmed = state.armed == part
        face
            .overlay {
                // Two views: a pulse that never ends does with its own.
                if isArmed {
                    ArmedRing(shape: ring, pulses: motion && !reduceMotion)
                } else {
                    ring.stroke(
                        DubColor.controlAccent.opacity(isTouched ? 1 : 0.55),
                        style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                }
            }
            .contentShape(ring)
            .onPressDown { onPick(part) }
            .overlay(alignment: isArmed && isNarrow ? .top : .topLeading) {
                cap.offset(x: isArmed && isNarrow ? 0 : capAt.x * u, y: capAt.y * u)
            }
            .zIndex(isArmed ? 1 : 0)
            .help(help)
            .accessibilityElement(children: .ignore)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { onPick(part) }
            .accessibilityLabel("Map \(part.whole)")
            .accessibilityValue(state.caps[part] ?? "not mapped")
    }

    private var isTouched: Bool { state.parts[part]?.isTouched == true }

    /// A knob or an upright fader: what it is asked for is as wide as it is,
    /// and sits in the middle.
    private var isNarrow: Bool {
        switch part.kind {
        case .tempo, .volume, .high, .mid, .low, .filter: true
        case .wheel, .play, .cue, .phones, .crossfader: false
        }
    }

    private var ring: AnyShape {
        radius.map { AnyShape(RoundedRectangle(cornerRadius: $0 * u, style: .continuous)) } ?? AnyShape(Circle())
    }

    private var cap: some View {
        let ask = state.ask(of: part).map { ControllerWords($0, for: part.kind).cap }
        let has = state.caps[part]
        return Text(ask ?? has ?? "–")
            // Read before it is right: no smaller than this however small
            // the picture.
            .font(.system(size: max(8, 10 * u), weight: .bold, design: ask == nil ? .monospaced : .default))
            .tracking(ask == nil ? 0 : 0.4)
            .foregroundStyle(ask != nil ? DubColor.surface0 : has != nil ? DubColor.controlAccent : DubColor.textSecondary)
            .lineLimit(1)
            .padding(.horizontal, min(4, 4.5 * u))
            .frame(minWidth: max(14, 17 * u), minHeight: max(12, 16 * u))
            // Outside the frame, which would hold a longer word to the
            // part's own width and cut off both its ends.
            .fixedSize()
            .background(ask == nil ? DubColor.Plate.slot : DubColor.controlAccent)
            .clipShape(RoundedRectangle(cornerRadius: 3, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: 3, style: .continuous)
                    .strokeBorder(ask == nil ? DubColor.divider : DubColor.controlAccent, lineWidth: 1)
            }
            .allowsHitTesting(false)
    }

    private var help: String {
        state.armed == part ? "⌫ takes away what it has. Another click stops" : "Click, then move this part on the controller"
    }
}

/// Round the part that is being asked for.
private struct ArmedRing: View {
    let shape: AnyShape
    let pulses: Bool
    @State private var isBright = false

    var body: some View {
        shape
            .stroke(DubColor.controlAccent, lineWidth: 2)
            .opacity(pulses && !isBright ? 0.45 : 1)
            .onAppear {
                guard pulses else { return }
                withAnimation(.easeInOut(duration: 0.5).repeatForever(autoreverses: true)) { isBright = true }
            }
    }
}
