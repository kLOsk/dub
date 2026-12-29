//
//  ControllerMapper.swift
//  Dub
//
//  Map mode's other half: the parts of a controller, each asked for with a
//  click in its picture and learned by the engine from the hand that moves it
//  (`controllerLearn`). What was learned is kept for the next time the
//  controller is there.
//

import Combine
import DubCore
import Foundation

@MainActor
final class ControllerMapper: ObservableObject {
    /// A part as it is mapped and as it stands.
    struct Stand: Equatable {
        var label = ""
        /// A wheel's in one turn.
        var steps = 0
        /// A wheel that knows a hand on top.
        var feels = false
        /// 0…1, or how far round; `nil` until it has moved.
        var at: Double?
        /// Just now.
        var isTouched = false
    }

    /// The controller in the picture, by its MIDI name.
    @Published private(set) var device: String?
    @Published private(set) var parts: [RigPart: Stand] = [:]
    @Published private(set) var lesson: ControllerLesson?
    /// The part learned last.
    @Published private(set) var last: RigPart?

    private let engine: DubEngine
    private let setups: ControllerSetups
    /// A part was clicked, so nothing else waits for a key any more.
    private let onArm: () -> Void
    private var timer: Timer?

    /// How long a part glows after it moved.
    private static let glowMs: UInt32 = 250

    init(engine: DubEngine, setups: ControllerSetups, onArm: @escaping () -> Void = {}) {
        self.engine = engine
        self.setups = setups
        self.onArm = onArm
        for (device, setup) in setups.all where !setup.map.isEmpty {
            engine.setControllerMap(device: device, map: setup.map)
        }
    }

    deinit { timer?.invalidate() }

    var armed: RigPart? { lesson.flatMap { RigPart(id: $0.part) } }

    /// Whether there is anything to forget about it.
    var hasOwnMap: Bool { device.map { !setups[$0].map.isEmpty } ?? false }

    /// Take this controller into the picture, or with `nil` none.
    func show(_ next: String?) {
        guard next != device else { return }
        disarm()
        device = next
        last = nil
        look()
        timer?.invalidate()
        timer = nil
        guard next != nil else { return }
        let timer = Timer(timeInterval: 1 / 30, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.look() }
        }
        // Common: a menu held open must not stop a lesson.
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    /// A part was clicked: ask for it, or no more if it is being asked for.
    func arm(_ part: RigPart) {
        guard let device else { return }
        guard part != armed else { return disarm() }
        onArm()
        last = nil
        _ = engine.controllerLearn(device: device, part: part.id)
        look()
    }

    func disarm() {
        guard lesson != nil else { return }
        engine.endControllerLesson()
        lesson = nil
    }

    /// Take away what the armed part has.
    func clear() {
        guard let device, let armed else { return }
        disarm()
        engine.clearControllerPart(device: device, part: armed.id)
        keep(device)
        look()
    }

    /// The wheel has no touch, or no edge.
    func hasNone() {
        guard lesson != nil else { return }
        engine.controllerHasNone()
        look()
    }

    /// As it was before anything was mapped on it.
    func forget() {
        guard let device else { return }
        disarm()
        last = nil
        engine.setControllerMap(device: device, map: "")
        keep(device)
        look()
    }

    private func keep(_ device: String) { setups[device].map = engine.controllerMap(device: device) }

    /// Thirty times a second while there is a picture.
    func look() {
        guard let device else {
            if !parts.isEmpty { parts = [:] }
            return
        }
        var lesson = engine.controllerLesson()
        if let done = lesson, done.learned {
            engine.endControllerLesson()
            keep(done.device)
            last = RigPart(id: done.part)
            lesson = nil
        }
        if lesson != self.lesson { self.lesson = lesson }
        var now: [RigPart: Stand] = [:]
        for part in engine.controllerParts(device: device) {
            guard let id = RigPart(id: part.id) else { continue }
            now[id] = Stand(
                label: part.label, steps: Int(part.stepsPerTurn), feels: part.feels,
                // As fine as the picture can show it.
                at: part.at.map { (Double($0) * 512).rounded() / 512 },
                isTouched: part.quietMs < Self.glowMs)
        }
        if now != parts { parts = now }
    }
}
