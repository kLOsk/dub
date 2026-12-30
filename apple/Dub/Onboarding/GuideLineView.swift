//
//  GuideLineView.swift
//  Dub
//

import SwiftUI

struct GuideLineView: View {
    let line: GuideLine
    let onAsk: (GuideLine.Ask) -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            GuideTick(kind: line.kind)
            VStack(alignment: .leading, spacing: 1) {
                Text(line.head)
                    .font(GuideFont.head)
                    .foregroundStyle(DubColor.textPrimary)
                    .frame(minHeight: GuideTick.size)
                Text(line.text)
                    .font(GuideFont.text)
                    .lineSpacing(2)
                    .foregroundStyle(DubColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let ask = line.ask {
                    Button(ask.title) { onAsk(ask) }
                        .buttonStyle(DubButtonStyle())
                        .padding(.top, 8)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: line.ask == nil ? .combine : .contain)
    }
}
