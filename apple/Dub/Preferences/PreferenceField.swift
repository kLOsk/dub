//
//  PreferenceField.swift
//  Dub
//

import SwiftUI

/// A setting that is typed in: the name, the field, what it is for.
struct PreferenceField: View {
    let title: String
    let detail: String
    @Binding var text: String
    var last = false

    init(_ title: String, _ detail: String, text: Binding<String>, last: Bool = false) {
        self.title = title
        self.detail = detail
        self._text = text
        self.last = last
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: DubSpacing.md) {
                    Text(title)
                        .font(DubFont.body)
                        .foregroundStyle(DubColor.textPrimary)
                        .frame(width: 120, alignment: .leading)
                    TextField(title, text: $text)
                        .textFieldStyle(.roundedBorder)
                        .font(DubFont.body)
                }
                PreferenceNote(detail)
            }
            .padding(.vertical, DubSpacing.sm)
            if !last { Divider() }
        }
    }
}
