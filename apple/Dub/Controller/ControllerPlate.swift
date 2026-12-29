//
//  ControllerPlate.swift
//  Dub
//
//  A plain controller with two decks and a mixer, to be clicked in map mode
//  (Daniel's drawing, 2026-12-29). It is no picture of any one model, and
//  nothing on it can be played: the hands are on the real one.
//

import SwiftUI

struct ControllerPlate: View {
    let state: ControllerPlateState
    /// Its height over 396 points.
    let u: CGFloat
    var motion = true
    var onPick: (RigPart) -> Void = { _ in }

    static let size = CGSize(width: deckWidth * 2 + mixerWidth, height: 396)
    private static let deckWidth: CGFloat = 354
    private static let mixerWidth: CGFloat = 380

    /// A cap's words stay large enough to read, so in a small picture the
    /// ones on small parts move out over the corner.
    private func corner(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
        let short = max(0, 1 - u)
        return CGPoint(x: x - 33 * short, y: y - 20 * short)
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 12 * u, style: .continuous)
        HStack(spacing: 0) {
            deck(.a)
            mixer
            deck(.b)
        }
        .frame(width: Self.size.width * u, height: Self.size.height * u)
        .background(
            shape.fill(
                LinearGradient(colors: [DubColor.Plate.top, DubColor.Plate.bottom], startPoint: .top, endPoint: .bottom))
                .shadow(color: .black.opacity(0.55), radius: 13 * u, y: 10 * u))
        .overlay(shape.strokeBorder(DubColor.Plate.edge, lineWidth: 1).allowsHitTesting(false))
    }

    // MARK: A deck

    private func deck(_ side: DeckSide) -> some View {
        ZStack(alignment: .topLeading) {
            let wheel = RigPart.on(side, .wheel)
            part(wheel, CGRect(x: 14, y: 14, width: WheelFace.size, height: WheelFace.size), radius: nil, cap: .zero) {
                WheelFace(side: side, u: u, at: state.at(wheel), ask: state.ask(of: wheel), count: state.count)
            }
            fader(.on(side, .tempo), "TEMPO", CGRect(x: 280, y: 14, width: 60, height: 368))
            button(.on(side, .cue), .cue, x: 62)
            button(.on(side, .play), .play, x: 148)
        }
        .frame(width: Self.deckWidth * u, height: Self.size.height * u, alignment: .topLeading)
    }

    private func button(_ which: RigPart, _ kind: PlateButtonFace.Kind, x: CGFloat) -> some View {
        part(which, CGRect(x: x, y: 286, width: 68, height: 68), radius: nil, cap: CGPoint(x: -6, y: -7)) {
            PlateButtonFace(kind: kind, u: u, isDown: isDown(which))
        }
        .overlay(alignment: .topLeading) {
            PlatePrint(which.name.uppercased(), u: u)
                .frame(width: 68 * u)
                .offset(x: x * u, y: 359 * u)
        }
    }

    // MARK: The mixer

    private var mixer: some View {
        ZStack(alignment: .topLeading) {
            ForEach([DeckSide.a, .b], id: \.self) { side in
                let isA = side == .a
                ForEach(Array([RigPart.Kind.high, .mid, .low, .filter].enumerated()), id: \.offset) { i, kind in
                    let knob = RigPart.on(side, kind)
                    part(knob, CGRect(origin: CGPoint(x: isA ? 12 : 292, y: 14 + 68 * CGFloat(i)), size: KnobFace.size), cap: corner(3, 3)) {
                        KnobFace(label: knob.name.uppercased(), u: u, at: state.at(knob))
                    }
                }
                let x: CGFloat = isA ? 98 : 222
                fader(.on(side, .volume), "VOLUME", CGRect(x: x, y: 14, width: 60, height: 214))
                let phones = RigPart.on(side, .phones)
                part(
                    phones, CGRect(x: x + 4, y: 242, width: 52, height: 34), radius: 7, cap: corner(-3, -7)
                ) {
                    PlateButtonFace(kind: .phones, u: u, isDown: isDown(phones))
                }
            }
            part(.crossfader, CGRect(origin: CGPoint(x: 51, y: 306), size: CrossfaderFace.size)) {
                CrossfaderFace(u: u, at: state.at(.crossfader))
            }
        }
        .frame(width: Self.mixerWidth * u, height: Self.size.height * u, alignment: .topLeading)
        .background(Color.white.opacity(0.018))
        .overlay(alignment: .leading) { DubColor.divider.frame(width: 1) }
        .overlay(alignment: .trailing) { DubColor.divider.frame(width: 1) }
    }

    // MARK: Any part

    /// A tempo is slowest at the top, a volume shut at the bottom.
    private func fader(_ which: RigPart, _ label: String, _ place: CGRect) -> some View {
        part(which, place) {
            let at = state.at(which)
            FaderFace(label: label, size: place.size, u: u, at: which.kind == .tempo ? at : 1 - at)
        }
    }

    private func part(
        _ which: RigPart, _ place: CGRect, radius: CGFloat? = 6, cap: CGPoint = CGPoint(x: 3, y: 3),
        @ViewBuilder _ face: () -> some View
    ) -> some View {
        ControllerPartFrame(
            part: which, state: state, u: u, radius: radius, capAt: cap, motion: motion, onPick: onPick
        ) {
            face().frame(width: place.width * u, height: place.height * u)
        }
        .offset(x: place.minX * u, y: place.minY * u)
        .zIndex(state.armed == which ? 1 : 0)
    }

    private func isDown(_ part: RigPart) -> Bool { (state.parts[part]?.at ?? 0) > 0.5 }
}
