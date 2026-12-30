//
//  ChoiceRow.swift
//  Dub
//

import SwiftUI

/// A setting that is one of a few: the name and the choices on one line, what
/// they are underneath.
struct ChoiceRow: View {
    let title: String
    let detail: String
    let options: [String]
    let selected: String
    var enabled = true
    let onChoose: (String) -> Void

    var body: some View {
        PreferenceRow(title: title, detail: detail, enabled: enabled) {
            Picker(title, selection: Binding(get: { selected }, set: onChoose)) {
                ForEach(options, id: \.self) { Text($0).tag($0) }
            }
            .labelsHidden()
            .pickerStyle(.segmented)
            .controlSize(.small)
            .fixedSize()
        }
    }
}
