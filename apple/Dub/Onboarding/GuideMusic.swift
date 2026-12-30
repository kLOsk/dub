//
//  GuideMusic.swift
//  Dub
//

import Foundation

/// The DJ's music as the welcome guide's second step shows it: a crate with a
/// bin for every place Dub can read from. Values only.
struct GuideMusic: Equatable {
    /// One DJ app.
    struct App: Equatable {
        let kind: ImportedSourceKind
        /// Its library is where it should be.
        let isFound: Bool
        let isOn: Bool
        var tracks: UInt64 = 0
    }

    struct Bin: Equatable {
        enum Control: Equatable {
            case toggle(Bool)
            case button(String)
        }
        /// `nil` for the folder.
        let kind: ImportedSourceKind?
        let isFull: Bool
        let word: String
        let control: Control?

        var name: String { kind?.label ?? "A folder" }
    }

    /// The folder added on this page, if one was.
    enum Folder: Equatable {
        case none, reading
        /// So many of its files are in the library now.
        case added(Int)
    }

    static let lead =
        "Use the library you already have. Beat grids, cues and playlists come along, and Dub only reads: nothing changes in the other app."

    var apps: [App]
    var isReading = false
    var folder = Folder.none

    /// In the order of the crate's picture.
    static let order: [ImportedSourceKind] = [.serato, .traktor, .rekordbox, .itunes]

    var bins: [Bin] {
        Self.order.compactMap { kind in apps.first { $0.kind == kind }.map(bin) }
            + [folderBin]
    }

    private var folderBin: Bin {
        let word: String
        switch folder {
        case .none: word = "Any audio files"
        case .reading: word = "Reading…"
        case .added(0): word = "No audio files"
        case .added(let count): word = Self.tracks(count)
        }
        return Bin(kind: nil, isFull: folder != .none && folder != .added(0), word: word, control: .button("Choose…"))
    }

    private func bin(_ app: App) -> Bin {
        // On and gone is one whose tracks are still here: it can be switched off.
        guard app.isFound || app.isOn && app.tracks > 0 else {
            return Bin(
                kind: app.kind, isFull: false, word: Self.absent(app.kind),
                control: Self.how(app.kind) == nil ? nil : .button("Show me how"))
        }
        let word = !app.isOn ? "Off" : app.tracks > 0 ? Self.tracks(Int(app.tracks)) : isReading ? "Reading…" : "On"
        return Bin(kind: app.kind, isFull: app.isOn, word: word, control: .toggle(app.isOn))
    }

    private static func tracks(_ count: Int) -> String {
        "\(count.formatted(.number.locale(Locale(identifier: "en_US")))) \(count == 1 ? "track" : "tracks")"
    }

    private static func absent(_ kind: ImportedSourceKind) -> String {
        switch kind {
        case .itunes: return "Not shared yet"
        case .rekordbox: return "No export yet"
        default: return "Not on this Mac"
        }
    }

    /// What the DJ can do about an app whose library isn't there.
    static func how(_ kind: ImportedSourceKind) -> String? {
        switch kind {
        case .itunes:
            return "In Music, open Settings ▸ Files and turn on Share Library XML with other applications. Then come back to this guide."
        case .rekordbox:
            return "In rekordbox, choose File ▸ Export Collection in xml format, and save it as rekordbox.xml in Documents ▸ rekordbox. Then come back to this guide."
        default:
            return nil
        }
    }

    var lines: [GuideLine] {
        let found = Self.order.filter { kind in kind != .itunes && apps.contains { $0.kind == kind && $0.isFound } }
        let music = apps.first { $0.kind == .itunes }
        return [
            found.isEmpty
                ? GuideLine(
                    kind: .wait, head: "No DJ app found",
                    text: "Dub looks where Serato, Traktor and rekordbox keep their libraries.")
                : GuideLine(
                    kind: .good, head: "Found on this Mac",
                    text: Self.list(found.map(\.label)) + ". Switch on the ones you use."),
            music?.isFound == true
                ? GuideLine(kind: .good, head: "Apple Music", text: "It shares its library, so Dub can read it.")
                : GuideLine(
                    kind: .wait, head: "Apple Music",
                    text: "Music has to share its library first. It is one switch in Music's settings."),
            folderLine,
        ]
    }

    private var folderLine: GuideLine {
        guard case .added(1...) = folder else {
            return GuideLine(
                kind: .wait, head: "Something else", text: "Add a folder now, or drop one on the library later.")
        }
        return GuideLine(
            kind: .good, head: "Your folder is in", text: "Add another one, or drop it on the library later.")
    }

    private static func list(_ names: [String]) -> String {
        names.count < 2 ? names.joined() : names.dropLast().joined(separator: ", ") + " and " + (names.last ?? "")
    }
}
