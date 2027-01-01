//
//  WaveformAppModelRip.swift
//  Dub
//
//  M26a — vinyl-rip lifecycle on `WaveformAppModel` (increment A:
//  manual splits, no auto gap detection, no recognition).
//
//  Flow: Prep mode + "Vinyl recording" toggle + a DJ interface →
//  RIP VINYL starts a Thru engine wired with the deck-0 record tap
//  (`startThruForRip`), creates a `DubRipSession`, and records the
//  side to a spill WAV. STOP tears the Thru engine down, returns to
//  the plain Prep output engine, and loads the spill onto deck A for
//  audition + manual split placement. Encode & Import spawns the
//  Rust commit worker (per-segment FLAC/tag/import) and the UI polls
//  it to done.
//
//  Debug builds only: told to play on Prep (`debugRig`), Dub does
//  without a DJ interface for this too —
//  recording falls back to the built-in soundcard (a mono microphone records duplicated to both
//  channels), so the whole rip flow can be dogfooded on a bare
//  MacBook. Release keeps recording DJ-interface-only (PRD §5.2.7).
//
//  Stored properties live in `MainView.swift` (extensions can't add
//  storage); everything here runs on the main actor.
//

import Foundation
import SwiftUI

import DubCore

/// Everything `startThruForRip` needs, resolved up front so the
/// interface and dev-fallback paths share one open/create/start
/// sequence.
struct RipCaptureRoute {
    let deviceName: String
    let channels: [UInt32]
    let outputUid: String?
}

/// UI-facing rip lifecycle phase. Coarser than the FFI's `RipPhase`
/// (armed/recording collapse into `.capture`; `stopped` becomes
/// `.review` once the spill is loaded for audition). `.failed`
/// covers both a capture failure and a failed commit — `ripStatus.
/// error` says which, and `ripSegments.isEmpty` distinguishes
/// "nothing recorded" from "retry the encode".
enum RipUiPhase: Equatable {
    case none
    case capture
    case review
    case encoding
    case done
    case failed
}

/// Value snapshot of `DubRipSession.status()` for the chrome, polled at
/// 10 Hz while a session exists. Pure value type so the rip views stay
/// snapshot-testable without FFI calls.
struct RipUiStatus: Equatable {
    var phase: RipPhase
    var stopReason: RipStopReason
    var elapsedSecs: Double
    /// Peak-hold with a 20 dB/s fall — the meter's marker.
    var levelPeak: Float
    /// Smoothed RMS — the meter's bar.
    var levelRms: Float
    /// Seconds since the take last hit full scale, `nil` if never.
    var clippedSecsAgo: Double?
    /// Where sound went missing because the Mac did not keep up.
    var dropoutSecs: [Double]
    var error: String?
    /// Where the side begins and ends inside the capture. Carried on
    /// the polled snapshot — and therefore in the `Equatable` the poll
    /// diffs — so moving a trim repaints the review overlay.
    var sideStartSecs: Double
    var sideEndSecs: Double

    init(_ status: RipSessionStatus) {
        phase = status.phase
        stopReason = status.stopReason
        elapsedSecs = status.elapsedSecs
        levelPeak = status.levelPeak
        levelRms = status.levelRms
        clippedSecsAgo = status.clippedSecsAgo
        dropoutSecs = status.dropoutSecs
        error = status.error
        sideStartSecs = status.sideStartSecs
        sideEndSecs = status.sideEndSecs
    }

    /// Nothing has happened since `other` but time going by and the level
    /// moving.
    func sameButForTheClock(as other: RipUiStatus) -> Bool {
        var then = other
        then.elapsedSecs = elapsedSecs
        then.levelPeak = levelPeak
        then.levelRms = levelRms
        then.clippedSecsAgo = clippedSecsAgo
        return self == then
    }
}

/// A side left in review: the session as it was, and what Identify had
/// found for it, so going back finds everything where it was.
struct RipParked {
    let session: DubRipSession
    let recognition: RipRecognitionUi?
}

extension WaveformAppModel {

    /// Hard recording cap passed to every session: 40 min — beyond
    /// any vinyl side; a forgotten needle in the runout groove must
    /// not fill the disk (see `RipSessionConfig`).
    private static var ripMaxDurationSecs: Double { 2400 }

    private static var ripPollIntervalSecs: TimeInterval { 1.0 / 10.0 }

    /// Whether the RIP VINYL affordance is available right now:
    /// Prep mode, feature toggle on, and a DJ interface present —
    /// or, in Debug builds, Prep chosen by hand. Deliberately
    /// cheap: SwiftUI evaluates this on every body pass (the deck
    /// poll invalidates at up to 30 Hz), so the actual HAL input
    /// enumeration is deferred to the record click
    /// (`ripCaptureRoute`), which surfaces an error if no input
    /// exists after all.
    var canStartRipCapture: Bool {
        engineMode == .prep
            && vinylRecordingEnabled
            && ripSession == nil
            && (recordingDevice != nil || ripDevOverrideEngaged)
    }

    /// Debug builds: told to play on Prep, which also unlocks recording
    /// from the built-in soundcard. Always false in Release.
    var ripDevOverrideEngaged: Bool {
        #if DEBUG
        return debugRig == .prep
        #else
        return false
        #endif
    }

    /// Debug-only built-in-soundcard fallback. While
    /// `ripDevOverrideEngaged`, recording may use any raw HAL input: the system-default input first (the
    /// built-in microphone on a bare MacBook), else the first one
    /// reported. Uses `listRawInputDevices` because the classified
    /// list deliberately hides everything that isn't DJ-grade.
    /// Release builds always return `nil` — production recording
    /// stays DJ-interface-only (PRD §5.2.7).
    var ripDevInputFallback: RawInputDevice? {
        guard ripDevOverrideEngaged, recordingDevice == nil else { return nil }
        let inputs = engine.listRawInputDevices().filter { $0.channels >= 1 }
        return inputs.first(where: { $0.isDefault }) ?? inputs.first
    }

    /// Resolved capture route: which device to open, which input
    /// pair to record, where the master goes. DJ interface → deck
    /// A's registry pair + master back through the interface. Dev
    /// fallback → plain first pair (a mono microphone duplicates its
    /// channel to both slots) + the dev-pinned or default output.
    private func ripCaptureRoute() -> RipCaptureRoute? {
        if let device = recordingDevice {
            return RipCaptureRoute(
                deviceName: device.name,
                channels: engine.performanceRoutingFor(deviceName: device.name).deckAInput,
                outputUid: device.uid)
        }
        if let raw = ripDevInputFallback {
            return RipCaptureRoute(
                deviceName: raw.name,
                channels: raw.channels >= 2 ? [1, 2] : [1, 1],
                outputUid: selectedOutputDevice?.uid)
        }
        return nil
    }

    // MARK: Lifecycle

    /// RIP VINYL. Requests mic permission (same Serato-style gate as
    /// Performance mode), swaps the Prep output engine for a Thru
    /// engine with the deck-0 record tap wired, arms + starts a rip
    /// session, and flips the UI into `.capture`.
    func startRipCapture() {
        // A second press while the interface is still opening would stop
        // the first open from the main thread and wait it out.
        guard canStartRipCapture, !engineStarts.inFlight else { return }
        guard let route = ripCaptureRoute() else {
            surfaceError(
                ripDevOverrideEngaged
                    ? "No input device found — the Mac reports no usable audio input."
                    : "No DJ interface detected — connect one to record vinyl.")
            return
        }
        ensureInputPermission { [weak self] granted in
            guard let self else { return }
            guard granted else {
                self.surfaceError(
                    "Microphone access is required to record vinyl. "
                        + "Enable Dub under System Settings > Privacy & Security > Microphone.")
                return
            }
            self.openRipCapture(route: route)
        }
    }

    /// Open the Thru-for-rip engine on the resolved route, then
    /// create + start the session. Any failure falls back to the
    /// plain Prep engine so the DJ is never left silent.
    ///
    /// The open waits on the interface's driver, so it runs on
    /// `deviceQueue` like the Performance start: on the main thread it
    /// held the app for 232 ms in `AudioDeviceStart` (rig run,
    /// 2026-11-27). A stop or another start overtaking it wins.
    private func openRipCapture(route: RipCaptureRoute) {
        stop()
        ripRoute = route
        startOnDeviceQueue(device: route.deviceName, { engine in
            try engine.startThruForRip(
                deviceName: route.deviceName,
                channels: route.channels,
                outputDeviceUid: route.outputUid)
        }, commit: { [weak self] opened in
            self?.commitRipCapture(opened)
        })
    }

    private func commitRipCapture(_ opened: Result<Void, Error>) {
        do {
            try opened.get()
            ripHoleWatch = SoundHoleWatch()
            markEngineStartedForRipCapture()
            let session = try engine.createRipSession(
                deckIdx: 0,
                config: RipSessionConfig(
                    destDir: nil,
                    maxDurationSecs: Self.ripMaxDurationSecs,
                    autoStart: true,
                    autoStop: true))
            // M26b: RIP VINYL arms; the needle starts it. The worker
            // keeps a 1 s pre-roll while armed, so the drop lands on
            // the spill rather than being clipped off the front — and
            // the side ends itself in the run-out groove.
            ripSession = session
            ripParked = nil
            ripLastGeneration = session.generation()
            ripSplits = []
            ripSegments = []
            ripJobs = nil
            let status = RipUiStatus(session.status())
            ripStatus = status
            ripLive.status = status
            ripPhase = .capture
            refreshRecoverableRips()
            startRipPolling()
        } catch {
            surfaceError("Vinyl recording failed to start: \(Self.describeRip(error))")
            clearRipState()
            stop()
            startPrep()
        }
    }

    /// STOP. Asks the capture worker to finish the spill; the poll
    /// observes the `stopped` phase and runs the review transition
    /// (same path the max-duration cap and an input loss take).
    func stopRip() {
        guard let session = ripSession else { return }
        do {
            try session.stop()
        } catch {
            surfaceError("Couldn't stop the recording: \(Self.describeRip(error))")
        }
    }

    /// Encode & Import (also Retry — the FFI call is idempotent over
    /// already-imported segments). Pauses any audition playback and
    /// hands the session to the commit worker; the poll drives
    /// `.encoding` → `.done` / `.failed`.
    func confirmRip() {
        guard let session = ripSession else { return }
        guard ripPhase == .review || ripPhase == .failed else { return }
        ripAuditionTask?.cancel()
        if deckA.isPlaying { pause(side: .a) }
        do {
            try session.confirmEncodeAndImport(library: library)
            ripJobs = session.jobProgress()
            ripPhase = .encoding
        } catch {
            surfaceError("Encode failed to start: \(Self.describeRip(error))")
        }
    }

    /// Cancel / Discard. The destructive confirm lives in the views
    /// (two-step armed button) — by the time this runs the operator
    /// has confirmed. Cancels the session (which removes the session
    /// directory), unloads the spill if deck A is auditioning it
    /// (via a clean Prep restart), and returns to normal Prep.
    func cancelRip() {
        guard let session = ripSession else { return }
        ripAuditionTask?.cancel()
        let wasCapturing = ripPhase == .capture
        let deckHoldsSpill = deckA.sourceURL?.path
            .hasPrefix(session.sessionDir()) ?? false
        do {
            try session.cancel()
        } catch {
            surfaceError("Couldn't discard the recording: \(Self.describeRip(error))")
        }
        clearRipState()
        if wasCapturing || deckHoldsSpill {
            stop()
            startPrep()
        }
    }

    /// Close a finished (`.done`) or failed rip. Used by the bar's Done
    /// and the done-state auto-clear. Deck A lets go of the side, as it
    /// does on Discard and on leaving for Prep: after an import it held
    /// `side.raw`, a file the commit had just replaced with `side.flac`
    /// (rig, 2026-11-27).
    func dismissRip() {
        guard let session = ripSession else {
            clearRipState()
            return
        }
        if ripPhase == .failed {
            // A failed session holds no imported data worth keeping;
            // cancelling removes the session dir.
            try? session.cancel()
        }
        let deckHoldsSide = deckA.sourceURL?.path.hasPrefix(session.sessionDir()) ?? false
        clearRipState()
        if deckHoldsSide {
            stop()
            startPrep()
        }
    }

    // MARK: PREP · REC · PERF

    var studioSurface: StudioSurface {
        StudioSurfaceRules.current(ripPhase: ripPhase, engineMode: engineMode)
    }

    /// Recording is live but waiting for the needle — nothing captured.
    var ripArmed: Bool { ripPhase == .capture && ripStatus?.phase == .armed }

    /// Vinyl recording is on and there is an input to record from,
    /// whichever surface the app is on now.
    var canRecordVinyl: Bool {
        vinylRecordingEnabled && (recordingDevice != nil || ripDevOverrideEngaged)
    }

    var surfaceDisabled: [StudioSurface: String] {
        StudioSurfaceRules.disabled(
            ripPhase: ripPhase, armed: ripArmed, canRecord: canRecordVinyl,
            parked: ripParked != nil || !ripRecoverable.isEmpty)
    }

    /// The status strip's surface switch. Each move says what it does to
    /// a recording in flight — see `StudioSurfaceRules.leave`.
    func selectSurface(_ target: StudioSurface) {
        guard target != studioSurface, surfaceDisabled[target] == nil else { return }
        switch target {
        case .prep:
            if ripPhase != .none { leaveRecording() }
            if engineMode != .prep { setModeOverride(.prep) }
        case .record:
            if engineMode != .prep { setModeOverride(.prep) }
            guard !returnToParkedRip() else { return }
            // Without an interface a side from before is all there is to do.
            if canRecordVinyl || !returnToUnfinishedRip() { startRipCapture() }
        case .perf:
            setModeOverride(.timecode)
        }
    }

    private func leaveRecording() {
        switch StudioSurfaceRules.leave(
            ripPhase: ripPhase, armed: ripArmed, hasSegments: !ripSegments.isEmpty)
        {
        case .cancel: cancelRip()
        case .park: parkRip()
        case .dismiss: dismissRip()
        case .refuse: break
        }
    }

    /// Close the review and keep the take: it stays on disk, deck A lets go
    /// of the spill, and REC goes back to it.
    func parkRip() {
        guard let session = ripSession else { return }
        ripAuditionTask?.cancel()
        let deckHoldsSpill = deckA.sourceURL?.path.hasPrefix(session.sessionDir()) ?? false
        // A re-split is an imported rip: leaving it leaves it as it was, and
        // Real Records opens it again.
        if !ripIsResplit {
            ripParked = RipParked(session: session, recognition: ripRecognition)
        }
        clearRipState()
        ripRecognition = nil
        if deckHoldsSpill {
            stop()
            startPrep()
        } else {
            refreshRecoverableRips()
        }
    }

    /// REC after PREP: the side that was being reviewed, not an empty
    /// recording in its place, which looked as if the side were gone
    /// (Daniel, 2026-12-31). `false` when there is none.
    func returnToParkedRip() -> Bool {
        guard ripSession == nil, let parked = ripParked else { return false }
        let dir = parked.session.sessionDir()
        guard FileManager.default.fileExists(atPath: Self.ripSideAudioURL(sessionDir: dir).path) else {
            ripParked = nil
            return false
        }
        openReview(parked.session)
        ripRecognition = parked.recognition
        return true
    }

    /// Keep this side for later and record the next: a stack of records
    /// goes through the turntable first and gets its names afterwards.
    func recordNextSide() {
        guard ripPhase == .review, !ripIsResplit, canRecordVinyl else { return }
        parkRip()
        startRipCapture()
    }

    private func clearRipState() {
        stopRipPolling()
        ripDoneClearTask?.cancel()
        ripDoneClearTask = nil
        ripAuditionTask?.cancel()
        ripAuditionTask = nil
        ripSession = nil
        ripRoute = nil
        ripStatus = nil
        ripSplits = []
        ripSegments = []
        ripJobs = nil
        ripLastGeneration = 0
        ripPhase = .none
        ripIsResplit = false
    }

    // MARK: Poll

    func startRipPolling() {
        stopRipPolling()
        let timer = Timer.scheduledTimer(
            withTimeInterval: Self.ripPollIntervalSecs, repeats: true
        ) { [weak self] _ in
            // Scheduled on the main runloop below — same
            // `assumeIsolated` contract as the deck poll.
            MainActor.assumeIsolated {
                self?.ripPollTick()
            }
        }
        timer.tolerance = Self.ripPollIntervalSecs * 0.25
        RunLoop.main.add(timer, forMode: .common)
        ripPollTimer = timer
    }

    func stopRipPolling() {
        ripPollTimer?.invalidate()
        ripPollTimer = nil
    }

    private func ripPollTick() {
        guard let session = ripSession else {
            stopRipPolling()
            return
        }
        let status = session.status()
        let ui = RipUiStatus(status)
        if ripPhase == .capture {
            ripLive.status = ui
            if ripStatus?.sameButForTheClock(as: ui) != true { ripStatus = ui }
            watchRipSound()
        } else if ripStatus != ui {
            ripStatus = ui
        }

        // M26c: only poll while a pass is live, so an untouched review
        // panel makes no extra FFI calls at 10 Hz.
        if ripRecognition?.running == true {
            let recognized = session.recognitionStatus()
            let next = RipRecognitionUi(recognized, total: ripSegments.count)
            if ripRecognition != next { ripRecognition = next }
        }

        let playing = ripPlayingSegmentIndex()
        if ripPlayingSegment != playing { ripPlayingSegment = playing }

        let gen = session.generation()
        if gen != ripLastGeneration {
            ripLastGeneration = gen
            ripSplits = session.splitMarkers()
            ripSegments = session.segments()
        }

        switch status.phase {
        case .idle, .armed:
            break
        case .recording:
            if ripPhase != .capture { ripPhase = .capture }
        case .stopped:
            // Covers manual stop, the max-duration cap, input loss
            // (interface unplug / mode switch), and the M26b run-out
            // auto-stop — the spill up to the stop is intact in all
            // of them.
            // Not while the interface is being opened again: closing it
            // would hold the app until that is through.
            if ripPhase == .capture, !engineStarts.inFlight {
                if status.recordedFrames == 0 {
                    // Cancelled while armed: the needle never landed,
                    // so there is nothing to review. Discarding beats
                    // dropping the operator into an empty review
                    // screen with a zero-length side.
                    cancelRip()
                } else {
                    finishCaptureIntoReview(session: session)
                }
            }
        case .encoding:
            ripJobs = session.jobProgress()
            if ripPhase != .encoding { ripPhase = .encoding }
        case .done:
            ripJobs = session.jobProgress()
            if ripPhase != .done { ripCompleted() }
        case .failed:
            ripJobs = session.jobProgress()
            if ripPhase != .failed { handleRipFailure() }
        }
    }

    /// Twice a second: did the Mac leave a hole in the sound that an
    /// interface with an old driver does not get over by itself
    /// (`SoundHoleWatch`)? Opening it again costs the side about two
    /// seconds, in the track that has to be recorded again anyway, and
    /// everything after it is heard right.
    private func watchRipSound() {
        guard let route = ripRoute, !engineStarts.inFlight else { return }
        let now = ProcessInfo.processInfo.systemUptime
        guard now - ripWatchedAt >= 0.5 else { return }
        ripWatchedAt = now
        guard let hole = ripHoleWatch.hole(engine.audioHeartbeat(), now: now) else { return }
        let oldDriver = OldAudioDriver.drives(route.outputUid ?? "")
        dubLog.error("the Mac was too busy for \(hole * 1_000, format: .fixed(precision: 0), privacy: .public) ms of the recording; old driver \(oldDriver, privacy: .public)")
        guard SoundHoleWatch.needsRepair(hole, oldDriver: oldDriver) else { return }
        ripHoleWatch.repairing(now: now)
        startOnDeviceQueue(device: route.deviceName, { engine in
            try engine.reconnectRip(
                deviceName: route.deviceName,
                channels: route.channels,
                outputDeviceUid: route.outputUid)
        }, commit: { [weak self] result in
            self?.commitRipReconnect(result, device: route.deviceName)
        })
    }

    private func commitRipReconnect(_ result: Result<Void, Error>, device: String) {
        ripHoleWatch.streamOpened()
        switch result {
        case .success:
            dubLog.notice("interface back for the recording: \(device, privacy: .public)")
        case .failure(let error):
            // Nothing more can be recorded. What is on disk becomes the
            // side, by the way a lost interface takes.
            try? ripSession?.stop()
            surfaceError(
                "The recording stopped: \(device) did not come back (\(error.localizedDescription)). "
                    + "Everything up to there is kept.")
        }
    }

    /// Capture finished → tear down the Thru engine, restart the
    /// plain Prep output engine, and load the spill WAV onto deck A
    /// for audition + split placement.
    private func finishCaptureIntoReview(session: DubRipSession) {
        stop()
        startPrep()
        ripPhase = .review
        ripSplits = session.splitMarkers()
        ripSegments = session.segments()
        ripLastGeneration = session.generation()
        let spill = URL(fileURLWithPath: session.sessionDir())
            .appendingPathComponent("side.raw.wav")
        Task { @MainActor [weak self] in
            _ = await self?.loadTrack(side: .a, url: spill, ripOwned: true)
        }
    }

    private func ripCompleted() {
        ripPhase = .done
        // Surface the imported tracks in the browser: the track-count
        // bump triggers LibraryView's listing refetch, and the
        // analysis generation covers rows that were already listed.
        refreshLibraryStats()
        refreshMissingTrackCount()
        libraryModel.analysisGeneration &+= 1
        // Auto-clear the confirmation after a beat; dismiss also works.
        ripDoneClearTask?.cancel()
        ripDoneClearTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 4_000_000_000)
            // Closing lets go of deck A, so never while the side is
            // sounding: the confirmation stays up until it stops, or
            // until Done.
            while !Task.isCancelled, self?.ripPhase == .done, self?.deckA.isPlaying == true {
                try? await Task.sleep(nanoseconds: 500_000_000)
            }
            guard let self, !Task.isCancelled else { return }
            if self.ripPhase == .done { self.dismissRip() }
        }
    }

    /// A capture failure leaves the Thru engine potentially dead;
    /// fall back to the Prep output engine so the DJ isn't stranded
    /// silent. An encode failure keeps the review data (segments +
    /// spill on deck A) so Retry can re-run the commit.
    private func handleRipFailure() {
        let failedDuringCapture = ripPhase == .capture
        ripPhase = .failed
        if failedDuringCapture {
            stop()
            startPrep()
        }
    }

    // MARK: Split edits (review phase)

    /// Add a split at `secs`. Returns `false` when the FFI rejects
    /// the boundary (out of range / segment under the 5 s minimum /
    /// duplicate) so the overlay can flash.
    @discardableResult
    func addRipSplit(atSecs secs: Double) -> Bool {
        guard let session = ripSession else { return false }
        do {
            _ = try session.addSplit(secs: secs)
            refreshRipSplits(session)
            return true
        } catch {
            return false
        }
    }

    /// Add a split at deck A's current playhead (review-panel header
    /// button). Flashes the status strip on rejection since the
    /// button has no band to flash.
    func addRipSplitAtPlayhead() {
        let secs = engine.positionSnapshot(deckIdx: 0).elapsedSecs
        if !addRipSplit(atSecs: secs) {
            surfaceError("Can't split there — segments need at least 5 seconds.")
        }
    }

    // MARK: Recovery (M26b)

    /// Look for unfinished rips. Called on Prep entry, for REC to be
    /// there without an interface, and when a recording arms: the spill
    /// outlives a crash by design, and commit deletes it only once
    /// every segment imported, so anything still holding one is work
    /// the operator never got to finish.
    func refreshRecoverableRips() {
        guard vinylRecordingEnabled, ripSession == nil || ripArmed else {
            ripRecoverable = []
            return
        }
        let armed = ripSession?.sessionDir()
        ripRecoverable = engine.listRecoverableRipSessions(ripsDir: nil)
            .filter { $0.sessionDir != armed }
    }

    /// The one REC offers: the latest.
    var ripUnfinished: RipUnfinished? {
        ripRecoverable.first.map {
            RipUnfinished(
                recordedSecs: $0.recordedSecs, wasInterrupted: $0.wasInterrupted,
                others: ripRecoverable.count - 1)
        }
    }

    /// Into the review of the latest unfinished side, out of a recording
    /// that still waits for its needle. `false` when there is none.
    func returnToUnfinishedRip() -> Bool {
        guard ripSession == nil || ripArmed, let latest = ripRecoverable.first else { return false }
        if ripArmed { cancelRip() }
        resumeRip(latest)
        return ripSession != nil
    }

    /// Reopen an unfinished rip straight into review. No engine, no
    /// record tap, no Thru session — nothing more will be recorded
    /// into it, so this works from plain Prep.
    func resumeRip(_ recoverable: RipRecoverable) {
        guard ripSession == nil else { return }
        if ripParked?.session.sessionDir() == recoverable.sessionDir, returnToParkedRip() { return }
        do {
            openReview(try engine.resumeRipSession(sessionDir: recoverable.sessionDir))
        } catch {
            surfaceError("Couldn't reopen that rip: \(Self.describeRip(error))")
            ripRecoverable = []
        }
    }

    /// Put a recorded side into review: its plan in the panel, its sound on
    /// deck A as after a live capture.
    private func openReview(_ session: DubRipSession) {
        ripSession = session
        ripParked = nil
        ripLastGeneration = session.generation()
        ripSplits = session.splitMarkers()
        ripSegments = session.segments()
        ripJobs = nil
        ripStatus = RipUiStatus(session.status())
        ripPhase = .review
        ripRecoverable = []
        startRipPolling()
        let side = Self.ripSideAudioURL(sessionDir: session.sessionDir())
        Task { @MainActor [weak self] in
            _ = await self?.loadTrack(side: .a, url: side, ripOwned: true)
        }
    }

    /// Reopen a committed rip for a fresh split (M26b, R-44).
    ///
    /// Near-identical to `resumeRip`, with one difference that matters:
    /// the audition file is the **archive**, not the spill. Commit
    /// deletes the spill once every segment has imported, so a
    /// committed session has only `side.flac` — which is the whole
    /// capture, lead-in and run-out included, so a re-split can reach
    /// back past the previous split's trims.
    func resplitRip(sessionDir: String) {
        guard ripSession == nil, engineMode == .prep else { return }
        do {
            let session = try engine.resplitRipSession(sessionDir: sessionDir)
            ripIsResplit = true
            openReview(session)
        } catch {
            surfaceError("Couldn't reopen that rip: \(Self.describeRip(error))")
        }
    }

    /// The side's audio for auditioning: the spill while it still
    /// exists, else the archive. One rule, used by every path that
    /// puts a rip on deck A — a committed session has no spill, and a
    /// live one has no archive until commit writes it.
    static func ripSideAudioURL(sessionDir: String) -> URL {
        let dir = URL(fileURLWithPath: sessionDir)
        let spill = dir.appendingPathComponent("side.raw.wav")
        if FileManager.default.fileExists(atPath: spill.path) { return spill }
        return dir.appendingPathComponent("side.flac")
    }

    /// Reload the committed-rip list behind the "Real Records" node.
    ///
    /// Detached, unlike `refreshRecoverableRips`: that one only ever
    /// sees unfinished sessions (a handful), while this list grows
    /// with every record ever ripped and stats a directory per entry.
    func refreshPastRips() {
        libraryModel.pastRipsLoading = true
        let engine = self.engine
        Task.detached(priority: .userInitiated) { [weak self] in
            let found = engine.listResplittableRipSessions(ripsDir: nil)
            let rows = found.map {
                RipPastSessionUi(
                    sessionDir: $0.sessionDir,
                    name: $0.name,
                    recordedSecs: $0.recordedSecs,
                    trackCount: $0.trackCount,
                    artist: $0.artist, titles: $0.titles,
                    splitGeneration: $0.splitGeneration)
            }
            await MainActor.run { [weak self] in
                guard let self else { return }
                self.libraryModel.pastRips = rows
                self.libraryModel.pastRipsLoading = false
            }
        }
    }

    /// Replace the plan with auto-detected gaps (review-panel
    /// button). Reports what happened in the status strip: an empty
    /// result is a legitimate answer — a continuous mix side, or a
    /// pressing whose gaps are buried in surface noise — and the
    /// operator still has the markers by hand.
    func autoSplitRip() {
        guard let session = ripSession else { return }
        do {
            let count = try session.autoSplit()
            refreshRipSplits(session)
            if count == 0 {
                surfaceError("No track gaps found — place splits by hand.")
            }
        } catch {
            surfaceError("Couldn't auto-split: \(Self.describeRip(error))")
        }
    }

    /// Move split `id` to `secs`. Non-final drag moves are throttled
    /// by the overlay; the model just forwards. Returns `false` on
    /// rejection (the overlay's local echo snaps back on the next
    /// generation refetch).
    /// Move where the side starts — the end of the discarded lead-in.
    /// `false` when the FFI refuses (the trim would swallow a split or
    /// leave a segment under the minimum).
    @discardableResult
    func moveRipSideStart(toSecs secs: Double) -> Bool {
        guard let session = ripSession else { return false }
        do {
            try session.setSideStart(secs: secs)
            refreshRipSplits(session)
            return true
        } catch {
            return false
        }
    }

    /// Move where the side ends — the start of the discarded run-out.
    @discardableResult
    func moveRipSideEnd(toSecs secs: Double) -> Bool {
        guard let session = ripSession else { return false }
        do {
            try session.setSideEnd(secs: secs)
            refreshRipSplits(session)
            return true
        } catch {
            return false
        }
    }

    @discardableResult
    func moveRipSplit(id: UInt32, toSecs secs: Double) -> Bool {
        guard let session = ripSession else { return false }
        do {
            try session.moveSplit(id: id, secs: secs)
            refreshRipSplits(session)
            return true
        } catch {
            return false
        }
    }

    func removeRipSplit(id: UInt32) {
        guard let session = ripSession else { return }
        do {
            try session.removeSplit(id: id)
            refreshRipSplits(session)
        } catch {
            surfaceError("Couldn't remove the split: \(Self.describeRip(error))")
        }
    }

    /// Stamp per-segment metadata (review-panel card fields, debounced
    /// by the card). Empty strings arrive as `nil` — the FFI treats
    /// `nil` as "unset".
    func setRipSegmentMetadata(
        index: UInt32,
        title: String?,
        artist: String?,
        album: String?,
        genre: String?,
        year: Int32?
    ) {
        guard let session = ripSession else { return }
        do {
            try session.setSegmentMetadata(
                index: index, title: title, artist: artist,
                album: album, genre: genre, year: year)
            refreshRipSplits(session)
        } catch {
            surfaceError("Couldn't save track info: \(Self.describeRip(error))")
        }
    }

    /// Immediate refetch after a successful local edit — snappier
    /// than waiting for the next 10 Hz generation diff.
    private func refreshRipSplits(_ session: DubRipSession) {
        ripSplits = session.splitMarkers()
        ripSegments = session.segments()
        ripLastGeneration = session.generation()
        // The side's bounds ride on the status, so a trim edit has to
        // pull it too — otherwise the shaded region lags a poll tick
        // behind the bracket that moved it.
        ripStatus = RipUiStatus(session.status())
    }

    // MARK: Audition

    /// Audition the spill from `fromSecs`: seek + play + auto-pause
    /// after 6 s. Re-triggering cancels the previous auto-pause.
    /// Marker double-clicks pass `secs − 3` so the boundary sits in
    /// the middle of the window; segment cards pass their edges.
    func ripAudition(fromSecs: Double) {
        guard engineMode == .prep, deckA.hasTrack else { return }
        ripAuditionTask?.cancel()
        seekDeck(side: .a, absoluteSecs: max(0, fromSecs))
        if !deckA.isPlaying { play(side: .a) }
        ripAuditionTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 6_000_000_000)
            guard let self, !Task.isCancelled else { return }
            self.pause(side: .a)
        }
    }

    /// Drop a segment from the commit, or put it back. The audio stays
    /// in the side archive either way — this is the plan, not the tape.
    func setRipSegmentDropped(index: UInt32, dropped: Bool) {
        guard let session = ripSession else { return }
        do {
            try session.setSegmentDropped(index: index, dropped: dropped)
            ripSegments = session.segments()
            ripLastGeneration = session.generation()
        } catch {
            surfaceError("Could not change the track: \(Self.describeRip(error))")
        }
    }

    /// Play / pause the captured side in review.
    ///
    /// It cancels the audition's auto-pause first: an audition is a
    /// six-second listen that stops itself, and pressing Play inside
    /// that window used to go quiet again a moment later.
    func ripTogglePlay() {
        guard engineMode == .prep, deckA.hasTrack else { return }
        ripAuditionTask?.cancel()
        ripAuditionTask = nil
        if deckA.isPlaying {
            pause(side: .a)
        } else {
            play(side: .a)
        }
    }

    /// Play one track of the side, or pause it if it is the one
    /// running. **The whole track**, not a six-second listen — the
    /// button on a card is that track's transport.
    ///
    /// Playing a track the playhead is already inside resumes from
    /// where it sits rather than jumping to the top: in review the
    /// playhead is usually where the DJ just put it, checking a split.
    func ripTogglePlaySegment(index: UInt32) {
        guard engineMode == .prep, deckA.hasTrack,
              let seg = ripSegments.first(where: { $0.index == index })
        else { return }
        ripAuditionTask?.cancel()
        ripAuditionTask = nil
        let inside = ripPlayheadIsInside(seg)
        if deckA.isPlaying, inside {
            pause(side: .a)
            return
        }
        if !inside { seekDeck(side: .a, absoluteSecs: max(0, seg.startSecs)) }
        if !deckA.isPlaying { play(side: .a) }
    }

    private func ripPlayheadIsInside(_ seg: RipSegment) -> Bool {
        let at = ripPlayheadSecs()
        return at >= seg.startSecs - 0.05 && at < seg.endSecs
    }

    private func ripPlayheadSecs() -> Double {
        max(0, engine.positionSnapshot(deckIdx: 0).playheadSecsUnclamped)
    }

    /// The segment the playhead is inside while the side rolls — the
    /// one card that shows a pause glyph. `nil` when paused.
    func ripPlayingSegmentIndex() -> UInt32? {
        guard ripPhase == .review, deckA.isPlaying else { return nil }
        let at = ripPlayheadSecs()
        return ripSegments.first { at >= $0.startSecs - 0.05 && at < $0.endSecs }?.index
    }

    // MARK: Error text

    /// Human text for `RipFfiError`s (whose default
    /// `localizedDescription` is the reflected enum dump).
    static func describeRip(_ error: Error) -> String {
        if let rip = error as? RipFfiError {
            switch rip {
            case .NotCapturing(let m), .InvalidConfig(let m),
                 .InvalidState(let m), .InvalidSplit(let m),
                 .InvalidSegment(let m), .CaptureFailed(let m),
                 .WriteFailed(let m), .ImportFailed(let m):
                return m
            }
        }
        if let engineError = error as? EngineError {
            return engineError.localizedDescription
        }
        return error.localizedDescription
    }
}

// MARK: - M26c recognition

extension RipRecognitionUi {
    /// Map the polled FFI snapshot onto what the panel shows.
    init(_ status: RipRecognitionStatus, total: Int) {
        running = status.running
        finished = status.finished
        named = Int(status.named)
        self.total = total
        error = status.error
        if let album = status.album {
            var text = album
            if let artist = status.albumArtist { text = "\(artist) — \(album)" }
            if let catno = status.catalogNumber { text += " (\(catno))" }
            release = text
        } else {
            release = nil
        }
        var suggestions: [UInt32: RipSegmentMetadata] = [:]
        for track in status.tracks {
            guard let title = track.title, !title.isEmpty else { continue }
            suggestions[track.index] = RipSegmentMetadata(
                title: title,
                artist: track.artist ?? status.albumArtist ?? "",
                album: track.album ?? "",
                genre: track.genre ?? "",
                year: track.year.map(String.init) ?? "")
        }
        self.suggestions = suggestions
    }
}

extension WaveformAppModel {

    /// Ask AcoustID what the tracks on this side are (M26c).
    ///
    /// Fire-and-poll: the worker does blocking network for tens of
    /// seconds, so nothing here waits on it. Names are *not* written
    /// into the plan — `applyRipRecognition` does that on a second,
    /// explicit press, because a wrong match committed into the library
    /// is worse than no match.
    func identifyRip() {
        guard let session = ripSession else { return }
        // A key typed in Preferences wins: it is the one on screen. A
        // developer's goes in the repo's `.env` instead (Debug builds).
        let typed = acoustIdKey.trimmingCharacters(in: .whitespaces)
        let key = typed.isEmpty ? (DevEnvironment.value("DUB_ACOUSTID_KEY") ?? "") : typed
        guard !key.isEmpty else {
            ripRecognition = RipRecognitionUi(
                finished: true,
                error: "No AcoustID key — add one in Preferences"
            )
            return
        }
        do {
            try session.startRecognition(
                acoustidKey: key,
                album: !discogsToken.isEmpty,
                discogsToken: discogsToken.isEmpty ? nil : discogsToken,
                library: library
            )
            ripRecognition = RipRecognitionUi(running: true, total: ripSegments.count)
        } catch {
            ripRecognition = RipRecognitionUi(
                finished: true, error: "\(error)"
            )
        }
    }

    /// Write the recognised names into the metadata cards.
    func applyRipRecognition() {
        guard let session = ripSession else { return }
        do {
            _ = try session.applyRecognition()
            // The names land in the plan's metadata, which the review
            // panel already renders — refetch rather than mirror them.
            ripSegments = session.segments()
            ripSplits = session.splitMarkers()
            ripLastGeneration = session.generation()
            noteRipMetadataReplaced()
        } catch {
            ripRecognition?.error = "\(error)"
        }
    }
}
