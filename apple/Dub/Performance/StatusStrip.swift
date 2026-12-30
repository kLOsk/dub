//
//  StatusStrip.swift
//  Dub
//
//  M10.3 thin status strip at the top of the Performance View.
//  M10.4 — fills in two of the M10.3 placeholders:
//      • CLOCK: wall clock (HH:MM, no seconds — see PRD §9.3 for why
//        we don't tick at 1 Hz).
//      • BATTERY: macOS power-source indicator. Warns visually below
//        20 %; **never blocks or pauses playback** (a low-battery
//        modal in a club is a career-ending UX failure).
//
//  Stateless — pure function of `StatusStripState`. The driver
//  (`StatusStripContainer`) refreshes the clock + battery on a
//  timer and re-renders.
//
//  See PRD §9.3 for the design intent (read-only contract). The
//  wordmark is the sole exception — it opens the About sheet.
//

import SwiftUI
import IOKit.ps

struct StatusStripState: Equatable {
    let engineVersion: String
    let sampleRate: UInt32
    let isRunning: Bool
    /// Local wall-clock string, formatted `HH:mm` (24-hour) by the
    /// driver. `nil` if the driver hasn't sampled yet.
    let clockText: String?
    /// Snapshot of the system power source, polled by the driver
    /// at ~1 Hz. `nil` means "unknown" and the strip renders
    /// nothing (rather than a misleading "100 %" or "0 %").
    let power: PowerState?
    /// Transient error / status message surfaced by the model
    /// (load failures, engine start errors). `nil` when nothing
    /// is being surfaced.
    let lastError: String?

    /// M26a manual PREP / PERF mode switch. `nil` hides it (the
    /// shipping default — hardware decides the mode). Non-nil only
    /// when the vinyl-recording toggle is on and a DJ interface is
    /// connected.
    var modeSwitch: ModeSwitchState? = nil

    /// M18 map mode: MAP lit while it is on. Drawn on Performance only
    /// (`showsMap`) — Prep and recording have nothing to map.
    var mapMode: Bool = false

    /// MAP has nothing to map while a side is being recorded.
    var showsMap: Bool = true

    /// The interface the engine is opening in the background, while it
    /// does — a hot-plugged SL3 takes seconds while its driver comes up,
    /// and the strip says so rather than reading IDLE.
    var connecting: String? = nil

    /// macOS is asking whether Dub may use the microphone; the engine
    /// waits on the answer, and the strip says so rather than IDLE.
    var awaitingMicrophone: Bool = false

    /// The interface that went while the decks wait for it
    /// (`InterfaceWatch.swift`): no green lamp over dead audio.
    var interfaceLost: String? = nil

    /// Sample rate formatted as "48.0 kHz" or `nil` if `0` (engine
    /// not running yet).
    var sampleRateText: String? {
        guard sampleRate > 0 else { return nil }
        let khz = Double(sampleRate) / 1000.0
        return String(format: "%.1f kHz", khz)
    }
}

/// M26a — state for the status-strip PREP / PERF segmented switch.
/// Shown only while the vinyl-recording feature is on and a DJ
/// interface is present; it drives `WaveformAppModel.modeOverride`
/// so a DJ can hop into Prep mode to rip a record without
/// unplugging the interface (PRD §3 auto-detect still rules every
/// other case).
struct ModeSwitchState: Equatable {
    /// The surface in effect (highlights the segment).
    let current: StudioSurface
    /// PERF only when a DJ interface is connected.
    var showsPerf: Bool = true
    /// Surfaces that cannot be chosen now, and why — shown on hover.
    var disabled: [StudioSurface: String] = [:]
}

/// Lightweight power-source snapshot. Built from
/// `IOPSCopyPowerSourcesInfo` — see `PowerSourcePoller`.
struct PowerState: Equatable {
    /// True when the laptop is plugged in (AC power).
    let isCharging: Bool
    /// Battery state-of-charge, 0...100. Clamped at the boundaries.
    let percent: Int
    /// True when the battery is below 20 %. Drives the amber tint.
    var isLow: Bool { !isCharging && percent < 20 }

    /// Running unplugged at all.
    ///
    /// A laptop on battery mid-set is a risk whatever the charge —
    /// sleep settings, a thermal throttle, someone's foot on the cable.
    /// The indicator pulses red for that, rather than waiting until 20 %
    /// when it is already too late to do much about it.
    var isUnplugged: Bool { !isCharging }
}

/// Pulses the battery glyph while the machine is on battery.
///
/// Opacity, not colour: a colour blink competes with the deck tints and
/// the state lamps that already mean something on this strip, while a
/// fade reads as "attention" without inventing a fifth semantic colour.
/// Slow — 1.1 s — because this is a standing condition to notice, not an
/// alarm to react to, and a fast blink on a surface someone stares at
/// for four hours is hostile.
///
/// Honours `prefers-reduced-motion` via `accessibilityReduceMotion`: the
/// red tint alone still carries the fact, so the animation is genuinely
/// optional.
private struct UnpluggedPulse: ViewModifier {
    let active: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var dim = false

    func body(content: Content) -> some View {
        content
            .opacity(active && dim && !reduceMotion ? 0.35 : 1.0)
            .animation(
                active && !reduceMotion
                    ? .easeInOut(duration: 1.1).repeatForever(autoreverses: true)
                    : .default,
                value: dim)
            .onAppear { dim = active }
            .onChange(of: active) { now in dim = now }
    }
}

struct StatusStrip: View {

    let state: StatusStripState
    /// Tap target for the gear button → opens Preferences. `nil`
    /// hides the button (used by previews / snapshot tests).
    let openPreferences: (() -> Void)?
    /// Tap target for the wordmark → opens the About sheet. `nil`
    /// hides the affordance (previews / snapshot tests).
    let openAbout: (() -> Void)?
    /// M26a — mode-switch tap target. `nil` renders the switch
    /// inert (previews / snapshot tests).
    var onSelectMode: ((StudioSurface) -> Void)? = nil
    /// M18 — MAP tap target. `nil` renders the button inert.
    var onToggleMap: (() -> Void)? = nil
    /// A crash report waits for an answer; `nil` when there is none.
    var openCrashReport: (() -> Void)? = nil
    /// There is a new version (`UpdateDesk`); `nil` when there is none.
    var openUpdate: (() -> Void)? = nil
    /// An interface Dub does not know has both its records (`InterfaceDesk`).
    var interfaceOffer: InterfaceOfferLine? = nil
    /// The full-screen window dots (`WindowDots`). Only the live strip
    /// shows them: the snapshot suite runs inside a Dub that is itself full
    /// screen, and a picture of the strip must not depend on that.
    var showsWindowDots = false

    var body: some View {
        HStack(spacing: DubSpacing.lg) {
            if showsWindowDots {
                WindowDots()
            }
            wordmark
            Divider()
                .frame(height: 12)
                .overlay(DubColor.divider)
            statusText
            if let err = state.lastError {
                errorBadge(err)
            }
            if let openCrashReport {
                StripChip.crash(open: openCrashReport)
            }
            if let openUpdate {
                StripChip.update(open: openUpdate)
            }
            if let interfaceOffer {
                StripChip.interface(interfaceOffer.name, open: interfaceOffer.open)
            }
            Spacer(minLength: 0)
            if let modeSwitch = state.modeSwitch {
                modeSwitchView(modeSwitch)
            }
            if state.showsMap {
                mapButton
            }
            if let openPreferences {
                gearButton(action: openPreferences)
            }
        }
        .padding(.horizontal, DubSpacing.lg)
        .frame(height: DubLayout.statusStripHeight)
        // Time and battery at the bar's centre, on the window's middle
        // whatever stands left and right — between the two decks, where
        // the DJ looks anyway (Daniel, 2026-11-15).
        .overlay {
            HStack(spacing: DubSpacing.lg) {
                clockView
                batteryView
            }
        }
        .background(DubColor.surface1)
    }

    /// PREP · REC · PERF. Quiet chrome — auto-detect still picks PREP or
    /// PERF from the hardware; the switch is for the rip workflow, and
    /// REC is the only way into it (StudioSurface.swift).
    private func modeSwitchView(_ modeSwitch: ModeSwitchState) -> some View {
        HStack(spacing: 2) {
            modeSegment("PREP", surface: .prep, state: modeSwitch,
                        help: "Track preparation")
            modeSegment("REC", surface: .record, state: modeSwitch,
                        help: "Record a side of vinyl")
            if modeSwitch.showsPerf {
                modeSegment("PERF", surface: .perf, state: modeSwitch,
                            help: "Performance")
            }
        }
        .padding(2)
        .background(DubColor.surface2)
        .clipShape(Capsule())
    }

    private func modeSegment(
        _ label: String, surface: StudioSurface, state: ModeSwitchState, help: String
    ) -> some View {
        let isActive = surface == state.current
        let reason = state.disabled[surface]
        let recording = surface == .record && isActive
        return Button {
            onSelectMode?(surface)
        } label: {
            HStack(spacing: 4) {
                if surface == .record {
                    Circle()
                        .fill(recording ? DubColor.stateError : DubColor.stateError.opacity(0.6))
                        .frame(width: 6, height: 6)
                }
                Text(label)
                    .font(DubFont.caps)
                    .tracking(0.8)
            }
            .foregroundStyle(isActive ? DubColor.textPrimary : DubColor.textTertiary)
            .padding(.horizontal, DubSpacing.sm)
            .padding(.vertical, 2)
            .background(isActive ? DubColor.surface3 : Color.clear)
            .clipShape(Capsule())
            .opacity(reason == nil || isActive ? 1 : 0.4)
        }
        .buttonStyle(.plain)
        .disabled(reason != nil)
        .help(reason ?? help)
    }

    /// Inline error pill — same colour palette as the deck-pane
    /// red-flash so the two surfaces feel related. Truncates long
    /// errors so the strip never wraps.
    private func errorBadge(_ text: String) -> some View {
        HStack(spacing: DubSpacing.xs) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 10))
            Text(text)
                .font(DubFont.caps)
                .tracking(0.6)
                .lineLimit(1)
                .truncationMode(.tail)
        }
        .foregroundStyle(DubColor.stateError)
        .padding(.horizontal, DubSpacing.sm)
        .padding(.vertical, 2)
        .background(DubColor.stateError.opacity(0.15))
        .clipShape(Capsule())
    }

    /// MAP — Serato's mechanism: turn it on, click a control, press the
    /// key. Lit in the control accent while on, the same way an engaged
    /// pad lights, because that is what it is: a mode you are in.
    private var mapButton: some View {
        Button(action: { onToggleMap?() }) {
            Text("MAP")
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(state.mapMode ? DubColor.surface0 : DubColor.textSecondary)
                .padding(.horizontal, DubSpacing.sm)
                .padding(.vertical, 2)
                .background(state.mapMode ? DubColor.controlAccent : Color.clear)
                .clipShape(Capsule())
                .overlay(Capsule().stroke(
                    state.mapMode ? DubColor.controlAccent : DubColor.divider, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .help(state.mapMode
              ? "Map mode is on — click a control, then press its key, or a button or knob on a MIDI controller. Click MAP or press Escape to leave."
              : "Map mode: click a control, then press the key you want it on, or a button or knob on a MIDI controller")
        .accessibilityLabel(state.mapMode ? "Leave map mode" : "Map mode")
    }

    private func gearButton(action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: "gearshape")
                .font(.system(size: 13, weight: .medium))
        }
        .buttonStyle(.borderless)
        .help("Preferences (⌘,)")
        .foregroundStyle(DubColor.textSecondary)
    }

    @ViewBuilder
    private var wordmark: some View {
        if let openAbout {
            Button(action: openAbout) {
                Text("DUB")
                    .font(DubFont.display)
                    .tracking(1.5)
                    .foregroundStyle(DubColor.textPrimary)
            }
            .buttonStyle(.plain)
            .help("About Dub")
        } else {
            Text("DUB")
                .font(DubFont.display)
                .tracking(1.5)
                .foregroundStyle(DubColor.textPrimary)
        }
    }

    @ViewBuilder
    private var statusText: some View {
        if state.awaitingMicrophone, !state.isRunning {
            HStack(spacing: DubSpacing.sm) {
                Circle()
                    .fill(DubColor.stateTentative)
                    .frame(width: 6, height: 6)
                Text("WAITING FOR MICROPHONE ACCESS")
                    .font(DubFont.caps)
                    .tracking(0.6)
                    .foregroundStyle(DubColor.textSecondary)
            }
        } else if let device = state.connecting {
            HStack(spacing: DubSpacing.sm) {
                Circle()
                    .fill(DubColor.stateTentative)
                    .frame(width: 6, height: 6)
                Text("CONNECTING \(device.uppercased())…")
                    .font(DubFont.caps)
                    .tracking(0.6)
                    .foregroundStyle(DubColor.textSecondary)
            }
        } else if let device = state.interfaceLost {
            HStack(spacing: DubSpacing.sm) {
                Circle()
                    .fill(DubColor.stateError)
                    .frame(width: 6, height: 6)
                Text("\(device.uppercased()) IS GONE")
                    .font(DubFont.caps)
                    .tracking(0.6)
                    .foregroundStyle(DubColor.stateError)
            }
        } else if state.isRunning {
            HStack(spacing: DubSpacing.sm) {
                Circle()
                    .fill(DubColor.stateLocked)
                    .frame(width: 6, height: 6)
                if let sr = state.sampleRateText {
                    Text(sr)
                        .font(DubFont.caps)
                        .tracking(0.6)
                        .foregroundStyle(DubColor.textSecondary)
                }
            }
        } else {
            HStack(spacing: DubSpacing.sm) {
                Circle()
                    .fill(DubColor.textPlaceholder)
                    .frame(width: 6, height: 6)
                Text("IDLE · ⌘, TO CONFIGURE")
                    .font(DubFont.caps)
                    .tracking(0.6)
                    .foregroundStyle(DubColor.textTertiary)
            }
        }
    }

    /// Wall-clock readout. Renders the cached string from the
    /// driver verbatim; no formatting decisions here so the
    /// view stays a pure function.
    @ViewBuilder
    private var clockView: some View {
        if let text = state.clockText {
            Text(text)
                .font(DubFont.caps)
                .tracking(0.8)
                .foregroundStyle(DubColor.textSecondary)
                .monospacedDigit()
        }
    }

    /// Battery readout. Plugged-in: dim power-plug glyph + percent.
    /// On battery: dim "🔋 NN %"; below 20 %, amber (PRD §9.3 —
    /// warns only, never blocks playback).
    @ViewBuilder
    private var batteryView: some View {
        if let power = state.power {
            HStack(spacing: DubSpacing.xs) {
                Image(systemName: batteryGlyph(for: power))
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(batteryTint(for: power))
                    .modifier(UnpluggedPulse(active: power.isUnplugged))
                Text("\(power.percent)%")
                    .font(DubFont.caps)
                    .tracking(0.6)
                    .foregroundStyle(batteryTint(for: power))
                    .monospacedDigit()
            }
        }
    }

    private func batteryGlyph(for power: PowerState) -> String {
        if power.isCharging {
            return "bolt.fill"
        }
        switch power.percent {
        case ...20:  return "battery.25"
        case ...50:  return "battery.50"
        case ...85:  return "battery.75"
        default:     return "battery.100"
        }
    }

    private func batteryTint(for power: PowerState) -> Color {
        if power.isUnplugged {
            // Red for "no mains", amber-on-red is not a distinction
            // worth drawing at this size — the pulse carries the
            // urgency, the colour carries the fact.
            return DubColor.stateError
        }
        return DubColor.textSecondary
    }
}

// MARK: - Live driver

/// Wraps a `StatusStrip` and keeps its `clockText` + `power` state
/// refreshed on a 1 Hz timer. Pulled out as a separate view so the
/// stateless `StatusStrip` stays trivially previewable + snapshot-
/// testable in M18.
struct StatusStripContainer: View {

    let engineVersion: String
    let sampleRate: UInt32
    let isRunning: Bool
    let lastError: String?
    /// M26a — see `ModeSwitchState`; `nil` hides the switch.
    var modeSwitch: ModeSwitchState? = nil
    var onSelectMode: ((StudioSurface) -> Void)? = nil
    var mapMode: Bool = false
    var onToggleMap: (() -> Void)? = nil
    var connecting: String? = nil
    var awaitingMicrophone: Bool = false
    var interfaceLost: String? = nil
    var showsMap: Bool = true
    var openCrashReport: (() -> Void)? = nil
    var openUpdate: (() -> Void)? = nil
    var interfaceOffer: InterfaceOfferLine? = nil
    let openPreferences: () -> Void
    let openAbout: () -> Void

    @State private var clockText: String? = nil
    @State private var power: PowerState? = nil

    /// 1 Hz refresh covers both wall clock (display granularity is
    /// HH:mm, but a 60 s timer would let the minute hand lag by up
    /// to a minute at startup) and battery (drift at this cadence is
    /// imperceptible). `Timer.publish` runs on the main run-loop so
    /// updates land on the main actor.
    @State private var tick =
        Timer.publish(every: 1.0, on: .main, in: .common).autoconnect()

    var body: some View {
        StatusStrip(
            state: StatusStripState(
                engineVersion: engineVersion,
                sampleRate: sampleRate,
                isRunning: isRunning,
                clockText: clockText,
                power: power,
                lastError: lastError,
                modeSwitch: modeSwitch,
                mapMode: mapMode,
                showsMap: showsMap,
                connecting: connecting,
                awaitingMicrophone: awaitingMicrophone,
                interfaceLost: interfaceLost),
            openPreferences: openPreferences,
            openAbout: openAbout,
            onSelectMode: onSelectMode,
            onToggleMap: onToggleMap,
            openCrashReport: openCrashReport,
            openUpdate: openUpdate,
            interfaceOffer: interfaceOffer,
            showsWindowDots: true)
            .onAppear(perform: refresh)
            .onReceive(tick) { _ in refresh() }
    }

    private func refresh() {
        clockText = Self.clockFormatter.string(from: Date())
        power = PowerSourcePoller.snapshot()
    }

    /// 24-hour HH:mm — see PRD §9.3 (configurable to 12-hour in
    /// Preferences as a v1.x polish; not in M10.4 scope).
    private static let clockFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "HH:mm"
        return f
    }()
}

// MARK: - Power-source poller

/// Reads the macOS power-source list through `IOPSCopyPowerSourcesInfo`
/// and reduces it to a `PowerState`. Returns `nil` on Macs without a
/// battery (Mac mini, Studio, Pro) so the strip simply hides the
/// indicator rather than rendering misleading "100 % charged" for a
/// desktop on AC.
enum PowerSourcePoller {

    static func snapshot() -> PowerState? {
        guard let blob = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let sources = IOPSCopyPowerSourcesList(blob)?.takeRetainedValue() as? [CFTypeRef]
        else {
            return nil
        }
        for source in sources {
            guard let desc = IOPSGetPowerSourceDescription(blob, source)?
                    .takeUnretainedValue() as? [String: Any] else { continue }
            // Filter to internal battery only — UPS power sources
            // share the same API but report semantics we don't
            // care about for the laptop-on-stage scenario.
            let type = desc[kIOPSTypeKey] as? String
            guard type == kIOPSInternalBatteryType else { continue }

            guard let current = desc[kIOPSCurrentCapacityKey] as? Int,
                  let capacity = desc[kIOPSMaxCapacityKey] as? Int,
                  capacity > 0
            else {
                continue
            }
            let raw = Int((Double(current) / Double(capacity)) * 100.0)
            let pct = Swift.max(Swift.min(raw, 100), 0)
            let powerSourceState = desc[kIOPSPowerSourceStateKey] as? String
            let isCharging =
                (powerSourceState == kIOPSACPowerValue)
                || ((desc[kIOPSIsChargingKey] as? Bool) == true)
            return PowerState(isCharging: isCharging, percent: pct)
        }
        return nil
    }
}

#Preview("idle") {
    StatusStrip(
        state: StatusStripState(
            engineVersion: "0.0.1", sampleRate: 0, isRunning: false,
            clockText: "21:47",
            power: PowerState(isCharging: false, percent: 87),
            lastError: nil),
        openPreferences: nil,
        openAbout: nil)
        .frame(width: 1440)
}

#Preview("running 48 kHz, low battery") {
    StatusStrip(
        state: StatusStripState(
            engineVersion: "0.0.1", sampleRate: 48000, isRunning: true,
            clockText: "23:12",
            power: PowerState(isCharging: false, percent: 14),
            lastError: nil),
        openPreferences: nil,
        openAbout: nil)
        .frame(width: 1440)
}

#Preview("running 48 kHz, error surfaced") {
    StatusStrip(
        state: StatusStripState(
            engineVersion: "0.0.1", sampleRate: 48000, isRunning: true,
            clockText: "23:12",
            power: PowerState(isCharging: true, percent: 100),
            lastError: "Couldn't decode that track."),
        openPreferences: {},
        openAbout: nil)
        .frame(width: 1440)
}
