//
//  SettingsInMemory.swift
//  DubTests
//

import Foundation

/// Settings that leave no file behind. Whatever is not overridden here goes
/// to the real settings of the Dub on this Mac, so a kind of value a test
/// is the first to save gets its line.
final class SettingsInMemory: UserDefaults {
    private var values: [String: Any] = [:]
    override func object(forKey key: String) -> Any? { values[key] }
    override func set(_ value: Any?, forKey key: String) { values[key] = value }
    override func set(_ value: Double, forKey key: String) { values[key] = value }
    override func set(_ value: Bool, forKey key: String) { values[key] = value }
    override func removeObject(forKey key: String) { values[key] = nil }
    override func double(forKey key: String) -> Double { values[key] as? Double ?? 0 }
    override func bool(forKey key: String) -> Bool { values[key] as? Bool ?? false }
}
