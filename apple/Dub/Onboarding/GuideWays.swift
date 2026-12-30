//
//  GuideWays.swift
//  Dub
//

import SwiftUI

/// The record, and beside it what makes it play.
struct GuideWays: View {
    let art: GuideArt
    let ways: [GuidePlay.Way]

    var body: some View {
        HStack(spacing: 0) {
            art.picture("play")
                .frame(width: 430, height: GuideArt.size.height)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 20) {
                ForEach(ways, content: row)
            }
            .padding(.leading, 36)
            .padding(.trailing, 24)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(width: GuideArt.size.width, height: GuideArt.size.height)
    }

    private func row(_ way: GuidePlay.Way) -> some View {
        HStack(spacing: 18) {
            cap(way)
            VStack(alignment: .leading, spacing: 1) {
                Text(way.head)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(DubColor.textPrimary)
                Text(way.text)
                    .font(GuideFont.text)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func cap(_ way: GuidePlay.Way) -> some View {
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        return Text(way.cap)
            .font(.system(size: 15, weight: .bold))
            .tracking(0.6)
            .lineLimit(1)
            .minimumScaleFactor(0.6)
            .foregroundStyle(way.isLit ? DubColor.surface0 : DubColor.textPrimary)
            .padding(.horizontal, 6)
            .frame(width: 75, height: 41)
            .background(shape.fill(way.isLit ? DubColor.controlAccent : DubColor.surface3))
            .overlay { if !way.isLit { shape.strokeBorder(DubColor.plateEdge, lineWidth: 1) } }
    }
}
