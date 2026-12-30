//
//  GuidePlate.swift
//  Dub
//

import SwiftUI

/// What is on the plate of one bin: a switch or a button, and a word.
struct GuidePlate: View {
    let bin: GuideMusic.Bin
    let onSwitch: (ImportedSourceKind, Bool) -> Void
    let onFolder: () -> Void

    @State private var showsHow = false

    var body: some View {
        VStack(spacing: 4) {
            control.frame(height: 25)
            Text(bin.word)
                .font(.system(size: 12).monospacedDigit())
                .foregroundStyle(bin.isFull ? DubColor.textPrimary : DubColor.textSecondary)
                .lineLimit(1)
        }
        .frame(width: 124, height: 52)
        .popover(isPresented: $showsHow, arrowEdge: .bottom) { how }
    }

    @ViewBuilder
    private var control: some View {
        switch bin.control {
        case .toggle(let isOn):
            Toggle(bin.name, isOn: Binding { isOn } set: { on in bin.kind.map { onSwitch($0, on) } })
                .toggleStyle(.switch)
                .labelsHidden()
                .tint(DubColor.controlAccent)
        case .button(let title):
            Button(title) { bin.kind == nil ? onFolder() : (showsHow = true) }
                .buttonStyle(DubButtonStyle(height: 25))
                .accessibilityLabel("\(bin.name): \(title)")
        case nil:
            EmptyView()
        }
    }

    private var how: some View {
        Text(bin.kind.flatMap(GuideMusic.how) ?? "")
            .font(GuideFont.text)
            .foregroundStyle(DubColor.textPrimary)
            .fixedSize(horizontal: false, vertical: true)
            .frame(width: 300)
            .padding(DubSpacing.lg)
    }
}
