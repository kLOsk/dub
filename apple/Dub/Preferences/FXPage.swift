//
//  FXPage.swift
//  Dub
//

import SwiftUI

/// The dub instruments (PRD §6.3). Echo out has no switch: it is one button
/// per deck, out of the way until it is pressed. DUB FX (F-38) is on Alpha.
struct FXPage: View {
    @ObservedObject var model: WaveformAppModel

    var body: some View {
        PreferenceGroup("On the rack bar") {
            PreferenceSwitch(
                "Dub siren",
                "The siren box: five tones that sound while you hold the key, a dub snare, a laser, and one DUB knob that takes them deeper and brings in the echo. Keys come from map mode.",
                isOn: $model.sirenEnabled)
            ChoiceRow(
                title: "The siren's snare",
                detail: "What the SNARE key plays. Roots is tight, with the most spring. Fat is deep and squashed. Heavy is deep with a clap on it. Pick one to hear it; while a deck plays, it changes without a sound.",
                options: model.sirenSnareLabels, selected: model.sirenSnare,
                enabled: model.sirenEnabled, onChoose: { model.chooseSirenSnare($0) })
            PreferenceSwitch(
                "Keep the siren on the beat",
                "The tones sweep, the laser fires and the echo repeats at the nearest pace that fits the deck's beat, counted from when you press the key. The DUB knob still makes them slower. With no tempo on the deck, or with this off, they run at their own pace.",
                isOn: $model.sirenDelaySync, enabled: model.sirenEnabled, last: true)
        }
    }
}
