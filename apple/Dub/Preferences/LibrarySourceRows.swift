//
//  LibrarySourceRows.swift
//  Dub
//

import DubCore
import SwiftUI

/// The four apps Dub can read, each with its switch.
struct LibrarySourceRows: View {
    @ObservedObject var model: WaveformAppModel
    /// Where the apps keep their libraries, looked up once: a row must not
    /// ask the disk each time it is drawn.
    @State private var locations: [LibrarySourceLocation] = []

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            row(.serato, isOn: $model.seratoImportEnabled,
                detail: "Serato DJ 4's library, or the _Serato_ folder of Serato 3 and earlier, whichever Serato wrote last. Smart crates are left out.")
            row(.traktor, isOn: $model.traktorImportEnabled)
            row(.rekordbox, isOn: $model.rekordboxImportEnabled)
            row(.itunes, isOn: $model.itunesImportEnabled, detail: appleMusic, last: true)
        }
        .onAppear(perform: look)
    }

    private var appleMusic: String {
        "In Music, turn on Settings ▸ Files ▸ Share Library XML with other applications, so Dub can read it. With more than one Music library, Choose… picks which one."
    }

    private func row(
        _ kind: ImportedSourceKind, isOn: Binding<Bool>, detail: String? = nil, last: Bool = false
    ) -> some View {
        LibrarySourceRow(
            model: model, kind: kind, isOn: isOn,
            location: locations.first { $0.kind == kind.sourceTag },
            detail: detail, last: last, onLocationChange: look)
    }

    private func look() { locations = model.discoveredSourceLocations() }
}
