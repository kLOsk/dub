//
//  InterfaceWatch.swift
//  Dub
//
//  A DJ interface that goes in the middle of a set (PRD §2.2, stage
//  tests 11 and 13): the cable slips, the hub loses power, the Mac
//  sleeps. Dub used to empty both decks and drop to Prep. Now the engine
//  is kept as it stood, the decks stay on screen, and the same engine
//  goes on when an interface is back (`reconnectPerformance`, FFI 100).
//
//  Here are the two decisions, pure and tested, and the plate the DJ
//  sees meanwhile. `WaveformAppModel` carries them out.
//

import DubCore
import SwiftUI

/// The interface a Performance session runs on.
struct OpenInterface: Equatable {
    let uid: String
    let name: String
    /// It stands in for turntables and mixer: another engine altogether, so
    /// neither kind can take over the other's decks.
    var isController = false
}

/// What to do about the interfaces that are plugged in now.
enum InterfaceMove: Equatable {
    /// The one in use is there.
    case carryOn
    /// None is. The decks wait for one.
    case hold
    /// Put the decks on this one.
    case reconnect(OpenInterface)
    /// None is, and nothing is on the decks to wait with.
    case leave

    /// `lost`: the audio is known to be dead, whatever the list says.
    static func next(
        open: OpenInterface, lost: Bool, decksInUse: Bool, present: [OpenInterface]
    ) -> InterfaceMove {
        let present = present.filter { $0.isController == open.isController }
        let same = present.first { $0.uid == open.uid }
        if same != nil, !lost { return .carryOn }
        // Some drivers name an interface by the port it is in, so the same
        // one in another port has a new UID. Failing both, the spare.
        if let next = same ?? present.first(where: { $0.name == open.name }) ?? present.first {
            return .reconnect(next)
        }
        return decksInUse ? .hold : .leave
    }
}

/// Notices an interface that has stopped calling for audio while it is
/// still listed: one that went and came back between two looks at the
/// list, or did not wake with the Mac.
struct AudioStallWatch {

    /// Longer than any driver pauses to change its rate or buffer.
    static let limitSecs: TimeInterval = 2
    /// For a stream that has not called yet: a driver still coming up.
    static let firstCallLimitSecs: TimeInterval = 10

    private struct Stream {
        var count: UInt64
        var since: TimeInterval
        var hasRun = false

        mutating func stalled(_ count: UInt64, now: TimeInterval) -> Bool {
            if count != self.count {
                self = Stream(count: count, since: now, hasRun: true)
            }
            return now - since >= (hasRun ? limitSecs : firstCallLimitSecs)
        }
    }

    private var output: Stream?
    private var input: Stream?

    /// `now` must not count time asleep (`systemUptime`).
    mutating func stalled(_ beat: AudioHeartbeat?, now: TimeInterval) -> Bool {
        guard let beat else {
            self = AudioStallWatch()
            return false
        }
        var out = output ?? Stream(count: beat.output, since: now)
        var stalled = out.stalled(beat.output, now: now)
        output = out
        if let count = beat.input {
            var stream = input ?? Stream(count: count, since: now)
            stalled = stream.stalled(count, now: now) || stalled
            input = stream
        }
        return stalled
    }
}

/// Over the decks while they wait for an interface. In the middle and
/// large: with no sound, this is the one thing to read.
struct InterfaceLostPlate: View {

    let name: String
    /// An interface is there and being opened.
    var connecting: String? = nil
    var onLeave: () -> Void = {}

    var body: some View {
        VStack(spacing: DubSpacing.md) {
            HStack(spacing: DubSpacing.sm) {
                Circle()
                    .fill(connecting == nil ? DubColor.stateError : DubColor.stateTentative)
                    .frame(width: 10, height: 10)
                Text(connecting.map { "Connecting \($0)…" } ?? "\(name) is gone")
                    .font(.system(size: 22, weight: .semibold))
                    .foregroundStyle(DubColor.textPrimary)
                    .lineLimit(1)
            }
            Text(connecting == nil
                 ? "Check its cable and power. Your decks are kept and carry on from here when it is back."
                 : "Your decks are kept and carry on from here.")
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            Button(action: onLeave) {
                Text("Empty the decks and go to Prep")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textSecondary)
                    .padding(.horizontal, DubSpacing.md)
                    .padding(.vertical, DubSpacing.xs)
                    .background(DubColor.surface3)
                    .clipShape(Capsule())
            }
            .buttonStyle(.plain)
            .help("Go on without an interface, on the Mac's own sound")
        }
        .padding(DubSpacing.lg)
        .frame(width: 420)
        .background(DubColor.surface1)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .stroke(connecting == nil ? DubColor.stateError : DubColor.stateTentative, lineWidth: 1))
        .shadow(color: .black.opacity(0.6), radius: 16, y: 4)
    }
}
