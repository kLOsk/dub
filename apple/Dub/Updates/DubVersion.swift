//
//  DubVersion.swift
//  Dub
//
//  A version as Dub's releases write it, `1.0.0-alpha.5`, and which of two
//  is the newer one: alpha.10 after alpha.9, beta after alpha, and 1.0.0
//  after both. The order is https://semver.org, rule 11.
//

import Foundation

struct DubVersion: Equatable, CustomStringConvertible {
    let numbers: [Int]
    /// What stands behind the dash; empty for a finished version.
    let stage: [String]

    /// Takes the release's tag too, which has a `v` in front.
    init?(_ text: String) {
        let bare = text.hasPrefix("v") ? text.dropFirst() : text[...]
        let known = bare.prefix { $0 != "+" }
        let parts = known.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        guard let front = parts.first else { return nil }
        let numbers = front.split(separator: ".", omittingEmptySubsequences: false).map(Self.number)
        guard numbers.count == 3, !numbers.contains(nil) else { return nil }
        self.numbers = numbers.compactMap { $0 }
        stage = parts.count < 2 ? [] : parts[1]
            .split(separator: ".", omittingEmptySubsequences: false).map(String.init)
        guard stage.allSatisfy(Self.isName) else { return nil }
    }

    var description: String {
        let front = numbers.map(String.init).joined(separator: ".")
        return stage.isEmpty ? front : front + "-" + stage.joined(separator: ".")
    }

    /// The Dub that is running.
    static var ofThisBuild: DubVersion? {
        (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String)
            .flatMap(DubVersion.init)
    }

    private static func number(_ text: Substring) -> Int? {
        !text.isEmpty && text.allSatisfy { $0.isASCII && $0.isNumber } ? Int(text) : nil
    }

    /// The version becomes part of a file's name, so nothing else gets in.
    private static func isName(_ text: String) -> Bool {
        !text.isEmpty && text.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }
    }
}

extension DubVersion: Comparable {
    static func < (old: DubVersion, new: DubVersion) -> Bool {
        if old.numbers != new.numbers {
            return old.numbers.lexicographicallyPrecedes(new.numbers)
        }
        // A finished version comes after everything that led to it.
        if old.stage.isEmpty || new.stage.isEmpty {
            return !old.stage.isEmpty && new.stage.isEmpty
        }
        for (a, b) in zip(old.stage, new.stage) where a != b {
            switch (number(a[...]), number(b[...])) {
            case let (a?, b?): return a < b
            case (_?, nil): return true
            case (nil, _?): return false
            case (nil, nil): return a < b
            }
        }
        return old.stage.count < new.stage.count
    }
}
