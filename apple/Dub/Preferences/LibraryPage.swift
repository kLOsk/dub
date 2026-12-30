//
//  LibraryPage.swift
//  Dub
//

import SwiftUI

/// The apps whose libraries Dub reads, and the copies of its own. Turning an
/// app on scans its default folder now and on every launch; its tracks merge
/// into the one library and its playlists appear in the sidebar.
struct LibraryPage: View {
    @ObservedObject var model: WaveformAppModel

    var body: some View {
        PreferenceGroup("Read from") {
            PreferenceNote("Turn an app on and Dub reads its library, now and at every launch: the tracks join your collection, the crates and playlists show in the sidebar. Dub never writes to the app. To use its grids, keys and cues without its playlists, right-click it in the sidebar and hide it.")
            LibrarySourceRows(model: model)
        }
        if order.isChoice { whoseGrids }
        PreferenceGroup("Copies of your library") {
            LibraryCopiesRow(model: model)
        }
    }

    private var order: ImportOrder { model.importOrderShown }

    /// Daniel, 2026-11-16: with more than one app on, say whose grid and
    /// whose cues a track gets; 2026-11-18: and let the DJ set the order.
    private var whoseGrids: some View {
        PreferenceGroup("Which app comes first") {
            PreferenceNote("For a track that is in more than one of them. What you set in Dub always wins, then \(order.names), then Dub's own analysis. Hot cues come from one app only, never a mix, and the HOT CUES heading says which. Changing the order updates every track you haven't locked or set yourself.")
            ImportOrderRows(order: order) { model.setImportOrder($0) }
        }
    }
}
