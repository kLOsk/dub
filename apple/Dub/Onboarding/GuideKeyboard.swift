//
//  GuideKeyboard.swift
//  Dub
//

import SwiftUI

/// A Mac keyboard with Dub's map on it, as it stands.
struct GuideKeyboard: View {
    let keys: [GuideKey]

    var body: some View {
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .fill(LinearGradient(
                    colors: [Color(hex: 0xA3A7AD), Color(hex: 0x7E838B)], startPoint: .top, endPoint: .bottom))
                .overlay {
                    RoundedRectangle(cornerRadius: 16, style: .continuous)
                        .strokeBorder(Color(hex: 0xC3C7CD), lineWidth: 1)
                }
                .shadow(color: .black.opacity(0.5), radius: 10, y: 8)
                .frame(width: GuideKey.board.width, height: GuideKey.board.height)
                .offset(x: GuideKey.board.minX, y: GuideKey.board.minY)
            ForEach(keys) { key in
                GuideKeyView(key: key)
                    .frame(width: key.frame.width, height: key.frame.height)
                    .offset(x: key.frame.minX, y: key.frame.minY)
            }
        }
        .frame(width: GuideArt.size.width, height: GuideArt.size.height, alignment: .topLeading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Dub's keys on a Mac keyboard: " + spoken)
    }

    private var spoken: String {
        keys.compactMap { key in key.word.map { "\(key.cap.isEmpty ? "space" : key.cap): \($0)" } }
            .joined(separator: ", ")
    }
}
