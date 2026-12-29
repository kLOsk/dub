//
//  ControllerSection.swift
//  Dub
//
//  Preferences ▸ Audio while a controller stands in for turntables and
//  mixer (PRD §5.6). Nothing is routed and nothing is measured, so there is
//  nothing to set: it says what plugs in where, and what its hands are.
//

import SwiftUI

struct ControllerSection: View {
    let name: String
    /// Where it plays, for one Dub does not know.
    var sound: ControllerSound?

    /// One nobody has printed a word on for Dub.
    init(name: String, sound: ControllerSound? = nil) {
        self.name = name
        self.sound = name.contains(Flx2.device) ? nil : sound
    }

    private var rows: [(String, String)] {
        guard let sound else { return Self.flx2 }
        return [
            ("Speakers", sound.roomTitle),
            ("Headphones", sound.phoneTitle),
            ("Turntables", "The wheels, PLAY, CUE and the tempo faders you mapped"),
            ("Mixer", "The faders and knobs you mapped. The crossfader cuts"),
            ("Pads", "What you gave them with MAP"),
        ]
    }

    private static let flx2 = [
        ("Speakers", "MASTER, on the back"),
        ("Headphones", "PHONES, on the front"),
        ("Turntables", "Wheels, PLAY, CUE and TEMPO. With SHIFT a wheel goes fast through the track, and CUE back to its start"),
        ("Mixer", "Volume, HIGH, MID, LOW, the filters, the crossfader and the headphone buttons"),
        ("Pads", "By the word above them: hot cues, sirens, loops, samples"),
        ("BEAT SYNC", "Echo Out. Dub has no sync"),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            Text("CONTROLLER")
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.textSecondary)
            VStack(alignment: .leading, spacing: 0) {
                Text(name)
                    .font(DubFont.body.weight(.semibold))
                    .foregroundStyle(DubColor.textPrimary)
                    .padding(.vertical, DubSpacing.md)
                ForEach(rows, id: \.0) { what, where_ in
                    Divider()
                    HStack(alignment: .firstTextBaseline, spacing: DubSpacing.md) {
                        Text(what)
                            .foregroundStyle(DubColor.textSecondary)
                            .frame(width: 96, alignment: .leading)
                        Text(where_)
                            .foregroundStyle(DubColor.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(DubFont.body)
                    .padding(.vertical, 9)
                }
            }
            .padding(.horizontal, 14)
            .background(DubColor.surface1)
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(DubColor.divider, lineWidth: 1))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            Text("It takes the place of two turntables and a mixer, and only while it is plugged in. MAP shows a picture of it: click a part and move the one that should do it. There you also pick where it plays.")
                .font(DubFont.micro)
                .foregroundStyle(DubColor.textTertiary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
