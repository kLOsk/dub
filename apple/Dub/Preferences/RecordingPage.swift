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
                "Free from acoustid.org/new-application. Without it, Identify in the rip review panel does nothing. With it, a track gets its title, artist, album and genre.",
                text: $model.acoustIdKey)
            PreferenceField(
                "Discogs token",
                "Optional. Also looks for the exact pressing and takes genre and year from Discogs, which is slower. Kept in your login Keychain, not in Dub's preferences.",
                text: $model.discogsToken, last: true)
        }
    }
}
