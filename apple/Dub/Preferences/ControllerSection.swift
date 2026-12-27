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

    private static let rows = [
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
                ForEach(Self.rows, id: \.0) { what, where_ in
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
            Text("It takes the place of two turntables and a mixer, and only while it is plugged in. MAP gives its pads and buttons other jobs.")
                .font(DubFont.micro)
                .foregroundStyle(DubColor.textTertiary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
