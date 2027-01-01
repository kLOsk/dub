//
//  GuidePhaseRow.swift
//  Dub
//

import SwiftUI

struct GuidePhaseRow: View {
    let phase: GuidePhase
    var onAnswer: () -> Void = {}

    var body: some View {
        HStack(alignment: .center, spacing: DubSpacing.md) {
            Text(phase.words)
                .font(.system(size: 13))
                .foregroundStyle(phase == .maybe ? DubColor.textSecondary : DubColor.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: DubSpacing.md)
            if let button = phase.button {
                Button(button, action: onAnswer)
                    .buttonStyle(DubButtonStyle())
            }
        }
    }
}
