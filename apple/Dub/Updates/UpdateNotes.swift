//
//  UpdateNotes.swift
//  Dub
//
//  What is new, in a well that scrolls.
//

import SwiftUI

struct UpdateNotes: View {
    let pieces: [ReleaseNotes.Piece]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 5) {
                ForEach(Array(pieces.enumerated()), id: \.offset) { _, piece in
                    line(piece)
                }
            }
            .textSelection(.enabled)
            .tint(DubColor.controlAccent)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(DubSpacing.md)
        }
        .frame(height: 260)
        .background(DubColor.displayWell)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
    }

    @ViewBuilder
    private func line(_ piece: ReleaseNotes.Piece) -> some View {
        switch piece.kind {
        case .heading:
            Text(piece.styled)
                .font(DubFont.body.weight(.semibold))
                .foregroundStyle(DubColor.textPrimary)
                .padding(.top, DubSpacing.sm)
        case .point(let depth):
            HStack(alignment: .firstTextBaseline, spacing: DubSpacing.sm) {
                Text("•").foregroundStyle(DubColor.textTertiary)
                Text(piece.styled).foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .font(DubFont.body)
            .padding(.leading, CGFloat(depth) * DubSpacing.lg)
        case .text:
            Text(piece.styled)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
