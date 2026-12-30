//
//  WaveformAppModelController.swift
//  Dub
//
//  A controller in the place of turntables and mixer (PRD §5.6): who may be
//  one, when MAP shows its picture, and where its session plays.
//

import DubCore
import Foundation

extension WaveformAppModel {

    /// Two decks, and nothing comes in.
    static let controllerRouting = PerformanceRouting(
        deckAInput: [], deckBInput: [], outputChannels: 2, deckAOutputFirst: 1, deckBOutputFirst: 1, twoDeck: true)

    func whoStandsIn(among cards: [AudioDeviceInfo]) -> StandIns {
        StandIns(
            cards: cards, boxes: midi.boxes,
            isByItself: { [engine] in engine.isController(deviceName: $0.name) },
            // One the DJ has routed is no controller either.
            isKnown: { self.knownInterface($0) != nil || self.hasSavedRouting($0) },
            plays: { [engine, boxOnMap] in $0 == boxOnMap || engine.controllerHasADeck(device: $0) },
            // Not under the hand that is mapping it.
            held: mapMode ? openInterface : nil)
    }

    /// A controller that came or went over MIDI, as a sound card does.
    func watchBoxes() {
        boxesWatch = midi.$boxes.dropFirst().removeDuplicates().sink { [weak self] _ in
            // `$boxes` speaks before `boxes` has changed.
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.scheduleDeviceChangeReevaluation() } }
        }
        // The maps that were kept, before anything is said.
        _ = mapper
    }

    // MARK: The picture

    /// A controller that is there with no part mapped and no interface: MAP
    /// is the way in, in Prep too.
    var boxToMap: String? {
        guard engineMode == .prep, performanceDevices.isEmpty else { return nil }
        #if DEBUG
        guard debugRig.mode == nil else { return nil }
        #endif
        // The FLX2 is there once its sound card is.
        return midi.boxes.first { !engine.isController(deviceName: $0) }
    }

    /// MAP was clicked. Out of Prep it opens the decks for the controller, so
    /// there is something above its picture to give its other buttons to.
    func toggleMap() {
        guard !mapMode, let box = boxToMap else { return mapMode.toggle() }
        boxOnMap = box
        standInsChanged(toPerformance: true)
        mapMode = true
    }

    /// Whose picture stands under the decks: with MAP on, the controller that
    /// plays, or an interface nobody knows that might be one.
    func lookAtPicture() {
        let uid = openInterface?.uid ?? activeInterface?.uid
        let box = engineMode == .timecode && interfaceLost == nil ? uid.flatMap { standIns.boxes[$0] } : nil
        let underTheDecks = mapMode ? box : nil
        if pictured != underTheDecks { pictured = underTheDecks }
        mapper.show(mapMode || guideShowsController ? box : nil)
    }

    /// MAP is off: whoever has a deck now plays, and one that got none goes.
    func settleStandIn() {
        guard engineMode == .timecode, let open = openInterface else { return boxOnMap = nil }
        // With a tune on a deck it stays for the session, mapped or forgotten.
        let hasMusic = [deckA, deckB].contains { $0.hasTrack || $0.isThru }
        boxOnMap = hasMusic && open.isController ? standIns.boxes[open.uid] : nil
        let next = whoStandsIn(among: soundCards)
        let isController = next.controllers.contains { $0.uid == open.uid }
        let isThere = isController || next.interfaces.contains { $0.uid == open.uid }
        guard !isThere || isController != open.isController else { return }
        guard ![deckA, deckB].contains(where: \.isPlaying) else { return }
        standInsChanged()
    }

    // MARK: Its sound

    /// Where a controller's session plays. A Debug build may be sent
    /// somewhere else (`DebugSection`).
    func controllerSound(of device: AudioDeviceInfo) -> ControllerSound {
        var choice = controllerSetups[box(of: device)].sound
        #if DEBUG
        if let other = selectedOutputDevice, other.uid != device.uid {
            choice = ControllerSoundChoice(room: .init(card: .other(uid: other.uid)))
        }
        #endif
        return ControllerSound(own: device.outputChannels >= 2 ? device : nil, cards: outputDevices, choice: choice)
    }

    /// Picked in the picture: the session moves over with its decks as they
    /// are.
    func chooseControllerSound(room: ControllerSoundChoice.Place) {
        chooseSound { $0 = ControllerSoundChoice(room: room) }
    }

    func chooseControllerSound(phones: ControllerSoundChoice.Phones) {
        chooseSound { $0.phones = phones }
    }

    private func chooseSound(_ change: (inout ControllerSoundChoice) -> Void) {
        guard let device = activeInterface else { return }
        let before = controllerSound(of: device)
        var choice = ControllerSoundChoice(room: before.room, phones: before.phone)
        change(&choice)
        controllerSetups[box(of: device)].sound = choice
        #if DEBUG
        let wasSent = selectedOutputUID != nil
        selectedOutputUID = nil
        // That alone moves the session (`outputChosen`).
        if wasSent { return }
        #endif
        objectWillChange.send()
        if controllerSound(of: device) != before { outputChosen() }
    }

    /// The controller's own map and its sound, as they were on the first day.
    func forgetController() {
        guard let device = activeInterface else { return }
        mapper.forget()
        let before = controllerSound(of: device)
        controllerSetups[box(of: device)] = ControllerSetup()
        objectWillChange.send()
        if controllerSound(of: device) != before { outputChosen() }
    }

    /// What the picture has to know of the session.
    var controllerSession: ControllerMapView.Session {
        guard let device = activeInterface else { return .init() }
        return .init(
            sound: isOnController ? controllerSound(of: device) : nil,
            canForget: controllerSetups[box(of: device)] != ControllerSetup())
    }

    /// How Dub keeps a controller: by its MIDI name.
    private func box(of device: AudioDeviceInfo) -> String { standIns.boxes[device.uid] ?? device.name }
}
