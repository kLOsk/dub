//
//  LoudInput.swift
//  Dub
//

import Foundation

/// Watches a deck's input for a level that was cut off and has come right.
///
/// MWM Phase on an SL 3's PHONO input arrives as a square, and calibration
/// named it a Serato record (rig, 2026-12-31). Whatever a deck learned about a
/// signal like that is void once the DJ has flipped the switch to LINE, so the
/// deck is calibrated again, once, and nobody has to think of the button.
struct LoudInput: Equatable {
    private enum State: Equatable {
        case right
        case loud(since: Date)
        /// It stayed loud: this was no knock on the needle.
        case cutOff
        /// Well under the limit since then.
        case cameRight(since: Date)
    }

    /// Longer than a needle takes to land, and no longer than a record takes
    /// to be named: whatever was named while it was loud is looked at again.
    static let loudFor: TimeInterval = 1
    static let rightFor: TimeInterval = 1
    /// A switch or a gain knob moved, not a quieter spot on the record.
    static let fall: Float = 0.5
    /// The pitch is only as good as the name it is read against. A deck named
    /// 45 while it was cut off read −26 % at 33 once the input was right, and
    /// a limit of 20 % kept it at that (rig, 2026-12-31). A record named at
    /// the wrong speed reads −26 or +35 %; one being stopped goes on down.
    static let turningAbove = -40.0

    private var state = State.right

    /// - Parameters:
    ///   - rms: the louder side.
    ///   - pitchPercent: tells a record that turns from one that is being
    ///     stopped, which gets quieter too.
    /// - Returns: whether to calibrate the deck again.
    mutating func observe(rms: Float, locked: Bool, pitchPercent: Double, at now: Date) -> Bool {
        if SignalStatus.isTooLoud(rms) {
            switch state {
            case .right: state = .loud(since: now)
            case .loud(let since): if now.timeIntervalSince(since) >= Self.loudFor { state = .cutOff }
            case .cutOff: break
            case .cameRight: state = .cutOff
            }
            return false
        }
        let isRight = locked && pitchPercent > Self.turningAbove && rms < SignalStatus.tooLoud * Self.fall
        switch state {
        case .right: break
        case .loud: state = .right
        case .cutOff: if isRight { state = .cameRight(since: now) }
        case .cameRight(let since):
            guard isRight else {
                state = .cutOff
                break
            }
            guard now.timeIntervalSince(since) >= Self.rightFor else { break }
            state = .right
            return true
        }
        return false
    }
}
