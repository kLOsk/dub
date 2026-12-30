//
//  RecordingPage.swift
//  Dub
//

import SwiftUI

/// Vinyl recording (M26a) and naming what was ripped (M26c). On, Prep grows
/// a REC switch, and with a DJ interface connected the status strip a PREP /
/// PERF one, so the DJ can hop into Prep to record without unplugging.
struct RecordingPage: View {
    @ObservedObject var model: WaveformAppModel

    var body: some View {
        PreferenceGroup("Vinyl") {
            PreferenceSwitch(
                "Vinyl recording",
                "Record a side through your DJ interface in Prep mode. A PREP · REC · PERF switch appears in the top bar; REC starts a rip.",
                isOn: $model.vinylRecordingEnabled, last: true)
        }
        PreferenceGroup("Identify ripped tracks") {
            PreferenceField(
                "AcoustID key",
                "Free from acoustid.org/new-application. Without it, Identify in the rip review panel does nothing. Naming a track costs one request and never contacts MusicBrainz.",
                text: $model.acoustIdKey)
            PreferenceSwitch(
                "Also identify the pressing",
                "Adds album, label and catalogue number by asking MusicBrainz at one request a second. Slower, and it often cannot settle on one release for a compilation — artist and title arrive without it.",
                isOn: $model.ripIdentifyPressing, last: !model.ripIdentifyPressing)
            if model.ripIdentifyPressing {
                PreferenceField(
                    "Discogs token",
                    "Optional. Adds Discogs' style tags and pressing detail. Kept in your login Keychain, not in Dub's preferences.",
                    text: $model.discogsToken, last: true)
            }
        }
    }
}
