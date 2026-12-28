//
//  LaunchTurn.swift
//  Dub
//
//  How the record on the launch screen comes round: let go at three o'clock,
//  at 33⅓, and stopped with its marker at twelve, which is Dub's app icon.
//  The pace and the rest at twelve are Daniel's (2026-12-28).
//

import Foundation

enum LaunchTurn {
    static let secsPerTurn = 1.8
    static let turns = 0.75
    /// From full speed to a stop, evenly, as a hand does it.
    static let brakeSecs = 0.62
    static let secs = turns * secsPerTurn + brakeSecs / 2
    /// How long it stands at twelve before the decks appear.
    static let restSecs = 0.6
    static let fadeSecs = 0.35

    struct Step: Equatable {
        var secs: Double
        /// Clockwise from twelve.
        var turns: Double
    }

    /// Let go, braked, still; then the slipmat gives a little.
    static let steps = [
        Step(secs: 0, turns: -turns),
        Step(secs: secs - brakeSecs, turns: -brakeSecs / 2 / secsPerTurn),
        Step(secs: secs, turns: 0),
        Step(secs: secs + 0.13, turns: -0.0056),
        Step(secs: secs + 0.26, turns: 0),
    ]
}
