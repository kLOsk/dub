//
//  DubKeymapStore.swift
//  Dub
//
//  What the DJ bound in map mode, and the table it resolves to (M18).
//
//  Serato's mechanism, which is the one to copy: turn MAP on, click a
//  control, press the key. The store is the persistence and the merge
//  behind that gesture. It holds only *overrides* — an action the DJ
//  rebound, or explicitly unbound — over `DubKeymap.defaults`, so the
//  default map stays the thing a profile is diffed against, and a
//  profile is small and readable.
//
//  ## One key, one action
//
//  Binding a chord that another action already holds moves it: the other
//  action is left unbound, whether its key came from the defaults or from
//  an earlier remap. That is what a DJ expects of a key (Serato does the
//  same) and it is what keeps the dispatcher's first-match order from ever
//  mattering.
//
//  ## MIDI beside the keys
//
//  An action can have a key and a control on a MIDI controller. The two are
//  kept apart, `dub.keymap.v1` and `dub.midimap.v1`: a key override with no
//  key in it means "the DJ took the key away", which mapping a pad does not.
//  The same rule holds in both: one control, one action.
//
//  A controller Dub knows (`KontrolMap`) starts with a map as the keyboard
//  does, from when it is plugged in. That map is by control, not by action:
//  two controllers may play the same thing. What the DJ maps goes over it,
//  and `MidiMap.off` holds what is no longer Dub's to give.
//

import Foundation

/// The DJ's overrides over the default map, persisted under
/// `dub.keymap.v1`.
final class DubKeymapStore: ObservableObject {

    /// The app's one store. The tests run hosted in the app, where
    /// `UserDefaults.standard` holds the DJ's real map: one that called
    /// `reset()` wiped it (2026-12-26). So under test this is a map of its
    /// own, empty at every run, and a `var` for a test that wants another.
    static var shared = DubKeymapStore(defaults: QuitGuard.underTest ? forTests : .standard)

    private static var forTests: UserDefaults {
        let name = "dub.tests.keymap"
        guard let suite = UserDefaults(suiteName: name) else { fatalError("no settings to test with") }
        suite.removePersistentDomain(forName: name)
        return suite
    }

    /// One override: a chord, or `nil` for "the DJ unbound this".
    struct Override: Codable, Equatable {
        var chord: DubKeyChord?
    }

    /// What the DJ did with the controls on controllers.
    struct MidiMap: Equatable {
        /// Mapped, by action.
        var own: [String: MidiBinding] = [:]
        /// Controls that no longer play what Dub gave them.
        var off: Set<MidiControl> = []
        var isEmpty: Bool { own.isEmpty && off.isEmpty }
    }

    private static let key = "dub.keymap.v1"
    private static let midiKey = "dub.midimap.v1"
    private static let midiOffKey = "dub.midimap.off.v1"

    /// Bumped on every change so views holding legends re-read them.
    @Published private(set) var revision: Int = 0

    private(set) var overrides: [String: Override] = [:] {
        didSet {
            rebuild()
            revision &+= 1
        }
    }

    private(set) var midi = MidiMap() {
        didSet {
            readMidi()
            revision &+= 1
        }
    }
    /// The controllers plugged in: those Dub knows bring a map along.
    var controllers: [String] = [] {
        didSet {
            guard controllers != oldValue else { return }
            readMidi()
            revision &+= 1
        }
    }
    /// The one touched last. Where two play the same thing, its name is the
    /// one to print.
    var inHand: String? {
        didSet { if inHand != oldValue { revision &+= 1 } }
    }
    /// What every control plays, Dub's map and the DJ's over it.
    private(set) var midiMap: [MidiControl: MidiTarget] = [:]

    /// The resolved table — defaults with overrides applied.
    private(set) var resolved: [DubBinding] = []
    private(set) var resolvedByAction: [DubAction: DubBinding] = [:]

    private let defaults: UserDefaults

    init(defaults: UserDefaults) {
        self.defaults = defaults
        if let data = defaults.data(forKey: Self.key),
           let stored = try? JSONDecoder().decode([String: Override].self, from: data)
        {
            overrides = stored
        }
        if let data = defaults.data(forKey: Self.midiKey),
           let stored = try? JSONDecoder().decode([String: MidiBinding].self, from: data)
        {
            midi.own = stored
        }
        if let data = defaults.data(forKey: Self.midiOffKey),
           let stored = try? JSONDecoder().decode(Set<MidiControl>.self, from: data)
        {
            midi.off = stored
        }
        giveBackShifts()
        rebuild()
        readMidi()
    }

    // MARK: - MIDI

    /// What plays `action` on a controller, the one to print first.
    func midi(for action: DubAction) -> MidiBinding? { midis(for: action).first }

    /// All that plays `action`. An endless knob plays both of a pair, and
    /// Bass Bin's knob both of its clicks.
    func midis(for action: DubAction) -> [MidiBinding] {
        midiMap.filter { Self.plays($0.value, action) }
            .map { MidiBinding(control: $0.key, style: $0.value.style) }
            .sorted { rank($0, for: action).lexicographicallyPrecedes(rank($1, for: action)) }
    }

    private static func plays(_ target: MidiTarget, _ action: DubAction) -> Bool {
        if target.action == action { return true }
        if let pair = action.turnPair, target.action == pair.right { return !target.style.isButton }
        if case .fxBin = action { return target.action == .knob(.binStep) }
        return false
    }

    /// Lowest first: its own button before the knob of a pair, the
    /// controller in hand, what the DJ mapped, and then the left one.
    private func rank(_ binding: MidiBinding, for action: DubAction) -> [Int] {
        [
            midiMap[binding.control]?.action == action ? 0 : 1,
            binding.control.device == inHand ? 0 : 1,
            midi.own.values.contains(binding) ? 0 : 1,
            Int(binding.control.number), Int(binding.control.channel),
        ]
    }

    /// Everything a controller plays.
    var midiActions: [DubAction] {
        Set(midiMap.values.map(\.action)).sorted { $0.id < $1.id }
    }

    /// What Preferences ▸ Keys lists: all that Dub has a key for or no button
    /// for, and whatever else is mapped to a key or a controller.
    var listed: [DubAction] {
        var seen = Set<DubAction>()
        return (DubKeymap.defaults.map(\.action) + DubKeymap.buttonless + resolved.map(\.action) + midiActions)
            .filter { $0.isRemappable && seen.insert($0).inserted }
    }

    /// Bind `action` to a control on a controller, taking it away from
    /// whatever it played before.
    func bind(_ action: DubAction, to binding: MidiBinding) {
        guard action.isRemappable, !binding.control.isShift else { return }
        var next = midi
        next.own = next.own.filter { $0.value.control != binding.control }
        if KontrolMap.given[binding.control] == MidiTarget(action: action, style: binding.style) {
            next.own[action.id] = nil
            next.off.remove(binding.control)
        } else {
            next.own[action.id] = binding
            // It moved here: on this controller it is nowhere else any more.
            for (control, target) in KontrolMap.given
            where control == binding.control
                || control.device == binding.control.device && target.action == action
            {
                next.off.insert(control)
            }
        }
        midi = next
        persistMidi()
    }

    /// The same control, taken for another kind.
    func restyle(_ control: MidiControl, _ style: MidiStyle) {
        guard let id = midi.own.first(where: { $0.value.control == control })?.key else { return }
        midi.own[id]?.style = style
        persistMidi()
    }

    /// The map as it was, after a control that was taken for another.
    func putBackMidi(_ map: MidiMap) {
        midi = map
        persistMidi()
    }

    /// Until 2026-12-28 a SHIFT was taken for a button like any other, and
    /// then was no SHIFT any more. What such a map took goes back.
    private func giveBackShifts() {
        let mistaken = midi.own.filter { $0.value.control.isShift }
        guard !mistaken.isEmpty else { return }
        var next = midi
        for (id, binding) in mistaken {
            next.own[id] = nil
            next.off = next.off.filter { control in
                control.device != binding.control.device || KontrolMap.given[control]?.action.id != id
                    || next.own.values.contains { $0.control == control }
            }
        }
        midi = next
        persistMidi()
    }

    private func readMidi() {
        let own = Dictionary(
            midi.own.sorted(by: { $0.key < $1.key }).compactMap { id, binding in
                DubAction(id: id).map { (binding.control, MidiTarget(action: $0, style: binding.style)) }
            }, uniquingKeysWith: { first, _ in first })
        midiMap = KontrolMap.given
            .filter { controllers.contains($0.key.device) && !midi.off.contains($0.key) }
            .merging(own) { _, own in own }
    }

    private func persistMidi() {
        persist(midi.own, isEmpty: midi.own.isEmpty, under: Self.midiKey)
        persist(midi.off, isEmpty: midi.off.isEmpty, under: Self.midiOffKey)
    }

    private func persist<Value: Encodable>(_ value: Value, isEmpty: Bool, under key: String) {
        if isEmpty {
            defaults.removeObject(forKey: key)
        } else if let data = try? JSONEncoder().encode(value) {
            defaults.set(data, forKey: key)
        }
    }

    // MARK: - Editing

    /// Bind `action` to `chord`, taking the chord away from whatever held
    /// it. `⌘,` cannot be taken and cannot be rebound.
    func bind(_ action: DubAction, to chord: DubKeyChord) {
        guard action.isRemappable, !action.isKnob else { return }
        // `⌘,` cannot be taken either.
        guard !resolved.contains(where: { !$0.action.isRemappable && Self.matches($0, chord) }) else { return }
        var next = overrides
        for holder in resolved where holder.transport == .key && holder.action != action {
            guard holder.action.isRemappable, Self.matches(holder, chord) else { continue }
            next[holder.action.id] = Override(chord: nil)
        }
        next[action.id] = Override(chord: chord)
        overrides = next
        persist()
    }

    /// Leave `action` with nothing on it, key or MIDI.
    func clear(_ action: DubAction) {
        guard action.isRemappable else { return }
        let gone = Set(midis(for: action).map(\.control))
        if !gone.isEmpty {
            var next = midi
            next.own = next.own.filter { !gone.contains($0.value.control) }
            next.off.formUnion(gone.filter { KontrolMap.given[$0] != nil })
            midi = next
            persistMidi()
        }
        guard !action.isKnob else { return }
        var next = overrides
        next[action.id] = Override(chord: nil)
        overrides = next
        persist()
    }

    /// Back to the defaults, everywhere.
    func reset() {
        overrides = [:]
        persist()
        midi = MidiMap()
        persistMidi()
    }

    /// Whether the DJ changed `action` from its default.
    func isOverridden(_ action: DubAction) -> Bool {
        overrides[action.id] != nil
    }

    /// Whether anything differs from the defaults — what a reset would undo.
    var hasOverrides: Bool { !overrides.isEmpty || !midi.isEmpty }

    // MARK: - Resolution

    private func rebuild() {
        // What the DJ bound wins over a default that wants the same key:
        // a map made before the defaults existed (2026-11-17) keeps every
        // key it had, and the default that collides simply goes unbound.
        let bound: [DubBinding] = overrides.sorted(by: { $0.key < $1.key }).compactMap { id, o in
            guard let chord = o.chord, let action = DubAction(id: id) else { return nil }
            return Self.binding(action, chord)
        }
        var table: [DubBinding] = []
        var seen = Set<String>()
        for binding in DubKeymap.defaults {
            seen.insert(binding.action.id)
            if let override = overrides[binding.action.id] {
                if let chord = override.chord {
                    table.append(Self.binding(binding.action, chord))
                }
                // `nil`: unbound on purpose — drop the default.
            } else if !binding.action.isRemappable
                || !bound.contains(where: { Self.sameKey($0, binding) })
            {
                table.append(binding)
            }
        }
        // Actions with no default — or bound since — exist only as overrides.
        for binding in bound where !seen.contains(binding.action.id) {
            table.append(binding)
        }
        resolved = table
        resolvedByAction = Dictionary(
            table.map { ($0.action, $0) }, uniquingKeysWith: { first, _ in first })
    }

    private static func binding(_ action: DubAction, _ chord: DubKeyChord) -> DubBinding {
        DubBinding(
            action: action, match: .code(chord.code),
            requiresCommand: chord.command, requiresShift: chord.shift,
            requiresControl: chord.control, requiresOption: chord.option,
            legend: chord.legend)
    }

    /// Whether two bindings fire on the same key, modifiers included. A
    /// `.character` default is compared on its printed glyph.
    private static func sameKey(_ a: DubBinding, _ b: DubBinding) -> Bool {
        guard a.requiresCommand == b.requiresCommand, a.requiresShift == b.requiresShift,
              a.requiresControl == b.requiresControl, a.requiresOption == b.requiresOption
        else { return false }
        switch (a.match, b.match) {
        case (.code(let x), .code(let y)): return x == y
        case (.character(let x), .character(let y)): return x.caseInsensitiveCompare(y) == .orderedSame
        default: return a.legend.caseInsensitiveCompare(b.legend) == .orderedSame
        }
    }

    /// Whether a binding fires on `chord`.
    private static func matches(_ binding: DubBinding, _ chord: DubKeyChord) -> Bool {
        sameKey(binding, Self.binding(binding.action, chord))
    }

    private func persist() { persist(overrides, isEmpty: overrides.isEmpty, under: Self.key) }
}
