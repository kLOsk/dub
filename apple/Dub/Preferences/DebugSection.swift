//
//  DebugSection.swift
//  Dub
//
//  The part of Preferences ▸ Audio only a Debug build has: what to play on,
//  and where the sound comes out. It had four menus that hung on each other
//  and a paragraph to explain them (Daniel, 2026-12-26).
//

#if DEBUG
import DubCore
import SwiftUI

struct DebugSection: View {
    @ObservedObject var model: WaveformAppModel

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            Text("DEBUG BUILD")
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.textSecondary)
            VStack(alignment: .leading, spacing: 0) {
                row("Play on") {
                    Picker("Play on", selection: rig) {
                        Text(choices.automatic).tag(DebugRig.automatic)
                        Text("Prep").tag(DebugRig.prep)
                        Text("Two decks without hardware").tag(DebugRig.noHardware)
                        ForEach(choices.interfaces, id: \.uid) {
                            Text($0.name).tag(DebugRig.interface(uid: $0.uid))
                        }
                    }
                }
                Divider()
                row("Sound from") {
                    Picker("Sound from", selection: output) {
                        Text(choices.ownSound).tag(String?.none)
                        ForEach(choices.outputs, id: \.uid) { Text($0.name).tag(String?.some($0.uid)) }
                    }
                    .disabled(!choices.canMoveSound)
                }
            }
            .padding(.horizontal, 14)
            .background(DubColor.surface1)
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(DubColor.divider, lineWidth: 1))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            if let note = choices.note {
                Text(note)
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func row(_ title: String, @ViewBuilder menu: () -> some View) -> some View {
        HStack(spacing: DubSpacing.md) {
            Text(title)
                .foregroundStyle(DubColor.textSecondary)
                .frame(width: 96, alignment: .leading)
            menu()
                .labelsHidden()
                .pickerStyle(.menu)
                .fixedSize()
            Spacer(minLength: 0)
        }
        .font(DubFont.body)
        .padding(.vertical, 7)
    }

    private var choices: DebugChoices {
        DebugChoices(
            rig: model.debugRig,
            interfaces: model.performanceDevices,
            outputs: model.outputDevices,
            chosenOutput: model.selectedOutputUID,
            isController: model.isController)
    }

    /// One that was unplugged is not in the list: the menu says what Dub does
    /// instead.
    private var rig: Binding<DebugRig> {
        Binding(get: { choices.shown }, set: { model.debugRig = $0 })
    }

    private var output: Binding<String?> {
        Binding(get: { choices.shownOutput }, set: { model.selectedOutputUID = $0 })
    }
}

/// What the two menus offer and say, apart from the view so it is tested.
struct DebugChoices {
    /// Beside the three that are always there: one alone is what Automatic
    /// plays on.
    let interfaces: [AudioDeviceInfo]
    let outputs: [AudioDeviceInfo]
    let shown: DebugRig
    /// `nil` for the first line of the menu, `ownSound`.
    let shownOutput: String?
    let automatic: String
    let ownSound: String
    /// An interface's outputs go to the mixer, each deck on its own pair.
    let canMoveSound: Bool
    let note: String?

    init(
        rig: DebugRig, interfaces: [AudioDeviceInfo], outputs: [AudioDeviceInfo], chosenOutput: String?,
        isController: (AudioDeviceInfo) -> Bool
    ) {
        self.interfaces = interfaces.count > 1 ? interfaces : []
        automatic = "Automatic: " + (interfaces.first?.name ?? "Prep, nothing is plugged in")

        let device: AudioDeviceInfo?
        if case .interface(let uid) = rig, let one = interfaces.first(where: { $0.uid == uid }) {
            (shown, device) = (rig, one)
        } else {
            (shown, device) = rig.mode == nil ? (.automatic, interfaces.first) : (rig, nil)
        }
        canMoveSound = device.map(isController) ?? true
        ownSound = device.map { "The \($0.name) itself" } ?? "The Mac's output"
        let elsewhere = outputs.filter { $0.uid != device?.uid }
        self.outputs = elsewhere
        shownOutput = canMoveSound && elsewhere.contains { $0.uid == chosenOutput } ? chosenOutput : nil

        if let device, !canMoveSound {
            note = "The \(device.name) plays through its own outputs, into your mixer."
        } else if let device, shownOutput != nil {
            note = "Headphones work on the \(device.name) only, so you can't pre-listen this way."
        } else {
            note = nil
        }
    }
}
#endif
