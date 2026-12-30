//
//  LibraryCopiesRow.swift
//  Dub
//

import DubCore
import SwiftUI

/// The library's copies: when the last one was made, what is in them, and the
/// way back to one.
struct LibraryCopiesRow: View {
    @ObservedObject var model: WaveformAppModel
    @State private var copies: [LibraryBackupInfo] = []

    var body: some View {
        HStack(alignment: .top, spacing: DubSpacing.md) {
            VStack(alignment: .leading, spacing: 3) {
                Text(copies.first.map { "Last copy: \($0.dateText)" } ?? "No copy yet")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textPrimary)
                PreferenceNote("Dub copies its library once a day, and before it removes tracks or a new version changes it: cues, grids, crates and ratings, not your music files. The copies are on this Mac. Put one on another drive now and then.")
            }
            Spacer(minLength: DubSpacing.md)
            if let newest = copies.first { buttons(newest) }
        }
        .padding(.vertical, DubSpacing.sm)
        .onAppear { copies = (try? model.library.backups()) ?? [] }
    }

    @ViewBuilder
    private func buttons(_ newest: LibraryBackupInfo) -> some View {
        Button("Show in Finder") {
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: newest.path)])
        }
        .controlSize(.small)
        Menu("Go back to…") {
            ForEach(copies, id: \.path) { copy in
                Button(copy.dateText) { model.confirmRestore(copy) }
            }
        }
        .controlSize(.small)
        .fixedSize()
        .disabled(model.restoreBlocked != nil)
        .help(model.restoreBlocked ?? "Return the library to one of its copies")
    }
}
