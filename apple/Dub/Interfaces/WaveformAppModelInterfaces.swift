//
//  WaveformAppModelInterfaces.swift
//  Dub
//

import DubCore

extension WaveformAppModel {

    /// Twice a second from the decks' poll: which turntables have been
    /// recognised, and on a box Dub has no tried map for, whether there is
    /// something to tell its makers.
    func listenToInterface() {
        guard engineMode == .timecode, isRunning, !isInternalMixer, interfaceLost == nil, let device = activeInterface,
              !isController(device)
        else { return interfaces.leave() }
        let seat = InterfaceDesk.Seat(
            uid: device.uid, name: device.name, routing: currentRouting(device),
            isTried: knownInterface(device)?.verified == true)
        guard interfaces.isListening(on: seat) else { return }
        var now: [DeckSide: ControlRecord] = [:]
        for side in twoDeckMode ? [DeckSide.a, .b] : [.a] {
            now[side] = ControlRecord(engine.deckTelemetry(deckIdx: side.ffiDeckIdx))
        }
        interfaces.listen(on: seat, now)
        guard !hasMusic else { return }
        interfaces.consider { (device, inputChannelCount(device)) }
    }
}
