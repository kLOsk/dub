//
//  PreferenceSwitch.swift
//  Dub
//

import SwiftUI

/// A setting that is on or off.
struct PreferenceSwitch: View {
    let title: String
    let detail: String
    @Binding var isOn: Bool
    var enabled = true
    var last = false

    init(_ title: String, _ detail: String, isOn: Binding<Bool>, enabled: Bool = true, last: Bool = false) {
        self.title = title
        self.detail = detail
        self._isOn = isOn
        self.enabled = enabled
        self.last = last
    }

    var body: some View {
        PreferenceRow(title: title, detail: detail, enabled: enabled, last: last) {
            Toggle(title, isOn: $isOn)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
        }
    }
}
