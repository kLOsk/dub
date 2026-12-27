//
//  SampleCutter.swift
//  Dub
//
//  The cut in hand, for the views that follow a drag. An object of its own
//  beside the model: a drag moves sixty times a second, and everything that
//  watches the model would redraw with it.
//

import Combine
import Foundation

@MainActor
final class SampleCutter: ObservableObject {

    @Published var cut: SampleCut?
    /// The last piece kept, for the bar to say so.
    @Published var keptName: String?
    /// A piece is being written; another press waits for it.
    @Published var isWriting = false

    /// Where the playhead stood when the DJ began, and goes back to.
    private(set) var cameFromSecs: Double = 0

    func begin(_ cut: SampleCut, cameFromSecs: Double) {
        self.cut = cut
        self.cameFromSecs = cameFromSecs
        keptName = nil
        isWriting = false
    }

    func end() {
        cut = nil
        keptName = nil
    }

    func change(_ edit: (inout SampleCut) -> Void) {
        guard var next = cut else { return }
        edit(&next)
        if next != cut {
            // What was kept is no longer what is marked.
            if keptName != nil, next.inSecs != cut?.inSecs || next.outSecs != cut?.outSecs {
                keptName = nil
            }
            cut = next
        }
    }
}
