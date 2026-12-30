//
//  GuideKeyView.swift
//  Dub
//

import SwiftUI

struct GuideKeyView: View {
    let key: GuideKey

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: GuideKey.radius, style: .continuous)
        shape
            .fill(face)
            .overlay(alignment: .top) {
                shape.strokeBorder(
                    LinearGradient(colors: [.white.opacity(0.13), .clear], startPoint: .top, endPoint: .center),
                    lineWidth: 1)
            }
            .overlay { print }
            .background { shape.fill(.black.opacity(0.75)).offset(y: 1.5) }
    }

    @ViewBuilder
    private var print: some View {
        switch key.corner {
        case .left: small.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
        case .right: small.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
        case .none: middle
        }
    }

    private var small: some View {
        Text(key.cap)
            .font(.system(size: 10))
            .foregroundStyle(ink)
            .padding(.horizontal, 7)
            .padding(.bottom, 6)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: key.corner == .left ? .bottomLeading : .bottomTrailing)
            .overlay(alignment: .topTrailing) {
                Text(key.sign)
                    .font(.system(size: 11))
                    .foregroundStyle(ink)
                    .padding(6)
            }
    }

    private var middle: some View {
        VStack(spacing: 0) {
            if !key.cap.isEmpty {
                Text(key.cap)
                    .font(.system(size: key.frame.height < 40 ? 10 : 16))
            }
            if let word = key.word {
                Text(word)
                    .font(.system(size: 10, weight: .semibold))
                    .padding(.top, key.cap.isEmpty ? 18 : 0)
            }
        }
        .foregroundStyle(ink)
        .lineLimit(1)
        .minimumScaleFactor(0.8)
    }

    private var ink: Color {
        switch key.side {
        case .a: return Self.inkA
        case .b: return Self.inkB
        case .both: return Color(hex: 0xD3D7DD)
        case nil: return Color(hex: 0x8F96A1)
        }
    }

    private var face: Color {
        switch key.side {
        case .a: return Color(hex: 0x2B231A)
        case .b: return Color(hex: 0x18262A)
        case .both: return Color(hex: 0x24262B)
        case nil: return Color(hex: 0x141518)
        }
    }

    /// The decks' colours, light enough to read small on a black key.
    static let inkA = Color(hex: 0xE0AE74)
    static let inkB = Color(hex: 0x86B9C3)
    static let inkBoth = Color(hex: 0xB9BEC7)
}
