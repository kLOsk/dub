//
//  ScratchCover.swift
//  Dub
//
//  A Quick Scratch pad's record, as it sticks out of its sleeve: the same
//  picture as the one on the deck, small and still. A sound has its own
//  colours and its own length round the record, so four pads are four
//  records to the eye.
//

import AppKit
import Metal

enum ScratchCover {
    /// Across, in points.
    static let side: CGFloat = 44

    /// Where they are drawn, one after the other, so a pad pressed twice ends
    /// with its last record. Not where the samples are pressed: those must
    /// not wait for a picture.
    static let drawing = DispatchQueue(label: "dub.scratch.covers", qos: .utility)

    /// Have the deck's own pictures ready to be drawn before a pad is hit.
    static func warm() {
        guard let device = WaveformView.preferredDevice() else { return }
        for prepare in [ScratchRecordPicture.warm, ScratchLinePicture.warm] {
            do { try prepare(device) } catch { NSLog("ScratchCover: \(error)") }
        }
    }

    /// Drawn for a Retina screen, on `drawing`. `nil` print: a record with
    /// nothing on it yet.
    static func image(_ printed: ScratchPrint?) -> CGImage? {
        guard let device = WaveformView.preferredDevice(), let paper = ScratchLabel.blank else {
            return nil
        }
        do {
            let picture = try ScratchRecordPicture(
                device: device, label: paper, onTheDeck: false,
                generation: { 1 }, printed: { printed }, position: { _ in 0 })
            return try ScratchPaneRenderer(device: device, picture: picture)
                .image(points: CGSize(width: side, height: side), scale: 2)
        } catch {
            NSLog("ScratchCover: \(error)")
            return nil
        }
    }
}
