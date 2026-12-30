//
//  GuideLines.swift
//  Dub
//

import SwiftUI

/// A page's lines, side by side in three columns.
struct GuideLines: View {
    let lines: [GuideLine]
    var onAsk: (GuideLine.Ask) -> Void = { _ in }

    var body: some View {
        HStack(alignment: .top, spacing: 22) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                GuideLineView(line: line, onAsk: onAsk)
            }
            // Two lines keep the width of three.
            ForEach(lines.count..<max(3, lines.count), id: \.self) { _ in
                Color.clear.frame(maxWidth: .infinity, maxHeight: 1)
            }
        }
    }
}
