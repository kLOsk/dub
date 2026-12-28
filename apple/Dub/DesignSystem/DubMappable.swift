//
//  DubMappable.swift
//  Dub
//
//  Map mode over the live interface (M18): turn MAP on, click a control,
//  press a key, or a button on a MIDI controller, or turn a knob on it. Not
//  a Preferences screen — the controls are mapped where they are played, so
//  both surfaces have it by construction.
//
//  A control opts in with `.mappable(action)`. Off, the modifier is
//  nothing. With map mode on, the control's own press is switched off and
//  the control draws its cap and a ring; a click arms it — the ring goes
//  solid and says what it waits for — and `KeyEventMonitorHost` hands the
//  next key to the store, or `MidiDesk` what the controller said. Escape
//  backs out; ⌫ leaves the control unbound.
//
//  The mode travels down the view tree as an environment value rather
//  than as state on every pad, so the value-driven views stay
//  value-driven and a snapshot can set it directly.
//

import SwiftUI

/// Map mode's presence in the view tree: `nil` when it is off.
struct DubMapping {
    /// The control waiting for a key or a MIDI control.
    var armed: DubAction?
    /// The revision of the map the legends came from — bumped on every
    /// rebind so a control re-reads its cap.
    var revision: Int = 0
    /// Click on a control: arm it.
    var arm: (DubAction) -> Void = { _ in }
    /// A MIDI controller is plugged in, so knobs can be mapped too.
    var hasMidi: Bool = false
    /// The control a MIDI button or knob was mapped to last, or whose button
    /// was just pressed: its cap says what Dub took that for.
    var learned: DubAction?
    /// Click on that cap: the button is of the other kind.
    var flip: (DubAction) -> Void = { _ in }
    /// Whether the armed ring pulses. Off for a snapshot, which needs one
    /// frame to be the frame.
    var motion: Bool = true
}

private struct DubMappingKey: EnvironmentKey {
    static let defaultValue: DubMapping? = nil
}

extension EnvironmentValues {
    var dubMapping: DubMapping? {
        get { self[DubMappingKey.self] }
        set { self[DubMappingKey.self] = newValue }
    }
}

extension View {
    /// Mark a control as bindable in map mode. Outside map mode this
    /// changes nothing about the view.
    func mappable(_ action: DubAction) -> some View {
        modifier(DubMappableModifier(action: action))
    }
}

/// Lays the ring over the control. The control itself stays the same view
/// with map mode on and off: rebuilding all of them held up every click for
/// 0.3 s and more each way.
private struct DubMappableModifier: ViewModifier {
    let action: DubAction
    @Environment(\.dubMapping) private var mapping

    func body(content: Content) -> some View {
        let on = mapping.flatMap { action.canBeMapped(hasMidi: $0.hasMidi) ? $0 : nil }
        content
            // The control's own press is off: a click means "map me".
            .allowsHitTesting(on == nil)
            .accessibilityHidden(on != nil)
            .overlay {
                if let on { DubMapRing(action: action, mapping: on) }
            }
    }
}

/// The ring, the cap and the armed pulse.
private struct DubMapRing: View {
    let action: DubAction
    let mapping: DubMapping
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var pulse = false

    var body: some View {
        let armed = mapping.armed == action
        let pulsing = armed && mapping.motion && !reduceMotion
        RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
            .strokeBorder(
                DubColor.controlAccent.opacity(armed ? (pulsing && !pulse ? 0.45 : 1) : 0.55),
                style: StrokeStyle(lineWidth: armed ? 2 : 1, dash: armed ? [] : [4, 3]))
            .animation(
                pulsing ? .easeInOut(duration: 0.5).repeatForever(autoreverses: true) : .default,
                value: pulse)
            .contentShape(Rectangle())
            .onPressDown { mapping.arm(action) }
            .overlay(alignment: .topLeading) {
                DubMapBadge(action: action, armed: armed, mapping: mapping)
                    .padding(2)
            }
            .onAppear { pulse = pulsing }
            .onChange(of: pulsing) { now in pulse = now }
            .help(armed ? action.mapAsk(hasMidi: mapping.hasMidi).help : "Click to map this control")
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .accessibilityLabel(armed ? "Waiting to be mapped" : "Map this control")
    }
}

extension DubAction {
    /// A knob takes a knob: with no controller there is nothing to map it
    /// to, and it shows no ring that could only disappoint.
    func canBeMapped(hasMidi: Bool) -> Bool {
        !isKnob || hasMidi || DubKeymapStore.shared.midi(for: self) != nil
    }

    /// What an armed control asks for.
    func mapAsk(hasMidi: Bool) -> (cap: String, help: String) {
        let ways = "⌫ takes away what it has, Escape stops"
        if isKnob { return ("TURN A KNOB", "Turn the MIDI knob for this one — \(ways)") }
        if hasMidi { return ("KEY OR MIDI", "Press the key or the MIDI button for this control — \(ways)") }
        return ("PRESS A KEY", "Press the key for this control — \(ways)")
    }
}
