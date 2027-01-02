//
//  AudioPage.swift
//  Dub
//

import DubCore
import SwiftUI

/// The hardware decides the mode. In Performance the interface and its
/// routing: read-only for a box `devices.toml` knows, set by the DJ for any
/// other (`AudioRoutingSection`, FFI 87).
struct AudioPage: View {
    @ObservedObject var model: WaveformAppModel

    /// These sections space themselves; the page only sets them apart.
    private let above = DubSpacing.xl - DubSpacing.xs

    var body: some View {
        if model.engineMode == .timecode, model.isRunning, let device = model.activeInterface {
            interface(device)
                .padding(.top, above)
        } else {
            PreferenceGroup("Now") {
                statusRow("Mode", model.engineMode.displayName)
                statusRow("Device", deviceName)
                PreferenceNote("Connect a DJ interface to enter Performance mode, and its routing shows here. With none connected Dub runs Track Preparation through the built-in output.")
            }
        }
        TraktorAudioSection()
            .padding(.top, above)
        RaneSL1Section()
            .padding(.top, above)
        #if DEBUG
        DebugSection(model: model)
            .padding(.top, above)
        #endif
    }

    @ViewBuilder
    private func interface(_ device: AudioDeviceInfo) -> some View {
        if model.isController(device) {
            ControllerSection(name: device.name, sound: model.controllerSound(of: device))
        } else {
            AudioRoutingSection(model: model, device: device)
                .id(device.uid)
        }
    }

    private func statusRow(_ label: String, _ value: String) -> some View {
        HStack(spacing: DubSpacing.sm) {
            Text(label)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
                .frame(width: 72, alignment: .leading)
            Text(value)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textPrimary)
            Spacer(minLength: 0)
        }
        .padding(.vertical, 2)
    }

    /// The device in play, as the DJ knows it.
    private var deviceName: String {
        switch model.engineMode {
        case .timecode:
            return model.selectedInputDevice?.name
                ?? model.performanceDevices.first?.name
                ?? "No interface connected"
        case .prep:
            let chosen = model.outputDevices.first { $0.uid == model.selectedOutputUID }
            return chosen?.name ?? "Built-in output (system default)"
        }
    }
}
