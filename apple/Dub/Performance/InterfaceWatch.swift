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
import IOKit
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

/// Notices that the Mac left a hole in the music large enough to put the
/// interface out of step with it. An SL 3 came out of one on 2026-12-27
/// sounding like a robot in a stairwell, with everything Dub can measure in
/// order, and stayed that way until it was opened again. So Dub does that,
/// once the Mac has breath again: before, the next hole would undo it.
struct SoundHoleWatch {

    /// Sound lost in one go from which the interface is opened again. The
    /// four holes that broke the SL 3 were 65 ms each. A single buffer is
    /// 11 ms, a click nobody should pay for with a second of silence.
    static let limitSecs: Double = 0.05
    /// Nothing lost for this long: the Mac has breath again.
    static let calmSecs: TimeInterval = 1
    /// And this long when the last repair was less than a minute ago. On a
    /// Mac that keeps choking, repairs would be most of what is heard.
    static let calmAfterRepairSecs: TimeInterval = 10

    private var lostSecs: Double?
    private var holeSecs: Double = 0
    private var lastHoleAt: TimeInterval = 0
    private var repairedAt: TimeInterval?
    /// A stream only just opened may stumble without having played anything
    /// yet, and opening it again for that would never end.
    private var settled = false

    /// Only a driver of the old kind needs it. Others get back into step by
    /// themselves, and for them the repair would be the longer silence.
    static func needsRepair(_ holeSecs: Double, oldDriver: Bool) -> Bool {
        oldDriver && holeSecs >= limitSecs
    }

    /// The hole the Mac has just come out of, once; `nil` otherwise.
    /// `now` must not count time asleep (`systemUptime`).
    mutating func hole(_ beat: AudioHeartbeat?, now: TimeInterval) -> Double? {
        guard let beat, let before = lostSecs, beat.lostSecs >= before else {
            streamOpened()
            lostSecs = beat?.lostSecs
            lastHoleAt = now
            return nil
        }
        if beat.lostSecs > before {
            lostSecs = beat.lostSecs
            holeSecs += beat.lostSecs - before
            lastHoleAt = now
            return nil
        }
        let calm = now - lastHoleAt
        guard settled else {
            settled = calm >= Self.calmSecs
            holeSecs = 0
            return nil
        }
        let repairedLately = repairedAt.map { now - $0 < 60 } ?? false
        guard holeSecs > 0, calm >= (repairedLately ? Self.calmAfterRepairSecs : Self.calmSecs)
        else { return nil }
        defer { holeSecs = 0 }
        return holeSecs
    }

    mutating func repairing(now: TimeInterval) { repairedAt = now }

    /// Whatever was lost before is the last stream's.
    mutating func streamOpened() {
        let repaired = repairedAt
        self = SoundHoleWatch()
        repairedAt = repaired
    }
}

/// Between "the Mac goes to sleep" and "it is awake". The interface drops out
/// and comes back several times on the way down, and one opened then plays a
/// second of music into the night (rig, 2026-12-29).
struct SleepWatch {

    /// Awake this long and nobody said so: the word got lost.
    static let limitSecs: TimeInterval = 30

    private var since: TimeInterval?

    /// `now` must not count time asleep (`systemUptime`).
    mutating func fallsAsleep(now: TimeInterval) { since = now }

    mutating func wakes() { since = nil }

    func isFallingAsleep(now: TimeInterval) -> Bool {
        since.map { now - $0 < Self.limitSecs } ?? false
    }
}

/// macOS's word that the Mac goes to sleep, and that it is awake, for as long
/// as this lives.
final class MacSleepListener {

    private var tokens: [NSObjectProtocol] = []

    init(fallsAsleep: @escaping @MainActor () -> Void, wakes: @escaping @MainActor () -> Void) {
        let center = NSWorkspace.shared.notificationCenter
        // The Mac waits for this one to return before it goes on to sleep.
        tokens = [
            center.addObserver(
                forName: NSWorkspace.willSleepNotification, object: nil, queue: .main
            ) { _ in MainActor.assumeIsolated { fallsAsleep() } },
            center.addObserver(
                forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
            ) { _ in MainActor.assumeIsolated { wakes() } },
        ]
    }

    deinit {
        tokens.forEach(NSWorkspace.shared.notificationCenter.removeObserver)
    }
}

/// Audio drivers that run in the kernel, as they all did once. The SL 3 has
/// one, and keeps its own place in the ring it shares with the Mac.
enum OldAudioDriver {

    /// Whether one of them drives the device with this UID, which is the
    /// one the kernel gave it: the driver's class and a number, unless the
    /// driver chose its own.
    static func drives(_ uid: String) -> Bool {
        var engines: io_iterator_t = 0
        guard IOServiceGetMatchingServices(
            kIOMainPortDefault, IOServiceMatching("IOAudioEngine"), &engines
        ) == KERN_SUCCESS else { return false }
        defer { IOObjectRelease(engines) }
        while case let engine = IOIteratorNext(engines), engine != 0 {
            defer { IOObjectRelease(engine) }
            let id = IORegistryEntryCreateCFProperty(
                engine, "IOAudioEngineGlobalUniqueID" as CFString, kCFAllocatorDefault, 0
            )?.takeRetainedValue() as? String
            let kind = IOObjectCopyClass(engine)?.takeRetainedValue() as String?
            if id == uid || kind.map({ uid.hasPrefix($0 + ":") }) == true { return true }
        }
        return false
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
