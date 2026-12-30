//
//  DecksPage.swift
//  Dub
//

import SwiftUI

/// What a deck shows and what it does when a track lands on it: the
/// load-into-playing guard (M10.5r, PRD §5.5 / §6.4), loudness auto-gain
/// (PRD §8.4) and hot-cue grid snap. The two signs over the strip come last:
/// they are explained here, not set.
struct DecksPage: View {
    @ObservedObject var model: WaveformAppModel
    @Stored(MainWindowController.hideMenuBarKey) private var hideMenuBar = true

    var body: some View {
        loading
        quickScratch
        PreferenceGroup("Screen") {
            PreferenceSwitch(
                "Keep the menu bar away in full screen",
                "The menu bar and Dock stay hidden even when the pointer touches the edge of the screen, so nothing slides over the decks mid-set. The keys still work: ⌘, for Preferences, ⌃⌘F to leave full screen, ⌘Q to quit (Dub asks first). Off, macOS shows them when you reach the edge.",
                isOn: $hideMenuBar, last: true)
                .onChange(of: hideMenuBar) { _ in MainWindowController.applyMenuBarPreference() }
        }
        PreferenceGroup("The two signs over the waveform") { StripControlsLegend() }
    }

    private var loading: some View {
        PreferenceGroup("Loading and cues") {
            PreferenceSwitch(
                "Allow loading onto a playing deck",
                "In Performance mode. Off, a drop or Space-load onto a running deck flashes the pane red: lift the needle or pause first. Prep always allows the load.",
                isOn: $model.allowLoadIntoRunningDeckInPerformance)
            PreferenceSwitch(
                "Auto-match loudness on load",
                "Tracks load at one loudness, so you don't ride the trim. Off, they load untouched and you set the level at the mixer. Loudness is measured and shown either way.",
                isOn: $model.loudnessAutoGainEnabled)
            PreferenceSwitch(
                "Snap cue points to the beat grid",
                "A hot cue you set lands on the nearest beat line, so a rough tap lands clean. Off, it lands exactly at the playhead.",
                isOn: $model.cueSnapToGridEnabled, last: true)
        }
    }

    private var quickScratch: some View {
        PreferenceGroup("Quick Scratch") {
            PreferenceSwitch(
                "Show the record",
                "Press a Quick Scratch pad and the deck becomes the record you scratch, with an orange marker where the sound starts. The sound comes back every turn. EVERY TURN and TONE take the loop's place and its keys. Off, the deck stays as it is and the sample plays once, like a track.",
                isOn: $model.scratchRecordEnabled)
            PreferenceSwitch(
                "Draw your scratch",
                "Beside the record, over one bar of the tune. A push goes up, a pull comes down, and thick is loud. Dub can't see the fader on your mixer, so it draws only your hand.",
                isOn: model.scratchRecordEnabled ? $model.scratchLineEnabled : .constant(false),
                enabled: model.scratchRecordEnabled, last: true)
        }
    }
}
