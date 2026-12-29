//
//  ControllerGuideStep.swift
//  Dub
//
//  One thing a hand is asked to do: ticked, to be done now, or later.
//

import SwiftUI

struct ControllerGuideStep: View {
    enum Progress { case done, now, later }

    let number: Int
    let words: ControllerWords
    let state: Progress
    var note: String?

    var body: some View {
        HStack(alignment: .top, spacing: 9) {
            dot
            VStack(alignment: .leading, spacing: 2) {
                Text(words.what)
                    .font(.system(size: 14, weight: state == .now ? .semibold : .medium))
                    .foregroundStyle(state == .now ? DubColor.textPrimary : DubColor.textSecondary)
                if state == .now {
                    ForEach([words.how, note].compactMap { $0 }, id: \.self) {
                        Text($0).font(.system(size: 12)).foregroundStyle(DubColor.textSecondary)
                    }
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            .padding(.top, 1)
        }
        .accessibilityElement(children: .combine)
        .accessibilityValue(state == .done ? "done" : "")
    }

    @ViewBuilder
    private var dot: some View {
        Group {
            switch state {
            case .done:
                Image(systemName: "checkmark").foregroundStyle(DubColor.surface0)
                    .frame(width: 20, height: 20).background(Circle().fill(DubColor.stateLocked))
            case .now:
                Text("\(number)").foregroundStyle(DubColor.surface0)
                    .frame(width: 20, height: 20).background(Circle().fill(DubColor.controlAccent))
            case .later:
                Text("\(number)").foregroundStyle(DubColor.textSecondary)
                    .frame(width: 20, height: 20)
                    .background(Circle().strokeBorder(DubColor.textTertiary, lineWidth: 1.5))
            }
        }
        .font(.system(size: 11, weight: .bold))
    }
}
