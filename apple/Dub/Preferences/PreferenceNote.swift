//
//  PreferenceNote.swift
//  Dub
//

import SwiftUI

/// What a group is about, in the quiet tone under its title.
struct PreferenceNote: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(DubFont.micro)
            .foregroundStyle(DubColor.textTertiary)
            .fixedSize(horizontal: false, vertical: true)
    }
}
