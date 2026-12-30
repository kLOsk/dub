//
//  AlphaPage.swift
//  Dub
//

import SwiftUI

/// The unfinished features, each with its own switch and off until the DJ
/// turns it on (`AlphaFeature`).
struct AlphaPage: View {
    @ObservedObject var model: WaveformAppModel

    var body: some View {
        PreferenceGroup("In progress") {
            PreferenceSwitch(
                "DUB FX",
                "For playing dub with one turntable. Adds a DUB FX position to deck B's source switch. Flip it and a table of dub gear takes the deck's place: a bass filter, a phaser, a spring tank, a tape echo, the siren and your samples, all working on the record playing on deck A. The tune and the dub have a fader each on your mixer.",
                isOn: $model.dubFxEnabled)
            PreferenceSwitch(
                "Following beat grid",
                "For records played by a band. When a track loads and its beats wander off any even grid — live reggae, soul, rock — each beat gets its own line where the band played it, and its BPM turns blue. The small wave beside that BPM holds the track at one tempo while you mix; Decks shows it. A steady track keeps its even grid. Dub saves the lines with the track; turn this off and every track plays on its even grid again.",
                isOn: $model.followingGridEnabled, last: true)
        }
        // What feeds what on the DUB FX table (Daniel, 2026-12-27).
        PreferenceGroup("DUB FX: how the sound runs") {
            RigChain()
                .frame(maxWidth: .infinity)
                .padding(.vertical, DubSpacing.sm)
            PreferenceNote("BASS BIN and SEASICK sit in the record's own path: take the bass out and the tune loses it. After them the tune also feeds ROUND TRIP and THUNDER TANK, as loud as TRIM lets it in.")
            PreferenceNote("The echo runs on into the springs. The siren and the samples are heard as they are, and go into both as well.")
            PreferenceNote("So deck A's fader has the tune and deck B's has the dub: pull the tune down and the echo stays in the room. With WHAT GOES IN on SEND or MIC, that input takes the record's place and comes out on deck B's fader.")
        }
    }
}
