//
//  RaneSL1Section.swift
//  Dub
//
//  Preferences ▸ Audio, only while a Rane SL 1 is plugged in: PHONO or LINE,
//  one setting for both turntables. The box has no switch for it and its
//  maker's software is gone, so the DJ's choice is kept here and Dub sets
//  the box to it each time it opens one.
//

import DubCore
import SwiftUI

struct RaneSL1Section: View {
    @StateObject private var inputs = RaneSL1Inputs()

    var body: some View {
        if let phono = inputs.phono {
            RaneSL1Switch(phono: Binding(get: { phono }, set: { inputs.set(phono: $0) }))
        }
    }
}

struct RaneSL1Switch: View {
    @Binding var phono: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            Text("RANE SL 1")
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.textSecondary)
            row
            Text(
                "Phono is for turntables plugged into the box. Switch it off for CD players and for Phase. The box has one setting for both decks."
            )
            .font(DubFont.micro)
            .foregroundStyle(DubColor.textTertiary)
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var row: some View {
        HStack(spacing: DubSpacing.sm) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Deck A and Deck B")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textPrimary)
                Text("Channels 1/2 and 3/4")
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textTertiary)
            }
            Spacer(minLength: DubSpacing.md)
            Text("Phono")
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
            Toggle("", isOn: $phono)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
                .accessibilityLabel("Phono, both decks")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, DubSpacing.sm)
        .background(DubColor.surface1)
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(DubColor.divider, lineWidth: 1))
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }
}

/// The DJ's choice, and the box it is for.
@MainActor
final class RaneSL1Inputs: ObservableObject {
    /// What the box says it is at; nil with none plugged in.
    @Published private(set) var phono: Bool?

    /// Sets the box and says what it answers. Off the main thread: it waits
    /// for the box.
    typealias Tell = @Sendable (_ phono: Bool) -> Bool?

    private static let key = "dub.sl1Phono"
    private static let queue = DispatchQueue(label: "dub.rane-sl1")

    private let defaults: UserDefaults
    private let tell: Tell

    init(defaults: UserDefaults = .standard, tell: @escaping Tell = { setSl1Phono(on: $0) }) {
        self.defaults = defaults
        self.tell = tell
        send(Self.choice(in: defaults))
    }

    /// PHONO until the DJ says otherwise: it is a turntable's box.
    static func choice(in defaults: UserDefaults) -> Bool {
        defaults.object(forKey: key) as? Bool ?? true
    }

    /// At launch, for the boxes Dub opens from here on.
    static func setAsChosen(_ defaults: UserDefaults = .standard) {
        let phono = choice(in: defaults)
        queue.async { _ = setSl1Phono(on: phono) }
    }

    func set(phono: Bool) {
        defaults.set(phono, forKey: Self.key)
        self.phono = phono
        send(phono)
    }

    private func send(_ phono: Bool) {
        Self.queue.async { [weak self, tell] in
            let says = tell(phono)
            Task { @MainActor [weak self] in self?.phono = says }
        }
    }
}
