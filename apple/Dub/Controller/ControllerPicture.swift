//
//  ControllerPicture.swift
//  Dub
//
//  What stands under the decks while MAP is on and a controller plays: the
//  plain controller with what to do on its left and where it sounds on its
//  right. Values only; `ControllerMapView` has the model.
//

import SwiftUI

struct ControllerPicture: View {
    let guide: ControllerGuide.State
    let plate: ControllerPlateState
    let sound: ControllerSound?
    let canForget: Bool
    var motion = true
    var onPick: (RigPart) -> Void = { _ in }
    var onHasNone: () -> Void = {}
    var onRoom: (ControllerSoundChoice.Place) -> Void = { _ in }
    var onPhones: (ControllerSoundChoice.Phones) -> Void = { _ in }
    var onForget: () -> Void = {}

    var body: some View {
        GeometryReader { geo in
            let fit = Fit(geo.size)
            HStack(alignment: .top, spacing: 0) {
                ControllerGuide(state: guide, onHasNone: onHasNone)
                    .padding(EdgeInsets(top: 18, leading: 20, bottom: 0, trailing: 18))
                    .frame(width: fit.column)
                Spacer(minLength: 0)
                ControllerPlate(state: plate, u: fit.scale, motion: motion, onPick: onPick)
                    .padding(.top, Fit.above)
                Spacer(minLength: 0)
                if fit.hasMenus {
                    ControllerSoundMenus(
                        sound: sound, canForget: canForget, name: guide.device,
                        onRoom: onRoom, onPhones: onPhones, onForget: onForget)
                        .padding(EdgeInsets(top: 18, leading: 18, bottom: 16, trailing: 20))
                        .frame(width: fit.column)
                }
            }
            .frame(width: geo.size.width, height: geo.size.height, alignment: .top)
        }
        .background(DubColor.surface0)
        .clipped()
    }

    /// How large the controller can be in the room there is. Beside the DUB
    /// FX table that is half the window, and the menus are left out.
    struct Fit: Equatable {
        static let above: CGFloat = 11
        private static let below: CGFloat = 13
        private static let largest: CGFloat = 1.35

        let hasMenus: Bool
        let column: CGFloat
        let scale: CGFloat

        init(_ size: CGSize) {
            hasMenus = size.width >= 1_100
            column = hasMenus ? 236 : 208
            let wide = size.width - column * (hasMenus ? 2 : 1) - (hasMenus ? 0 : 12)
            let high = size.height - Self.above - Self.below
            scale = max(0.1, min(wide / ControllerPlate.size.width, high / ControllerPlate.size.height, Self.largest))
        }
    }
}
