//
//  ControllerSoundMenus.swift
//  Dub
//
//  The column to the right of a controller's picture: where its session
//  plays, and the way back to the first day.
//

import SwiftUI

struct ControllerSoundMenus: View {
    /// `nil` while no session of the controller's is there to be sent
    /// anywhere.
    let sound: ControllerSound?
    let canForget: Bool
    var name = ""
    var onRoom: (ControllerSoundChoice.Place) -> Void = { _ in }
    var onPhones: (ControllerSoundChoice.Phones) -> Void = { _ in }
    var onForget: () -> Void = {}

    @State private var isAsking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let sound {
                menu("MASTER GOES TO", sound.rooms, chosen: sound.roomTitle, pick: onRoom)
                menu("HEADPHONES GO TO", sound.phones, chosen: sound.phoneTitle, pick: onPhones)
                if sound.phones.count == 1 {
                    Text("There is one output only, so you can't pre-listen.")
                        .font(.system(size: 12))
                        .foregroundStyle(DubColor.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
            Button("Forget this controller…") { isAsking = true }
                .buttonStyle(PlateMenuFace())
                .disabled(!canForget)
                .opacity(canForget ? 1 : 0.45)
                .confirmationDialog("Forget everything you mapped on the \(name)?", isPresented: $isAsking) {
                    Button("Forget", role: .destructive, action: onForget)
                    Button("Keep", role: .cancel) {}
                } message: {
                    Text("Its wheels, faders and knobs, and where its sound goes. What you gave its pads stays.")
                }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private func menu<Value: Hashable>(
        _ title: String, _ options: [ControllerSound.Option<Value>], chosen: String, pick: @escaping (Value) -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.textSecondary)
            Menu {
                ForEach(options, id: \.self) { option in Button(option.title) { pick(option.value) } }
            } label: {
                Text(chosen).font(.system(size: 12, weight: .semibold))
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .disabled(options.count < 2)
            .padding(.horizontal, 7)
            .frame(maxWidth: .infinity, minHeight: 30, alignment: .leading)
            .overlay(alignment: .trailing) {
                if options.count > 1 {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundStyle(DubColor.textSecondary)
                        .padding(.trailing, 10)
                        .allowsHitTesting(false)
                }
            }
            .plateMenuBox()
            .accessibilityLabel(title.capitalized)
            .accessibilityValue(chosen)
        }
    }
}
