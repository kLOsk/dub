//
//  Stored.swift
//  Dub
//
//  A setting a view shows and changes, kept across launches. Used in
//  place of `@AppStorage`, which in Dub's window leaves the view as it
//  was: the value is saved with the click, and the view is only built
//  again when something else moves it. A press on the waveform's zoom
//  took over a second to show (2026-11-20), and a fold of the library's
//  sidebar the same, until the next click landed on the row that had been
//  there before (Daniel, 2026-12-26). Here the value lives in an object
//  the view observes, and the defaults are written on the side.
//

import Combine
import SwiftUI

/// Every view with the same key sees one value: PREFERENCES changes the
/// library's text size and the library behind it follows.
@MainActor
@propertyWrapper
struct Stored<Value: Equatable>: DynamicProperty {
    @ObservedObject private var setting: StoredSetting<Value>

    var wrappedValue: Value {
        get { setting.value }
        nonmutating set { setting.set(newValue) }
    }

    var projectedValue: Binding<Value> {
        let setting = setting
        return Binding(get: { setting.value }, set: { setting.set($0) })
    }

    init(wrappedValue: Value, _ key: String, store: StoredSettings? = nil) {
        setting = (store ?? .shared).setting(key, default: wrappedValue, read: { $0 as? Value }, write: { $0 })
    }

    /// A choice among named cases is saved as its raw value, as
    /// `@AppStorage` saved it.
    init(wrappedValue: Value, _ key: String, store: StoredSettings? = nil)
    where Value: RawRepresentable {
        setting = (store ?? .shared).setting(
            key, default: wrappedValue,
            read: { ($0 as? Value.RawValue).flatMap(Value.init(rawValue:)) },
            write: { $0.rawValue })
    }
}

/// One key's value, for as long as Dub runs.
@MainActor
final class StoredSetting<Value: Equatable>: ObservableObject {
    @Published private(set) var value: Value

    private let load: () -> Value
    private let save: (Value) -> Void

    fileprivate init(load: @escaping () -> Value, save: @escaping (Value) -> Void) {
        self.load = load
        self.save = save
        value = load()
    }

    /// Saved first: `LibraryRowLayout` and the window read some of these
    /// from the defaults themselves while the views are built.
    func set(_ new: Value) {
        guard new != value else { return }
        save(new)
        if new != value { value = new }
    }

    fileprivate func reload() {
        let now = load()
        if now != value { value = now }
    }
}

/// The settings of one defaults store, one object to a key.
@MainActor
final class StoredSettings {
    static let shared = StoredSettings(.standard)

    private let defaults: UserDefaults
    private var settings: [String: (object: AnyObject, reload: () -> Void)] = [:]
    private var changes: AnyCancellable?

    init(_ defaults: UserDefaults) {
        self.defaults = defaults
        // A value written past these objects still reaches the views.
        changes = NotificationCenter.default
            .publisher(for: UserDefaults.didChangeNotification, object: defaults)
            .sink { [weak self] _ in
                if Thread.isMainThread {
                    MainActor.assumeIsolated { self?.reload() }
                } else {
                    Task { @MainActor in self?.reload() }
                }
            }
    }

    func setting<Value: Equatable>(
        _ key: String, default initial: Value,
        read: @escaping (Any) -> Value?, write: @escaping (Value) -> Any
    ) -> StoredSetting<Value> {
        if let known = settings[key]?.object as? StoredSetting<Value> { return known }
        let defaults = defaults
        let made = StoredSetting<Value>(
            load: { defaults.object(forKey: key).flatMap(read) ?? initial },
            save: { defaults.set(write($0), forKey: key) })
        settings[key] = (made, { [weak made] in made?.reload() })
        return made
    }

    private func reload() {
        for setting in settings.values { setting.reload() }
    }
}
