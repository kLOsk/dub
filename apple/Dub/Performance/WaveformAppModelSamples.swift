//
//  WaveformAppModelSamples.swift
//  Dub
//
//  The sounds Dub comes with (`Resources/Samples`; how they are made is in
//  `tools/samples/README.md`): a crate of them in the library, and eight on
//  the pads of a DJ who has none yet. And the tune it comes with
//  (`Resources/Tunes`), in the collection.
//

import DubCore
import Foundation

extension WaveformAppModel {

    /// Lay Dub's own samples into the open library. The library keeps note
    /// of having had them, so a crate the DJ deletes does not come back.
    func layInSamples() {
        guard let bundled = Bundle.main.url(forResource: "Samples", withExtension: nil) else {
            return
        }
        let tunes = Bundle.main.url(forResource: "Tunes", withExtension: nil)
        let library = self.library
        Task.detached(priority: .utility) {
            do {
                let folder = try URL(fileURLWithPath: library.giveSamples(bundled: bundled.path))
                // Read here and not on the main thread: by now the first
                // read of the DJ's other libraries has the database to
                // itself, and the window hung until it was through (22 s
                // with 2,183 tracks of Apple Music, 2026-12-27).
                let crates = try library.listCrates()
                await self.samplesAreIn(folder, crates: crates)
                if let tunes, try library.giveTunes(bundled: tunes.path) {
                    let count = try library.trackCount()
                    await MainActor.run { self.libraryModel.libraryTrackCount = count }
                }
            } catch {
                // The set goes on without a train horn: a line in the log,
                // and the next launch tries again.
                dubLog.error("Samples: \(error.localizedDescription, privacy: .public)")
            }
        }
    }

    private func samplesAreIn(_ folder: URL, crates: [LibraryCrate]) {
        libraryModel.crates = crates
        // Only where no pad was ever loaded: a shelf the DJ emptied is
        // saved as an empty one and stays so.
        guard UserDefaults.standard.object(forKey: Self.kSampleBank) == nil else { return }
        sampleBank = .starter(in: folder)
    }
}
