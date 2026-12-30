//
//  InterfaceDesk.swift
//  Dub
//
//  Listens for the control records on the interface that is open. Once both
//  turntables have been recognised on a box Dub has no tried map for, it has
//  a report to offer: in the welcome guide, in Preferences ▸ Audio, and as a
//  line in the status strip for the DJ who opens neither. The line asks once
//  for a box, and never while there is music. Nothing goes without a click.
//

import DubCore
import Foundation

@MainActor
final class InterfaceDesk: ObservableObject {
    typealias Sending = CrashDesk.Sending

    /// An interface as it is open now.
    struct Seat: Equatable {
        let uid: String
        let name: String
        let routing: AudioRouting
        /// Dub ships a map for it that someone has played on.
        let isTried: Bool
    }

    /// The records recognised since this interface was opened this way.
    @Published private(set) var heard: [DeckSide: ControlRecord] = [:]
    @Published private(set) var report: InterfaceReport?
    @Published private(set) var sending = Sending.notYet
    /// The interface the status strip asks about.
    @Published private(set) var asksAbout: String?
    /// This routing of this interface has been sent in.
    @Published private(set) var isSent = false

    private var seat: Seat?
    private let address: SentryAddress?
    private let defaults: UserDefaults
    private let session: URLSession

    nonisolated static let toldKey = "dub.interfacesTold.v1"

    init(
        address: SentryAddress? = QuitGuard.underTest ? nil : .forInterfaces,
        defaults: UserDefaults = .standard,
        session: URLSession = URLSession(configuration: .ephemeral)
    ) {
        self.address = address
        self.defaults = defaults
        self.session = session
    }

    var canSend: Bool { address != nil }

    /// Whether there is anything left to listen for.
    func isListening(on seat: Seat) -> Bool {
        seat != self.seat || heard.count < (seat.routing.twoDeck ? 2 : 1)
            || !seat.isTried && report == nil && canSend
    }

    /// Now and then, from the decks' poll.
    func listen(on seat: Seat, _ now: [DeckSide: ControlRecord]) {
        if seat != self.seat { leave() }
        self.seat = seat
        for (side, record) in now where heard[side] != record { heard[side] = record }
    }

    /// `device` with its input channels, which are not asked for before
    /// there is something to report: asking takes the driver a moment.
    func consider(_ device: () -> (AudioDeviceInfo, inputs: UInt32)?) {
        guard canSend, report == nil, let seat, !seat.isTried, heard.count == 2, let (device, inputs) = device(),
              let found = InterfaceReport(device: device, inputs: inputs, routing: seat.routing, heard: heard)
        else { return }
        report = found
        let told = told[found.name]
        isSent = told?.sent == found.routing
        asksAbout = told == nil ? found.name : nil
    }

    /// Another interface, another routing, or none.
    func leave() {
        guard seat != nil else { return }
        seat = nil
        heard = [:]
        report = nil
        asksAbout = nil
        isSent = false
        if sending != .now { sending = .notYet }
    }

    func send() async {
        guard let report, let address, sending != .now else { return }
        sending = .now
        let answer = try? await session.data(for: SentryPost.request(report, to: address)).1
        let status = (answer as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            sending = .failed
            return
        }
        tell(report.name, Told(sent: report.routing))
        sending = .done
        asksAbout = nil
        isSent = self.report?.routing == report.routing
    }

    /// The strip does not ask about this box again. Preferences still offers.
    func dontSend() {
        if let report { tell(report.name, told[report.name] ?? Told()) }
        asksAbout = nil
        sending = .notYet
    }

    /// The report is off the screen.
    func putAway() {
        if sending != .now { sending = .notYet }
    }

    // MARK: What the DJ answered, by the interface's name

    private struct Told: Codable {
        /// The routing that was sent; `nil` for "don't send".
        var sent: AudioRouting?
    }

    private var told: [String: Told] {
        (defaults.object(forKey: Self.toldKey) as? Data)
            .flatMap { try? JSONDecoder().decode([String: Told].self, from: $0) } ?? [:]
    }

    private func tell(_ name: String, _ answer: Told) {
        var all = told
        all[name] = answer
        if let data = try? JSONEncoder().encode(all) { defaults.set(data, forKey: Self.toldKey) }
    }
}
