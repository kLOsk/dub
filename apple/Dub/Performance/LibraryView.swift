//
//  LibraryView.swift
//  Dub
//
//  M11d.1 — Library browser shell. Replaces the M10.5b file-mode
//  browser in the LIBRARY region of the Performance View.
//  Backed by the M11a–c SQLite catalog through `DubLibrary`
//  (`crates/dub-ffi`).
//
//  PRD §8.5 surface, staged across four sub-milestones:
//
//      M11d.1 (THIS) — Functional replacement: source tree (All
//        Tracks + Smart Crates skeleton + read-only-source
//        placeholders), virtualized track list with title /
//        artist / album / BPM / key / duration / source columns,
//        FTS5-backed substring search, "Import Folder…" affordance
//        wiring the M11c importer, Space + drag load paths
//        preserved via `model.browserSelection`.
//
//      M11d.2 — Smart Crates wired (Recently Played + Just
//        Imported populated; load hook in the deck transport
//        writes play_history rows), sortable columns.
//
//      M11d.3 — Per-row indicators: loaded-now `A` / `B` glyph,
//        grid-disagreement ⚠, potential-duplicate link, missing-
//        file glyph.
//
//      M11d.4 — Background missing-files scanner + Relocate panel
//        per §8.5.5.
//
//  v1.0 keeps the Dub Crates / Imported Sources / Real Records
//  sidebar nodes as visual placeholders (rendered greyscale + lock
//  glyph for Imported Sources, per §8.5.1) so the source-tree
//  shape doesn't churn on M11e / v1.1 / v1.x landing.
//
//  Drag-and-drop and Space load paths are preserved verbatim from
//  M10.5b: when the user selects a row, the view resolves the
//  canonical track UUID to its on-disk URL via
//  `model.selectLibraryTrack(_:)` which writes the URL into
//  `model.browserSelection`. The existing PerformanceView Space
//  shortcut and the existing AppKit drag path then work without
//  modification.

import AppKit
import os
import SwiftUI
import UniformTypeIdentifiers

import DubCore

// MARK: - LibraryTrack convenience conformances

/// UniFFI's generated `LibraryTrack` already carries a `String id`
/// field — Swift's `Identifiable` conformance is a one-liner. Used
/// by SwiftUI `Table` to track row identity across sorts.
///
/// `@retroactive` is the Swift 6 opt-in for declaring a
/// conformance on a type from another module to a protocol from
/// yet another module. The Apple shell intentionally owns this
/// conformance rather than the `DubCore` (UniFFI-generated)
/// module because:
///
/// 1. UniFFI's binding generator doesn't expose hooks to add
///    Swift protocol conformances to its generated structs, so
///    the conformance can't live next to the declaration without
///    forking the generated source.
/// 2. `Identifiable` is a SwiftUI-shaped affordance, not a core
///    library invariant — keeping it in the UI module mirrors
///    how the rest of `LibraryView`'s sort-key extensions sit.
///
/// If `dub-library`'s FFI ever ships its own `Identifiable`
/// conformance we'll have a duplicate-conformance compile error
/// that's straightforward to resolve by deleting this extension;
/// `@retroactive` here is exactly the contract the Swift 6
/// compiler asks us to make explicit.
extension LibraryTrack: @retroactive Identifiable {}

/// Computed accessors for client-side column sort.
/// requires `Comparable` end values; raw `Optional<String>` is not
/// `Comparable` in Swift's standard library. Folding to "" /
/// sentinel values keeps the column-header click sort working
/// while preserving the §8.5.3 "missing fields look empty, not
/// magically valuable" semantic.
extension LibraryTrack {
    /// U-18: whether a built-in column has nothing to sort by — the FFI's
    /// contract is empty cells *last in both directions*, and the folded
    /// sort keys below cannot express that on their own (`""` sorts first
    /// ascending, a `max` sentinel first descending). The comparator
    /// consults this before the key.
    func isEmpty(for field: LibraryColumnField) -> Bool {
        switch field {
        case .title: return (title ?? "").isEmpty
        case .artist: return (artist ?? "").isEmpty
        case .album: return (album ?? "").isEmpty
        case .genre: return (genre ?? "").isEmpty
        case .source: return source.isEmpty
        case .bpm: return bpm == nil
        case .duration: return durationMs == 0
        case .year: return year == nil
        case .key: return (key ?? "").isEmpty
        case .comment: return (comment ?? "").isEmpty
        case .versionTokens: return (versionTokens ?? "").isEmpty
        case .composer: return (composer ?? "").isEmpty
        case .trackNumber: return trackNumber == nil
        case .rating: return rating == nil
        case .color: return color == nil
        case .crateOrder: return crateOrdinal == nil
        case .extra: return true
        }
    }

    var titleSortKey:    String { title ?? "" }
    var artistSortKey:   String { artist ?? "" }
    var albumSortKey:    String { album ?? "" }
    var genreSortKey:    String { genre ?? "" }
    var sourceSortKey:   String { source }
    /// BPM sort: missing values pinned past every real BPM in
    /// either direction so they collect at one end of the table
    /// rather than punching holes through the middle. `Double`
    /// `.infinity` is the canonical "biggest plausible value"
    /// sentinel.
    var bpmSortKey:      Double { bpm ?? .infinity }
    /// Unknown imported duration is marshalled as `0` until lazy
    /// analysis measures the file. Sort unknowns after real tracks.
    var durationSortKey: UInt32 { durationMs == 0 ? UInt32.max : durationMs }
    var yearSortKey:     Int32  { year ?? Int32.max }
    var keySortKey:      String { key ?? "" }
    /// M11d.5 comment column. Missing values fold to `""` so
    /// header-click sort puts unannotated tracks first, matching
    /// the title / artist sort behaviour.
    var commentSortKey:  String { comment ?? "" }
    var versionTokensSortKey: String { versionTokens ?? "" }
    var composerSortKey: String { composer ?? "" }
    var trackNumberSortKey: Int32 { trackNumber ?? Int32.max }
    /// v8 rating sort: unrated tracks fold to `-1` so a descending
    /// sort puts the 5-star tracks on top and the unrated at the
    /// bottom (the order a DJ scanning for their best records wants).
    var ratingSortKey: Int32 { rating ?? -1 }
    /// v8 colour sort: by token string; unlabelled folds to `""`.
    var colorSortKey: String { color ?? "" }
    /// Manual-order rank inside the crate this row was listed from.
    /// `crateOrdinal` is `nil` for every non-crate listing; folding
    /// those to `UInt32.max` keeps the comparator total even though
    /// the `#` column is never rendered outside a crate view. Sorting
    /// ascending on this key reproduces the FFI's ordinal order — the
    /// canonical manual order.
    var crateOrderSortKey: UInt32 { crateOrdinal ?? UInt32.max }
}

// MARK: - Configurable library columns (PRD §8.5.3.1)

/// The Rust column registry, read once per launch.
///
/// The vocabulary of configurable columns — ids, labels, groups and
/// value kinds — lives in `dub-library`; restating it in Swift is how
/// the two halves would drift, so the picker, the header labels and
/// the cell renderers all read it from here (`libraryColumns()`).
/// Static data, so it needs no open library.
final class LibraryColumnCatalog {
    static let shared = LibraryColumnCatalog()

    let columns: [LibraryColumnInfo]
    /// Group labels in registry order — the order the picker's
    /// sections appear in.
    let groups: [String]
    private let byId: [String: LibraryColumnInfo]

    private init() {
        let registry = libraryColumns()
        columns = registry
        byId = Dictionary(registry.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var seen = Set<String>()
        groups = registry.map(\.group).filter { seen.insert($0).inserted }
    }

    func info(for id: String) -> LibraryColumnInfo? { byId[id] }

    func columns(inGroup group: String) -> [LibraryColumnInfo] {
        columns.filter { $0.group == group }
    }
}

extension LibraryColumnKind {
    /// Numeric kinds right-align and sort by magnitude; text kinds
    /// left-align and sort naturally.
    var isNumeric: Bool {
        if case .text = self { return false }
        return true
    }
}

/// Sort comparator for the browser's in-memory page, over either a
/// fixed `LibraryTrack` field or one configurable column's cell.
///
/// The browser sorts client-side (the FFI is reserved for the fetch
/// and page boundaries), so a configurable column has to be comparable
/// without a round trip. Empty cells sort last in both directions —
/// the same contract the SQL sorts hold to, so a column of mostly
/// untagged rows doesn't bury the tagged ones on a reverse click.
private struct LibraryRowComparator: SortComparator {
    enum Basis: Hashable {
        /// A built-in column: its comparator, and the column so empty
        /// cells can be held last in both directions (U-18) — the same
        /// contract the configurable columns and the SQL sorts keep.
        case field(KeyPathComparator<LibraryTrack>, column: LibraryColumnField?)
        case extra(index: Int, numeric: Bool)
    }

    var basis: Basis
    var order: SortOrder

    init(field comparator: KeyPathComparator<LibraryTrack>, column: LibraryColumnField? = nil, order: SortOrder) {
        self.basis = .field(comparator, column: column)
        self.order = order
    }

    init(extraIndex: Int, numeric: Bool, order: SortOrder) {
        self.basis = .extra(index: extraIndex, numeric: numeric)
        self.order = order
    }

    func compare(_ lhs: LibraryTrack, _ rhs: LibraryTrack) -> ComparisonResult {
        switch basis {
        case .field(let comparator, let column):
            if let column {
                let leftEmpty = lhs.isEmpty(for: column)
                let rightEmpty = rhs.isEmpty(for: column)
                if leftEmpty || rightEmpty {
                    if leftEmpty && rightEmpty { return .orderedSame }
                    return leftEmpty ? .orderedDescending : .orderedAscending
                }
            }
            var comparator = comparator
            comparator.order = order
            return comparator.compare(lhs, rhs)
        case .extra(let index, let numeric):
            let left = Self.cell(lhs, index)
            let right = Self.cell(rhs, index)
            let result: ComparisonResult
            if numeric {
                guard let leftValue = left.numericSortKey else {
                    return right.numericSortKey == nil ? .orderedSame : .orderedDescending
                }
                guard let rightValue = right.numericSortKey else { return .orderedAscending }
                if leftValue == rightValue { return .orderedSame }
                result = leftValue < rightValue ? .orderedAscending : .orderedDescending
            } else {
                guard let leftValue = left.textSortKey else {
                    return right.textSortKey == nil ? .orderedSame : .orderedDescending
                }
                guard let rightValue = right.textSortKey else { return .orderedAscending }
                result = leftValue.localizedStandardCompare(rightValue)
            }
            guard order == .reverse else { return result }
            switch result {
            case .orderedAscending: return .orderedDescending
            case .orderedDescending: return .orderedAscending
            case .orderedSame: return .orderedSame
            }
        }
    }

    private static func cell(_ track: LibraryTrack, _ index: Int) -> LibraryColumnValue {
        track.extras.indices.contains(index) ? track.extras[index] : .empty
    }

    /// `rows` in this order, when it is by a built-in text column —
    /// title, artist and the like, which is how nearly every list opens.
    /// `nil` for any other column.
    ///
    /// The same order `compare` gives, an eighth of the time: sorting
    /// through a `KeyPathComparator` took 113 ms for the 2 183 titles of
    /// an Apple Music library, and comparing the strings themselves 15
    /// (measured on that library, 2026-11-20). It was most of the wait
    /// for a long list.
    func sortedByText(_ rows: [LibraryTrack]) -> [LibraryTrack]? {
        guard case .field(let comparator, let column) = basis,
              let keyPath = comparator.keyPath as? KeyPath<LibraryTrack, String>
        else { return nil }
        let keys = rows.map { $0[keyPath: keyPath] }
        let empty = column.map { column in rows.map { $0.isEmpty(for: column) } }
        let wanted: ComparisonResult = order == .forward ? .orderedAscending : .orderedDescending
        var indices = Array(rows.indices)
        indices.sort { a, b in
            // Empty cells last in both directions, as in `compare`.
            if let empty, empty[a] || empty[b] { return !empty[a] && empty[b] }
            return keys[a].localizedStandardCompare(keys[b]) == wanted
        }
        return indices.map { rows[$0] }
    }
}

extension LibraryColumnValue {
    /// Text for a cell, formatted per its column's kind. `nil` renders
    /// as the browser's em-dash — "nothing recorded", as distinct from
    /// a recorded empty string.
    func display(kind: LibraryColumnKind) -> String? {
        switch self {
        case .empty:
            return nil
        case .text(let value):
            return value
        case .flag(let value):
            return value ? "Yes" : "No"
        case .int(let value):
            switch kind {
            case .timestamp:
                return Self.dateFormatter.string(
                    from: Date(timeIntervalSince1970: TimeInterval(value)))
            case .bytes:
                return ByteCountFormatter.string(
                    fromByteCount: value, countStyle: .file)
            default:
                return String(value)
            }
        case .real(let value):
            return kind == .bpm
                ? String(format: "%.2f", value) : String(format: "%.1f", value)
        }
    }

    /// Sort key. Numbers sort as numbers even when the column is
    /// mostly empty; empty cells sort last in both directions, the
    /// same contract the SQL sorts use.
    var numericSortKey: Double? {
        switch self {
        case .int(let value): return Double(value)
        case .real(let value): return value
        case .flag(let value): return value ? 1 : 0
        default: return nil
        }
    }

    var textSortKey: String? {
        if case .text(let value) = self { return value }
        return nil
    }

    private static let dateFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateStyle = .short
        formatter.timeStyle = .none
        return formatter
    }()
}

/// Display + sort identity for a library browser column. Artist
/// and title are always shown; the trailing set is user-configurable
/// via header right-click (`LibraryColumnMenu`) and persisted in
/// `@Stored`.
enum LibraryColumnField: Hashable, Identifiable {
    /// Manual-order rank column (`#`). Injected as a fixed leading
    /// column only while a Dub crate is selected; never part of the
    /// user-configurable / persisted column set, so it stays out of
    /// `fixedPrefix`, `defaultTrailing`, and `configurable`. Sorting
    /// it ascending *is* the crate's manual order, and that state is
    /// what gates drag-to-reorder (`isCrateManualOrder`).
    case crateOrder
    case artist
    case title
    case duration
    case bpm
    case album
    case genre
    case year
    case key
    case comment
    case composer
    case trackNumber
    case versionTokens
    case source
    /// 0–5 star rating (v8). Click a star to set; click the current
    /// rating again to clear. Reads `LibraryTrack.rating`.
    case rating
    /// User colour-label swatch (v8). A small menu of palette swatches
    /// that writes `LibraryTrack.color`; the colour also tints the row
    /// background (see `LibraryTintedRowView`).
    case color
    /// M11d-columns: one of the configurable columns the Rust registry
    /// publishes (PRD §8.5.3.1), carried by its stable id. The cases
    /// above are the ones the fixed `LibraryTrack` fields back and
    /// that predate the registry; everything deeper — per-source
    /// metadata, analysis extras, audio-file facts, mix history —
    /// arrives here without a Swift-side case per column.
    case extra(String)

    var id: String { rawValue }

    /// Stable persisted identity. Configurable columns are prefixed so
    /// a registry id can never collide with a built-in case name.
    var rawValue: String {
        switch self {
        case .crateOrder: return "crateOrder"
        case .artist: return "artist"
        case .title: return "title"
        case .duration: return "duration"
        case .bpm: return "bpm"
        case .album: return "album"
        case .genre: return "genre"
        case .year: return "year"
        case .key: return "key"
        case .comment: return "comment"
        case .composer: return "composer"
        case .trackNumber: return "trackNumber"
        case .versionTokens: return "versionTokens"
        case .source: return "source"
        case .rating: return "rating"
        case .color: return "color"
        case .extra(let id): return "x:\(id)"
        }
    }

    /// Parse persisted storage. An `x:` id this build's registry no
    /// longer knows returns `nil` and so drops out of the column list,
    /// which is what keeps a preferences file from a newer build from
    /// breaking the browser.
    init?(rawValue: String) {
        if rawValue.hasPrefix("x:") {
            let id = String(rawValue.dropFirst(2))
            guard LibraryColumnCatalog.shared.info(for: id) != nil else { return nil }
            self = .extra(id)
            return
        }
        guard let match = Self.builtinCases.first(where: { $0.rawValue == rawValue }) else {
            return nil
        }
        self = match
    }

    /// The registry id when this is a configurable column.
    var extraId: String? {
        if case .extra(let id) = self { return id }
        return nil
    }

    static let builtinCases: [LibraryColumnField] = [
        .crateOrder, .artist, .title, .duration, .bpm, .album, .genre, .year,
        .key, .comment, .composer, .trackNumber, .versionTokens, .source,
        .rating, .color,
    ]

    /// Always pinned left; not toggleable from the column picker.
    var isFixed: Bool {
        self == .artist || self == .title
    }

    static let fixedPrefix: [LibraryColumnField] = [.artist, .title]

    /// Default trailing columns: Length before BPM (user request).
    static let defaultTrailing: [LibraryColumnField] = [
        .duration, .bpm, .rating, .color, .comment,
    ]

    /// Columns the user can show/hide from the header's column
    /// picker (`LibraryColumnMenu`). The deeper registry-published
    /// set lives behind that menu's "More columns" submenu instead.
    static let configurable: [LibraryColumnField] = [
        .duration, .bpm, .rating, .color, .album, .genre, .year, .key,
        .comment, .composer, .trackNumber, .versionTokens, .source,
    ]

    var pickerCategory: String {
        switch self {
        case .artist, .title, .source, .versionTokens, .crateOrder,
            .rating, .color:
            return "Library"
        case .album, .genre, .year, .comment, .composer, .trackNumber:
            return "ID3 metadata"
        case .duration, .bpm, .key:
            return "Analysis"
        case .extra(let id):
            return LibraryColumnCatalog.shared.info(for: id)?.group ?? "Library"
        }
    }

    var headerLabel: String {
        switch self {
        case .extra(let id):
            return LibraryColumnCatalog.shared.info(for: id)?.label ?? id
        case .crateOrder: return "#"
        case .artist: return "Artist"
        case .title: return "Title"
        case .duration: return "Length"
        case .bpm: return "BPM"
        case .album: return "Album"
        case .genre: return "Genre"
        case .year: return "Year"
        case .key: return "Key"
        case .comment: return "Comment"
        case .composer: return "Composer"
        case .trackNumber: return "Track #"
        case .versionTokens: return "Version"
        case .source: return "Source"
        case .rating: return "Rating"
        case .color: return "Color"
        }
    }
}

// MARK: - Library filter bar (v8)

/// One dimension the dynamic filter bar can filter on. Most are
/// categorical (a list of the distinct values in the current view);
/// `bpm` is special-cased into auto-generated tempo buckets and
/// `rating` into a "≥ N stars" threshold.
private enum LibraryFilterField: String, CaseIterable, Identifiable {
    case genre, artist, album, key, color, source, version, composer, year
    case bpm
    case rating

    var id: String { rawValue }

    enum Kind { case categorical, bpmBuckets, ratingThreshold }
    var kind: Kind {
        switch self {
        case .bpm: return .bpmBuckets
        case .rating: return .ratingThreshold
        default: return .categorical
        }
    }

    /// Boxes shown out of the box; the rest are added via the picker.
    static let defaultEnabled: [LibraryFilterField] = [.genre, .bpm, .key, .rating]
    /// Every dimension offered in the box picker, in menu order.
    static let configurable: [LibraryFilterField] = [
        .genre, .bpm, .key, .rating, .artist, .album, .color, .source, .year,
        .version, .composer,
    ]

    var headerLabel: String {
        switch self {
        case .genre: return "Genre"
        case .artist: return "Artist"
        case .album: return "Album"
        case .key: return "Key"
        case .color: return "Color"
        case .source: return "Source"
        case .version: return "Version"
        case .composer: return "Composer"
        case .year: return "Year"
        case .bpm: return "BPM"
        case .rating: return "Rating"
        }
    }

    var pickerCategory: String {
        switch self {
        case .bpm, .key, .rating: return "Analysis"
        case .album, .genre, .year, .composer: return "ID3 metadata"
        case .artist, .source, .version, .color: return "Library"
        }
    }

    /// The facet value(s) a track contributes for this categorical
    /// dimension — the single source of truth shared by the box's value
    /// list and the match predicate, so they can never drift. `nil` is
    /// the canonical "(none)" bucket. `version` is multi-valued. `bpm` /
    /// `rating` are not categorical and return `[]`.
    func categoricalValues(of t: LibraryTrack) -> [String?] {
        switch self {
        case .genre: return [t.genre]
        case .artist: return [t.artist]
        case .album: return [t.album]
        case .key: return [t.key]
        case .color: return [t.color]
        case .source: return [t.source]
        case .composer: return [t.composer]
        case .year: return [t.year.map { String($0) }]
        case .version:
            guard let v = t.versionTokens, !v.isEmpty else { return [nil] }
            return v.split(separator: ",")
                .map { String($0).trimmingCharacters(in: .whitespaces) }
        case .bpm, .rating: return []
        }
    }
}

/// One auto-generated tempo bucket `[lo, hi)` for the BPM filter box.
/// Boundaries are derived from the *full view's* BPM span so they stay
/// stable while counts cascade (see `recomputeFacets`).
private struct BpmBucket: Hashable {
    let lo: Double
    let hi: Double
    func contains(_ bpm: Double) -> Bool { bpm >= lo && bpm < hi }
    /// e.g. "124–128".
    var label: String { "\(Int(lo.rounded()))–\(Int(hi.rounded()))" }
}

/// The DJ's active selections in the filter bar. Within a box the
/// selected values are OR'd; across boxes they're AND'd. Transient —
/// reset whenever the source view changes.
private struct LibraryFilterState: Equatable {
    /// Selected categorical values per dimension (`nil` = "(none)").
    var categorical: [LibraryFilterField: Set<String?>] = [:]
    /// Selected BPM buckets.
    var bpmBuckets: Set<BpmBucket> = []
    /// "≥ N stars", or `nil` for no rating filter.
    var ratingThreshold: Int32? = nil

    var isActive: Bool {
        categorical.values.contains { !$0.isEmpty }
            || !bpmBuckets.isEmpty
            || ratingThreshold != nil
    }

    mutating func reset() {
        categorical = [:]
        bpmBuckets = []
        ratingThreshold = nil
    }

    /// `true` when `t` passes every active box. `skip` omits one
    /// dimension's own contribution, which is how the cascading facet
    /// counts are computed (a box never filters itself out of its own
    /// list). A BPM / rating filter excludes nil / unrated tracks while
    /// active — a "124–128" filter that kept un-analysed tracks would
    /// defeat the point.
    func passes(_ t: LibraryTrack, excluding skip: LibraryFilterField? = nil) -> Bool {
        for (field, selected) in categorical where field != skip && !selected.isEmpty {
            let vals = field.categoricalValues(of: t)
            if !vals.contains(where: { selected.contains($0) }) { return false }
        }
        if skip != .bpm && !bpmBuckets.isEmpty {
            guard let bpm = t.bpm, bpmBuckets.contains(where: { $0.contains(bpm) }) else {
                return false
            }
        }
        if skip != .rating, let threshold = ratingThreshold {
            guard (t.rating ?? -1) >= threshold else { return false }
        }
        return true
    }
}

/// One value row in a categorical filter box: a distinct value (`nil` =
/// "(none)") and how many tracks in the cascaded view carry it.
private struct LibraryFacetValue: Identifiable {
    let value: String?
    let count: Int
    var id: String { value ?? "\u{0000}none" }
}

/// How wide a filter box has to be to show its own rows.
///
/// A flat width is two wrongs at once: GENRE and COMMENT truncate every
/// row while COLOUR and RATING sit half empty. The box asks its content
/// instead — the widest of the header and its rows — and clamps to
/// `DubLayout.libraryFilterBox{Min,Max}Width`.
///
/// Measured with `NSString.size(withAttributes:)` rather than left to
/// SwiftUI's ideal-width negotiation: the bar is a horizontal
/// `ScrollView`, which offers its content unbounded width, and a
/// greedy row inside an unbounded proposal has no width to be ideal
/// about. Measuring is also what makes this testable without a host
/// view. Same idiom as `LibraryTable`'s drag-image sizing.
enum LibraryFilterBoxWidth {

    /// The rows read at the track list's size (`DubFont.body`, 14 pt) —
    /// the bar is used on stage, at arm's length, and 11 pt was not
    /// readable there (2026-11-15). The checkbox, swatch and clear
    /// button are drawn at `glyphSize` to sit with that text.
    static let textSize: CGFloat = 14
    static let glyphSize: CGFloat = 12

    /// The checkbox glyph as `filterValueRow` draws it. An SF Symbol at
    /// a point size is wider than that size; counting it as 9 is part of what cut
    /// "Nice - Warmup - Friendly" short on the rig (2026-11-15).
    private static let checkbox: CGFloat = {
        let config = NSImage.SymbolConfiguration(pointSize: glyphSize, weight: .regular)
        let image = NSImage(systemSymbolName: "checkmark.square.fill", accessibilityDescription: nil)?
            .withSymbolConfiguration(config)
        return max(image?.size.width ?? glyphSize + 2, glyphSize)
    }()

    /// The list's vertical scroller. Reserved whatever the scroller
    /// style: a legacy scroller takes the width from the rows, and an
    /// overlay one would sit on top of the counts.
    private static let scroller: CGFloat = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)

    /// Row furniture, exactly as `filterValueRow` lays it out: the
    /// checkbox, the three stack gaps (checkbox | label | spacer |
    /// count), the spacer's minimum, the row's horizontal padding, and
    /// the scroller beside the rows.
    private static var rowChrome: CGFloat {
        checkbox + DubSpacing.xs * 3 + 2 + DubSpacing.sm * 2 + scroller
    }
    /// The colour box's swatch and its gap — only `.color` draws one.
    private static let swatch: CGFloat = glyphSize + DubSpacing.xs
    /// The header's own padding, plus the clear button that appears
    /// there once the box has a selection. Reserved always: a box must
    /// not change width when you tick a row in it.
    private static let headerChrome: CGFloat = DubSpacing.sm * 2 + DubSpacing.xs + glyphSize + 2

    private static let rowFont = NSFont.systemFont(ofSize: textSize, weight: .regular)
    /// The count is drawn `.monospacedDigit()`.
    private static let countFont = NSFont.monospacedDigitSystemFont(ofSize: textSize, weight: .regular)
    /// `DubFont.caps`.
    private static let headerFont = NSFont.systemFont(ofSize: 11, weight: .semibold)

    private static func width(_ text: String, _ font: NSFont) -> CGFloat {
        (text as NSString).size(withAttributes: [.font: font]).width
    }

    /// The most one box may take of a bar `barWidth` wide: a share of
    /// the bar, never past `libraryFilterBoxMaxWidth` and never under
    /// the floor. On a wide window GENRE and COMMENT get what they need;
    /// on a narrow one a long comment can't push every other box off
    /// screen. `nil` (bar not measured yet) is the absolute ceiling.
    static func ceiling(barWidth: CGFloat?) -> CGFloat {
        guard let barWidth, barWidth > 0 else { return DubLayout.libraryFilterBoxMaxWidth }
        return min(
            max(barWidth * DubLayout.libraryFilterBoxMaxShare, DubLayout.libraryFilterBoxMinWidth),
            DubLayout.libraryFilterBoxMaxWidth)
    }

    /// `labels` are the row texts, `counts` their counts (same order, or
    /// empty for a box whose rows carry none). `header` is the box's
    /// title. The result is clamped between the floor and `maxWidth`.
    static func width(
        header: String,
        labels: [String],
        counts: [Int],
        hasSwatch: Bool,
        maxWidth: CGFloat = DubLayout.libraryFilterBoxMaxWidth
    ) -> CGFloat {
        var widest = width(header.uppercased(), headerFont) + headerChrome
        for (i, label) in labels.enumerated() {
            let count = i < counts.count ? counts[i] : 0
            var w = width(label, rowFont) + rowChrome
            w += width("\(count)", countFont)
            if hasSwatch { w += swatch }
            widest = max(widest, w)
        }
        return min(
            max(widest.rounded(.up), DubLayout.libraryFilterBoxMinWidth),
            max(maxWidth, DubLayout.libraryFilterBoxMinWidth))
    }
}

/// A rectangle rounded at its top-leading corner only — the status
/// tab's, which sits in the list's bottom-right corner. (SwiftUI's
/// `UnevenRoundedRectangle` needs macOS 14.)
struct TopLeadingRoundedRectangle: Shape {
    let radius: CGFloat
    func path(in rect: CGRect) -> Path {
        let r = min(radius, rect.width, rect.height)
        var path = Path()
        path.move(to: CGPoint(x: rect.minX, y: rect.maxY))
        path.addLine(to: CGPoint(x: rect.minX, y: rect.minY + r))
        path.addArc(
            center: CGPoint(x: rect.minX + r, y: rect.minY + r), radius: r,
            startAngle: .degrees(180), endAngle: .degrees(270), clockwise: false)
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        path.closeSubpath()
        return path
    }
}

/// The track count in the library's status tab: `108 tracks`, or `12 of 108`
/// while a filter narrows the list.
enum LibraryStatusCount {
    static func text(listed: Int, shown: Int, filtered: Bool) -> String {
        if filtered { return "\(shown) of \(listed)" }
        return listed == 1 ? "1 track" : "\(listed) tracks"
    }
}

/// The folded FILTER line's account of what is set:
/// `GENRE Dub, Reggae · BPM 160–180 · RATING ≥ 3★`.
enum LibraryFilterSummary {
    static func text(_ parts: [(field: String, values: [String])]) -> String {
        parts
            .filter { !$0.values.isEmpty }
            .map { "\($0.field.uppercased()) \($0.values.joined(separator: ", "))" }
            .joined(separator: " · ")
    }
}

/// How tall the filter boxes are: their full height when the library
/// has room, less on a short one so the track list keeps
/// `libraryRowsKeptWhileFiltering` rows, never under the floor.
///
/// On a 13″ screen the open boxes took every row the library had
/// (`ReleaseScreenTests`, 2026-11-15); a filter with nothing under it
/// to look at is no filter.
enum LibraryFilterBoxHeight {
    /// The boxes' padding under them.
    static let padding: CGFloat = DubSpacing.xs

    static func height(libraryHeight: CGFloat?) -> CGFloat {
        guard let libraryHeight, libraryHeight > 0 else { return DubLayout.libraryFilterBoxHeight }
        let room = libraryHeight - DubLayout.libraryChromeHeight - padding
            - LibraryRowLayout.estimatedHeight * DubLayout.libraryRowsKeptWhileFiltering - 1
        return min(
            DubLayout.libraryFilterBoxHeight,
            max(DubLayout.libraryFilterBoxMinHeight, room.rounded(.down)))
    }
}

/// The library's own height, for `LibraryFilterBoxHeight`.
private struct LibraryHeightKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// The FILTER bar's width, for `LibraryFilterBoxWidth.ceiling`.
private struct LibraryFilterBarWidthKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// One BPM bucket row: the bucket and its cascaded count.
private struct LibraryBpmBucketCount: Identifiable {
    let bucket: BpmBucket
    let count: Int
    var id: String { bucket.label }
}

/// Sections in the left-hand source tree per PRD §8.5.1.
///
/// `allTracks`, `recentlyPlayed`, `justImported` are wired in M11d.1;
/// the remaining sections render as disabled greyscale placeholders.
/// How the DJ left one list: its sort and its filter selections.
private struct SourceViewChoice {
    var sortColumn: LibraryColumnField?
    var ascending: Bool
    var filter: LibraryFilterState
}

private enum LibrarySource: Hashable, Identifiable {
    case allTracks
    case recentlyPlayed
    /// M11d-history — this app run's set list, newest-first, with
    /// the "← from <track>" transition annotation on rows that
    /// were mixed into from the other deck.
    case sessionHistory
    case justImported
    /// Tracks none of whose files can be found — in Dub's collection or
    /// known from another app's library. Listed so they can be read and
    /// cleared out; in the sidebar only while there are any.
    case missing
    /// Tracks that mix with the one playing: a key a step either way
    /// round the Camelot wheel (or its relative), a tempo within ±3 BPM.
    /// It follows the playing track (Daniel, 2026-11-17).
    case matching
    /// A user-created Dub crate (M11d-next, PRD §8.5.1). Carries the
    /// crate id only; the display name + track count are looked up
    /// live from `libraryModel.crates` so a rename doesn't strand a
    /// stale label in the selection state.
    case dubCrate(id: Int64)
    /// A top-level imported-source node (Serato / Traktor / iTunes):
    /// selecting it lists "all tracks from this source". Its crates /
    /// playlists render as children rows.
    case importedSource(kind: ImportedSourceKind)
    /// A crate / playlist under an imported source (read-only). Carries
    /// the `imported_crates.id`; the display name is looked up live from
    /// `libraryModel.importedSources`, the same way `dubCrate` does.
    case importedCrate(id: Int64)
    /// A favourite quick-access slot (v8): selecting it loads whatever
    /// crate / playlist is pinned to slot `slot` (0–7). The label and
    /// target resolve live from `libraryModel.favoriteSlots`. Selected
    /// from the 8-slot strip above the list, not from the sidebar tree.
    case favoriteSlot(slot: UInt32)
    case realRecords

    var id: Self { self }

    var label: String {
        switch self {
        case .allTracks:                   return "All Tracks"
        case .recentlyPlayed:              return "Recently Played"
        case .sessionHistory:              return "Session History"
        case .justImported:                return "Just Imported"
        case .missing:                     return "Missing"
        case .matching:                    return "Matching"
        case .dubCrate:                    return "Crate"
        case .importedSource(let kind):    return kind.label
        case .importedCrate:               return "Playlist"
        case .favoriteSlot:                return "Favourite"
        case .realRecords:                 return "Real Records"
        }
    }

    var systemImage: String {
        switch self {
        case .allTracks:                   return "music.note.list"
        case .recentlyPlayed:              return "clock.arrow.circlepath"
        case .matching:                    return "tuningfork"
        case .sessionHistory:              return "calendar.day.timeline.left"
        case .justImported:                return "tray.and.arrow.down"
        case .missing:                     return "exclamationmark.triangle"
        case .dubCrate:                    return "square.stack.fill"
        case .importedSource(let kind):    return kind.systemImage
        case .importedCrate:               return "list.bullet"
        case .favoriteSlot:                return "star.fill"
        case .realRecords:                 return "opticaldisc"
        }
    }

    /// The backing crate id when this source is a Dub crate.
    var crateId: Int64? {
        if case let .dubCrate(id) = self { return id }
        return nil
    }

    /// The backing imported-crate id when this source is an imported
    /// crate / playlist (read-only mirror), else `nil`.
    var importedCrateId: Int64? {
        if case let .importedCrate(id) = self { return id }
        return nil
    }

    /// `false` for the v1.0 placeholders that render disabled.
    var isAvailable: Bool {
        switch self {
        case .allTracks, .recentlyPlayed, .sessionHistory, .justImported, .matching: return true
        case .missing: return true
        case .dubCrate, .importedSource, .importedCrate, .favoriteSlot: return true
        case .realRecords: return true
        }
    }

    /// `true` when the FFI returns rows in a meaningful natural
    /// order that a default column sort would destroy — Recently
    /// Played returns rows in descending `play_history.timestamp`
    /// order (most-recent first), Just Imported in descending
    /// `tracks.created_at` order. Applying the LibraryView's
    /// default title-ascending sort on top would clobber the
    /// reason the user opened the smart crate in the first place.
    /// `allTracks` returns rows ordered by `tracks.created_at`
    /// ASC, which is a stable but not user-meaningful order, so
    /// the default title sort still applies there.
    var preservesNaturalOrder: Bool {
        switch self {
        // A Dub crate's ordinal order is user-defined (it's a
        // playlist); the default title sort would clobber the order
        // the user just dragged into place, exactly like the smart
        // crates' recency order. Session History is the set's
        // play order — same contract.
        // Matching is ranked: the nearest key and tempo first. Real
        // Records is side by side, as they were recorded.
        case .recentlyPlayed, .sessionHistory, .justImported, .dubCrate, .importedCrate,
            .favoriteSlot, .matching, .realRecords:
            return true
        default: return false
        }
    }

    /// Per §8.5.1, the sidebar groups sections under a heading.
    var group: String {
        switch self {
        case .allTracks, .missing:
            return "Library"
        case .recentlyPlayed, .sessionHistory, .justImported, .matching:
            return "Smart Crates"
        case .dubCrate:
            return "Dub Crates"
        case .importedSource, .importedCrate:
            return "Imported Sources"
        case .favoriteSlot:
            return "Favourites"
        case .realRecords:
            return "Real Records"
        }
    }
}

/// Top-level library surface. Owns the source-tree selection state
/// and the search field; delegates persistent state (the
/// `DubLibrary` handle, import-in-progress flag, etc.) up to
/// `WaveformAppModel`.
struct LibraryView: View {

    @ObservedObject var model: WaveformAppModel
    /// Library / analysis / relocate state — split out of
    /// `WaveformAppModel` so library mutations don't invalidate
    /// `PerformanceView`. The parent (PerformanceView) passes
    /// the app model's `libraryModel` here. Every library-side
    /// field LibraryView observes (`libraryIsOpen`,
    /// `libraryTrackCount`, `lastImportSummary`,
    /// `libraryImportInProgress`, `selectedLibraryTrackId`,
    /// `selectedLibraryTrack`, `volumeReachability`,
    /// `missingTrackCount`, `analysisGeneration`,
    /// `libraryRowAnalysisUpdate`, `analysisInFlightCount`,
    /// `analysisBatchCompleted`, `analysisBatchTotal`,
    /// `relocateInProgress`, `lastRelocateMatches`,
    /// `lastRelocateUnmatched`) is reached through this object.
    /// LibraryView's body therefore only re-evaluates on library
    /// activity; the `WaveformAppModel` observation above stays
    /// because LibraryView also reads cross-cutting fields like
    /// `engine`, `isRunning`, and `browserSelection` from there.
    @ObservedObject var libraryModel: LibraryAppModel

    /// Currently selected source-tree node. Drives which query the
    /// track list runs against.
    @State private var selectedSource: LibrarySource = .allTracks
    /// Real Records shows the sides instead of their tracks.
    @State private var realRecords: RealRecordsCaption.Shown = .tracks

    /// What is folded in the sidebar — sections, imported sources and
    /// the folders inside them (`SidebarFolding`). Persisted, so the
    /// sidebar opens the way the DJ left it.
    @Stored("librarySidebarFolding") private var foldingRaw: String = ""
    /// Read here so a change in Preferences re-evaluates the browser;
    /// the rows take the size itself from `LibraryRowLayout`.
    @Stored(LibraryRowLayout.textSizeKey) private var libraryTextSize =
        LibraryRowLayout.defaultTextSize

    private var folding: SidebarFolding { SidebarFolding(raw: foldingRaw) }

    private func fold(_ change: (inout SidebarFolding) -> Void) {
        var f = folding
        change(&f)
        foldingRaw = f.raw
    }

    /// M11d-history — per-row "← from <track>" annotations for the
    /// Session History source, keyed by track id. Populated only by
    /// the `.sessionHistory` query branch (empty for every other
    /// source), so a non-empty lookup is also the "render the
    /// annotation" gate.
    @State private var sessionFromTitles: [String: String] = [:]

    /// A song to select once the Matching crate is listed; consumed —
    /// and always cleared — by the next `refreshTracks` completion.
    @State private var pendingRevealTrackId: String? = nil

    /// The tree row to bring into view, once.
    @State private var sidebarScrollTarget: SidebarScroll? = nil
    private struct SidebarScroll: Equatable {
        let row: LibrarySource
        let centred: Bool
    }

    /// M11d-next — id of the crate currently in inline-rename mode
    /// (its sidebar row shows a `TextField` instead of a label), or
    /// `nil` when no crate is being renamed. Set when the user picks
    /// "Rename" from a crate's context menu or right after creating
    /// a crate.
    @State private var renamingCrateId: Int64?

    /// Working text for the in-progress inline rename. Committed on
    /// submit / focus-loss, discarded on Escape.
    @State private var crateRenameText: String = ""

    /// Focus binding for the inline-rename text field so a fresh
    /// create / rename drops the caret straight into the field.
    @FocusState private var crateRenameFocused: Bool

    /// M11d-next — crate id currently under a drag (drop-to-add
    /// highlight), or `nil`. Drives the sidebar row's accent ring.
    @State private var crateDropTargetId: Int64?


    /// Notation mode for the Key column (M11c.2, PRD §8.3.2).
    /// Camelot is canonical; musical notation is opt-in via a
    /// click on the column header. `@Stored` makes the
    /// choice persist across app launches per PRD §9 ("settings
    /// the user has set stick").
    @Stored("libraryKeyNotationMode") private var keyNotationMode: KeyNotationMode = .camelot

    /// Visible column order (comma-separated raw values). Includes
    /// Artist + Title; user-reorderable via header drag (PRD §8.5.3.1).
    @Stored("libraryVisibleColumns") private var visibleColumnsStorage: String =
        "artist,title,duration,bpm,comment"

    /// Per-column widths keyed by `LibraryColumnField.rawValue` JSON.
    @Stored("libraryColumnWidths") private var columnWidthsStorage: String = ""

    // v8 filter bar. Enabled box SET + collapsed flag persist (mirror the
    // column config); the active selections are transient (`filterState`).
    @Stored("libraryFilterBoxes") private var filterBoxesStorage: String =
        "genre,bpm,key,rating"
    @Stored("libraryFilterBarCollapsed") private var filterBarCollapsed: Bool = false

    /// Active filter selections (transient; reset on source change).
    @State private var filterState = LibraryFilterState()
    /// The sort and filters each list was left with, for this run of
    /// Dub only, and the list they currently belong to.
    @State private var sourceViews: [LibrarySource: SourceViewChoice] = [:]
    @State private var shownSource: LibrarySource = .allTracks
    /// Memoized categorical facet value-lists per box, recomputed only on
    /// real changes (refresh / filter toggle / enabled-set change) — same
    /// per-body-re-eval discipline as `sortedTracks`.
    @State private var facets: [LibraryFilterField: [LibraryFacetValue]] = [:]
    /// The FILTER bar's measured width; sets each box's ceiling.
    @State private var filterBarWidth: CGFloat = 0
    /// The library's measured height; sets the filter boxes' height.
    @State private var libraryHeight: CGFloat = 0
    /// The last import's result is on screen — for a few seconds after
    /// it lands (`libraryStatus`).
    @State private var importSummaryVisible = false
    /// Memoized BPM bucket rows + cascaded counts.
    @State private var bpmBucketFacet: [LibraryBpmBucketCount] = []

    // MARK: - columnParseCaches
    //
    // Both column-layout settings persist as strings, and both were
    // computed properties that reparsed on every read. That would be
    // fine if they were read once per render — but `displayedColumns`
    // drives the per-row `ForEach` and `columnWidth` is applied to
    // every cell inside it, so a table of ~10 columns × ~100 rows did
    // ~100 string splits and ~1000 `JSONDecoder` allocations *per
    // render*. A resize drag renders at display rate, which put that
    // squarely in the frame budget and is most of why the drag felt
    // like it was hauling the table around.
    //
    // Same discipline as `sortedTracks` / `sortedTrackIds`, which were
    // memoised for exactly this reason. `nil` means "not parsed yet" —
    // an empty widths dictionary is a legitimate value, so the cache
    // has to distinguish the two.

    @State private var columnWidthCache: [String: CGFloat]?
    @State private var visibleColumnsCache: [LibraryColumnField]?

    /// Held across clicks on purpose. `NSMenuItem` keeps only a weak
    /// reference to its target, so a builder created per right-click
    /// would be released the moment the menu appeared, taking the
    /// action closures with it — the menu opens and nothing fires.
    @State private var rowMenuBuilder = LibraryRowMenu()

    /// The header's column picker. Same reason as `rowMenuBuilder`:
    /// the builder holds the `NSMenuItem` action targets, which
    /// `NSMenuItem` only references weakly.
    @State private var columnMenuBuilder = LibraryColumnMenu()

    /// Current search input. Empty string → show the source's
    /// natural listing (no search filter). The PRD §8.5.4
    /// substring rule says "AND across whitespace-separated
    /// tokens", which is exactly what `DubLibrary.search`
    /// implements.
    @State private var searchText: String = ""
    /// The search box was emptied by picking a list, not by the DJ's
    /// typing — see `openList`.
    @State private var searchClearedByPick = false

    /// Materialised track-row buffer. Refreshed whenever the
    /// source / search / library-state changes. M11d.2 still
    /// uses single-page fetches (5 000 rows); 100k-track
    /// libraries land paging at M11d.4.
    @State private var tracks: [LibraryTrack] = []
    /// While a search is on: the rows that matched outside the list on
    /// screen. They sit under that list's own matches, below a divider.
    @State private var elsewhereIds: Set<String> = []

    /// `true` while the source is being queried. Drives the spinner
    /// at the top of the list.
    @State private var isLoading: Bool = false

    /// Client-side sort column + direction. Drives `sortOrder`
    /// which feeds `sortedTracks`. Empty `activeSortColumn` preserves
    /// the FFI's natural order (Recently Played / Just Imported).
    @State private var activeSortColumn: LibraryColumnField? = .title
    @State private var sortAscending: Bool = true
    @State private var sortOrder: [LibraryRowComparator] = [
        LibraryRowComparator(
            field: KeyPathComparator(\.titleSortKey, order: .forward), order: .forward),
    ]

    /// M11d-columns: where each configurable column's cell sits in
    /// `LibraryTrack.extras`, keyed by registry id. Rebuilt from what
    /// `setVisibleColumns` actually applied, so a column this build
    /// doesn't know can never shift the others' cells.
    @State private var extraColumnIndex: [String: Int] = [:]

    /// Selection state owned by the view, deliberately stored on
    /// `@State` rather than `@StateObject` / `@ObservedObject`.
    /// `@State` holds the class reference for the lifetime of the
    /// view but does **not** subscribe to its
    /// `objectWillChange` publisher, so mutating
    /// `rowSelection.selectedTrackIds` or
    /// `rowSelection.selectionAnchorId` no longer triggers a
    /// `LibraryView.body` re-eval. See
    /// `LibraryRowSelection`'s header for the full rationale —
    /// this is the lever that takes the row-click main-thread
    /// cost off the playing waveform.
    @State private var rowSelection = LibraryRowSelection()

    /// Primary selected row for Space-load + model sync.
    private var primarySelectedTrackId: String? {
        if let anchor = rowSelection.selectionAnchorId,
           rowSelection.selectedTrackIds.contains(anchor)
        {
            return anchor
        }
        return rowSelection.selectedTrackIds.sorted().first
    }

    /// The row a reveal wants scrolled into view. Handed to
    /// `LibraryTable` as a one-shot and cleared through its
    /// `onScrollHandled`, so an unrelated re-render doesn't re-scroll.
    @State private var keyboardScrollTarget: LibraryTrack.ID?

    /// Bumped when in-memory row fields change (analysis patch,
    /// etc.) so the AppKit table body refreshes even though the
    /// track-id ordering is unchanged.
    @State private var tracksContentRevision: UInt64 = 0

    /// v8 — the favourite slot index currently under a drag, for the
    /// drop-highlight ring. `nil` when no drag is hovering a slot.
    @State private var favoriteDropTarget: UInt32? = nil

    @FocusState private var searchFocused: Bool

    /// M11d.4 — `true` while the Relocate sheet is presented.
    /// Bound to the missing-files footer button.
    @State private var showRelocateSheet: Bool = false

    /// Listing fetch limit. Sized for the M11d.1/2 single-page
    /// model; real virtualization + paging lands at M11d.4.
    private static let listingLimit: UInt32 = 5_000
    /// How many matching tracks a search of the list on screen asks the
    /// library for: every one, in practice.
    private static let searchMatchLimit: UInt32 = 200_000

    var body: some View {
        // The sidebar's width is the split's own state, not this
        // view's: a drag would otherwise re-run this body — and the
        // table update behind it — on every frame. See `LibrarySplit`.
        let _ = LibraryListTiming.libraryBody()
        LibrarySplit(sidebar: sidebar, content: rightPane)
        // No `minHeight`: `DeckLibrarySplit` frames this explicitly and
        // `DeckLibrarySplit` owns the floor (`DubLayout.libraryMinHeight`).
        // A minimum here would be reported and drawn even inside a
        // shorter frame, overflowing rather than clamping.
        .background(DubColor.surface0)
        .background(
            GeometryReader { proxy in
                Color.clear.preference(key: LibraryHeightKey.self, value: proxy.size.height)
            })
        .onPreferenceChange(LibraryHeightKey.self) { height in
            let rounded = height.rounded()
            if abs(rounded - libraryHeight) >= 1 { libraryHeight = rounded }
        }
        .onAppear { refreshColumnParseCaches() }
        .task { await runBenchIfAsked() }
        .onChange(of: columnWidthsStorage) { _ in refreshColumnParseCaches() }
        .onChange(of: visibleColumnsStorage) { _ in refreshColumnParseCaches() }
        // Camelot ↔ musical changes the Key *cells*, and the table
        // only reconfigures cells when the id list or the revision
        // moves. Without this the header relabelled to "KEY (♪)" and
        // every row underneath kept showing Camelot.
        .onChange(of: keyNotationMode) { _ in tracksContentRevision &+= 1 }
        .onChange(of: libraryModel.movingGridsShown) { _ in tracksContentRevision &+= 1 }
        // The on-deck markers. A load changes no row id, so the table
        // would keep the old gutter without a revision.
        .onChange(of: model.deckTrackIds) { _ in tracksContentRevision &+= 1 }
        .onChange(of: libraryModel.playedThisSession) { _ in tracksContentRevision &+= 1 }
        .onAppear {
            applyExtraColumns()
        }
        .onChange(of: visibleColumnsStorage) { _ in
            // The cells a row carries are chosen per library handle, so
            // switching a configurable column on means re-fetching the
            // page — the fixed fields alone can't answer for it. Only
            // then, though: hiding a built-in column or dragging the
            // header order about must not cost 5 000 rows of FFI.
            guard visibleColumns.compactMap(\.extraId) != orderedExtraColumnIds else { return }
            applyExtraColumns(preserveSelection: true)
        }
        .onChange(of: libraryModel.importedCrateMoves, perform: followImportedCrates)
        .onChange(of: selectedSource) { newSource in
            // Each list keeps the sort and filters the DJ left it with,
            // until Dub quits: coming back to a playlist sorted by BPM
            // finds it sorted by BPM (Daniel, 2026-11-22).
            sourceViews[shownSource] = SourceViewChoice(
                sortColumn: activeSortColumn, ascending: sortAscending, filter: filterState)
            shownSource = newSource
            let remembered = sourceViews[newSource]
            // Otherwise the default sort for the new source. The user can
            // still click any column header afterwards to override it.
            if let remembered {
                activeSortColumn = remembered.sortColumn
                sortAscending = remembered.ascending
                syncSortOrderFromHeader()
            } else if newSource.crateId != nil {
                // A crate opens in its manual order: sort by the `#`
                // column ascending. This is the only sort state that
                // enables drag-to-reorder; the user can click any
                // other header to view the crate sorted (drag then
                // disables) and click `#` to come back.
                activeSortColumn = .crateOrder
                sortAscending = true
                sortOrder = [
                    LibraryRowComparator(
                        field: KeyPathComparator(\LibraryTrack.crateOrderSortKey, order: .forward),
                        order: .forward)
                ]
            } else if newSource.preservesNaturalOrder {
                // Smart crates with a meaningful natural order
                // (Recently Played, Just Imported) start out
                // *unsorted* so the FFI's recency order survives.
                activeSortColumn = nil
                sortOrder = []
            } else {
                // `allTracks` falls back to title-ascending.
                activeSortColumn = .title
                sortAscending = true
                sortOrder = [
                    LibraryRowComparator(
                        field: KeyPathComparator(\LibraryTrack.titleSortKey, order: .forward),
                        order: .forward)
                ]
            }
            // A list seen for the first time starts unfiltered: another
            // list's selections are not values it has. `refreshTracks`
            // rebuilds the facets from the new `tracks`.
            filterState = remembered?.filter ?? LibraryFilterState()
            if newSource == .realRecords { model.refreshPastRips() }
            refreshTracks()
        }
        .onChange(of: model.ripPhase) { phase in
            // A rip that just committed is re-splittable from now on.
            if phase == .done && selectedSource == .realRecords {
                model.refreshPastRips()
                refreshTracks(preserveSelection: true)
            }
        }
        .onChange(of: libraryModel.libraryIsOpen) { _ in
            applyExtraColumns()
        }
        .onChange(of: libraryModel.libraryTrackCount) { _ in
            // Track count bumped → either an import just landed
            // or another window inserted rows. Refresh the visible
            // listing so the user sees the new rows immediately.
            // B-8 — preserve the user's highlighted row: the bump
            // can fire mid-session (background insert, another
            // window) and must not yank the selection the user is
            // about to Space-load. The rows the user sees haven't
            // moved; new rows just append.
            refreshTracks(preserveSelection: true)
        }
        .onChange(of: libraryTextSize) { _ in
            // Same rows, new size: the row host re-renders on a revision.
            tracksContentRevision &+= 1
        }
        .task(id: searchText) {
            // B-9 — debounce FTS5 queries: wait 250 ms after the
            // last keystroke before re-querying, so a fast-typed
            // word fires one query + one list rebuild instead of
            // one per character. Changing `searchText` cancels the
            // in-flight task automatically, so only the final
            // keystroke survives the sleep.
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled else { return }
            // A search ended by picking a list: that pick has fetched the
            // list already, and a second fetch here would drop the row
            // the DJ selected in the meantime.
            if searchClearedByPick {
                searchClearedByPick = false
                if searchText.isEmpty { return }
            }
            refreshTracks()
        }
        .onChange(of: libraryModel.analysisGeneration) { _ in
            // M11c.1 — a deck-load or batch analyze finished and
            // wrote at least one new grid. Re-fetch the current
            // listing so the BPM column lights up and the dim
            // overlay drops on the rows that just transitioned.
            // Preserve selection — the rows haven't moved, the
            // user shouldn't lose their Space-load target.
            refreshTracks(preserveSelection: true)
        }
        .onChange(of: libraryModel.libraryRowAnalysisUpdate) { update in
            guard let update else { return }
            applyAnalysisUpdate(update)
        }
        .onChange(of: libraryModel.revealTrackRequest) { request in
            guard let request else { return }
            revealMatch(request.trackId)
        }
        .onChange(of: libraryModel.searchFocusRequest) { _ in
            searchFocused = true
        }
        .onChange(of: libraryModel.browseRequest) { request in
            guard let request else { return }
            browse(next: request.next, extend: request.extend, steps: request.steps)
        }
        .onChange(of: libraryModel.matchReference) { _ in
            // The crate follows the playing track.
            if selectedSource == .matching { refreshTracks(preserveSelection: true) }
        }
        .onChange(of: libraryModel.matchWindow) { _ in
            if selectedSource == .matching { refreshTracks(preserveSelection: true) }
        }
        .onChange(of: libraryModel.sidebarRequest) { request in
            guard let request else { return }
            switch request.step {
            case .move(let next): walkSidebar(next: next, steps: request.steps)
            case .fold(let open): foldSidebar(open: open)
            }
        }
        .onChange(of: libraryModel.crateContentGeneration) { _ in
            // A crate's membership / order changed (add / remove /
            // reorder / delete). Only the currently-open crate view
            // needs to re-fetch; other sources are unaffected.
            guard selectedSource.crateId != nil else { return }
            refreshTracks(preserveSelection: true)
        }
        .onChange(of: libraryModel.rowAttributePatch) { patch in
            // v8 — a star rating or colour label changed. Patch that one
            // row, exactly as `applyAnalysisUpdate` does. This used to
            // call `refreshTracks(preserveSelection:)`, re-fetching every
            // row over FFI and rebuilding the whole table to repaint one
            // swatch — about a second of latency on a click.
            guard let patch else { return }
            applyRowAttributePatch(patch)
        }
        // M11d.6 round 3 — the previously-present
        // `.onChange(of: sortOrder) { _ in recomputeSortedTracks() }`
        // turned every sidebar swap into a **double** rootView
        // swap. The first one fires when `.onChange(of:
        // selectedSource)` flips `sortOrder` (resort the OLD
        // tracks buffer); the second fires ~50 ms later when the
        // FFI completes and `refreshTracks` lands the NEW rows.
        // Both swaps go through `NSHostingView.rootView = rows`
        // on a 5 000-row `LazyVStack`, which is the dominant
        // main-thread block on a sidebar click. We now call
        // `recomputeSortedTracks()` explicitly at every site
        // that mutates `sortOrder` WITHOUT a paired
        // `refreshTracks()` (the column-header sort toggles and
        // the hide-column path); the sidebar-swap path skips
        // the intermediate recompute and lets `refreshTracks`'s
        // own MainActor block do the single combined swap when
        // the new rows arrive.
        .onDrop(of: [.fileURL], delegate: LibraryDropDelegate(
            manualOrder: { false }, onImport: importDropped))
        .background {
            LibraryTextFocusDismissMonitor()
        }
        .sheet(isPresented: $showRelocateSheet) {
            RelocateSheet(model: model,
                          libraryModel: libraryModel,
                          isPresented: $showRelocateSheet)
        }
    }

    // MARK: - Sidebar

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 0) {
            sidebarHeader
            Divider().overlay(DubColor.divider)
            sidebarTree
        }
    }

    /// The sidebar's head is the search field.
    ///
    /// It was a `LIBRARY` caption with the track count on the right,
    /// above a full-width search bar in the pane beside it. Two rows of
    /// chrome for one field and one number: the count belongs next to
    /// the thing it counts (the All Tracks row states it), and search
    /// does not need the width of the window — it needs to be where
    /// your eye already is when you are looking for a record.
    private var sidebarHeader: some View {
        VStack(alignment: .leading, spacing: 0) {
            searchField
            if let caption = LibrarySearchGroups.caption(
                shown: sortedTrackIds, elsewhere: elsewhereIds,
                searching: !searchText.isEmpty, inCollection: selectedSource == .allTracks)
            {
                Text(caption)
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textTertiary)
                    .lineLimit(1)
                    .padding(.horizontal, DubSpacing.sm + 2)
                    .padding(.bottom, DubSpacing.sm)
            }
        }
    }

    private var searchField: some View {
        HStack(spacing: 4) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 11))
                .foregroundStyle(DubColor.textTertiary)
            // Per §8.5.4 a plain substring search, not a typeahead —
            // `onChange` per keystroke is fast enough on FTS5 to feel
            // like one in practice.
            TextField("Search", text: $searchText)
                .textFieldStyle(.plain)
                .font(DubFont.body)
                .focused($searchFocused)
            if !searchText.isEmpty {
                Button {
                    searchText = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(DubColor.textTertiary)
                }
                .buttonStyle(.plain)
                .help("Clear search")
            }
        }
        .padding(.horizontal, DubSpacing.sm)
        .padding(.vertical, 5)
        .background(DubColor.surface1)
        .clipShape(RoundedRectangle(cornerRadius: 4))
        .padding(.horizontal, DubSpacing.sm)
        .padding(.vertical, DubSpacing.sm)
        .background(DubColor.surface2)
    }

    /// The Library section's rows. Missing is there only while a track
    /// is missing, or while the list is still open after the last one
    /// was cleared.
    private var libraryEntries: [LibrarySource] {
        libraryModel.missingTrackCount > 0 || selectedSource == .missing
            ? [.allTracks, .missing] : [.allTracks]
    }

    private var sidebarTree: some View {
        ScrollViewReader { proxy in
            sidebarRows
                .onChange(of: sidebarScrollTarget) { target in
                    guard let target else { return }
                    sidebarScrollTarget = nil
                    // A folder opened for it has its rows a turn later.
                    DispatchQueue.main.async {
                        withAnimation(.easeOut(duration: 0.15)) {
                            proxy.scrollTo(target.row, anchor: target.centred ? .center : nil)
                        }
                    }
                }
        }
    }

    /// The row of the tree that stands for the list on screen: its own, or
    /// for a quick slot the playlist pinned there (Daniel, 2026-12-25).
    private var sidebarSelection: LibrarySource {
        guard case .favoriteSlot(let index) = selectedSource,
              let slot = libraryModel.favoriteSlots.first(where: { $0.slotIndex == index }),
              let id = slot.resolvedId
        else { return selectedSource }
        return slot.kind == "dub_crate" ? .dubCrate(id: id) : .importedCrate(id: id)
    }

    /// Unfold whatever hides the row of the list on screen, and bring the
    /// row into view: from outside the tree to its middle, so the folder
    /// it is in shows too; by the sidebar keys no further than needed.
    private func showInSidebar(centred: Bool) {
        let row = sidebarSelection
        fold { f in
            if case .importedCrate(let id) = row,
               let group = libraryModel.importedSources.first(where: { $0.crates.contains { $0.id == id } })
            {
                f.open(to: id, in: group.crates, kind: group.kind)
            } else {
                f.openSection(row.group)
            }
        }
        sidebarScrollTarget = SidebarScroll(row: row, centred: centred)
    }

    /// The imported playlist on screen has a new id: the same list under
    /// it, sorted and filtered as it was.
    private func followImportedCrates(_ moves: [Int64: Int64]) {
        for (old, new) in moves {
            sourceViews[.importedCrate(id: new)] = sourceViews.removeValue(forKey: .importedCrate(id: old))
        }
        guard case .importedCrate(let id) = selectedSource, let new = moves[id] else { return }
        sourceViews[.importedCrate(id: new)] = SourceViewChoice(
            sortColumn: activeSortColumn, ascending: sortAscending, filter: filterState)
        selectedSource = .importedCrate(id: new)
    }

    /// Lazy: an unfolded Apple Music library is a hundred-odd rows, each
    /// with its drag, and building them all for the fifteen in sight held
    /// every fold for up to 0.45 s (Daniel, 2026-12-26).
    private var sidebarRows: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                section(
                    heading: "Library",
                    entries: libraryEntries)
                section(
                    heading: "Smart Crates",
                    entries: [.matching, .recentlyPlayed, .sessionHistory, .justImported])
                dubCratesSection
                importedSourcesSection
                section(
                    heading: "Real Records",
                    entries: [.realRecords])
            }
            .padding(.vertical, DubSpacing.xs)
        }
    }

    @ViewBuilder
    private func section(heading: String, entries: [LibrarySource]) -> some View {
        let importable = heading.caseInsensitiveCompare("Library") == .orderedSame
        sectionHeading(heading)
            // Import lives here now rather than on a toolbar button —
            // see `importMenuItems`. On the LIBRARY heading and on the
            // All Tracks row beneath it, which are the two places you
            // would point at when you mean "the library".
            .contextMenu { if importable { importMenuItems } }
        if !folding.isSectionFolded(heading) {
            ForEach(entries) { entry in
                sidebarRow(entry)
                    .contextMenu { if entry == .allTracks { importMenuItems } }
                    .id(entry)
            }
        }
    }

    /// A section's heading, which folds it: the whole line is the target,
    /// as on the filter bar, with the chevron saying which way it is.
    /// `trailing` carries a heading's own button (Dub Crates' +), which
    /// keeps its click.
    private func sectionHeading<Trailing: View>(
        _ heading: String, @ViewBuilder trailing: () -> Trailing = { EmptyView() }
    ) -> some View {
        let folded = folding.isSectionFolded(heading)
        return HStack(spacing: DubSpacing.xs) {
            Image(systemName: folded ? "chevron.right" : "chevron.down")
                .font(.system(size: 8, weight: .semibold))
                .foregroundStyle(DubColor.textTertiary)
                .frame(width: 10)
            Text(heading.uppercased())
                .font(DubFont.caps)
                .tracking(1.0)
                .foregroundStyle(DubColor.textTertiary)
            Spacer(minLength: 0)
            trailing()
        }
        .padding(.leading, DubSpacing.lg - 12)
        .padding(.trailing, DubSpacing.lg)
        .padding(.top, DubSpacing.sm)
        .padding(.bottom, 2)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .onTapGesture { fold { $0.toggleSection(heading) } }
        .help(folded ? "Show \(heading)" : "Fold \(heading)")
        .accessibilityElement(children: .contain)
        .accessibilityAction(named: folded ? "Show \(heading)" : "Fold \(heading)") {
            fold { $0.toggleSection(heading) }
        }
    }

    // MARK: - Dub Crates section (M11d-next, PRD §8.5.1)

    /// The editable "Dub Crates" section: a header carrying a `+`
    /// create affordance, then one row per crate (dynamic from
    /// `libraryModel.crates`). Each row is a drop target for tracks,
    /// supports inline rename, and carries a Rename / Delete context
    /// menu. Empty-state shows a faint hint so the section never
    /// reads as broken when the user has no crates yet.
    @ViewBuilder
    private var dubCratesSection: some View {
        sectionHeading("Dub Crates") {
            Button {
                // A new crate opens the section, or its rename field
                // would be hidden.
                if folding.isSectionFolded("Dub Crates") { fold { $0.toggleSection("Dub Crates") } }
                createCrateAndRename()
            } label: {
                Image(systemName: "plus")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(DubColor.textSecondary)
            }
            .buttonStyle(.plain)
            .disabled(!libraryModel.libraryIsOpen)
            .help("New crate")
        }

        if folding.isSectionFolded("Dub Crates") {
            EmptyView()
        } else if libraryModel.crates.isEmpty {
            Text("No crates yet — drag tracks here.")
                .font(DubFont.micro)
                .foregroundStyle(DubColor.textPlaceholder)
                .padding(.horizontal, DubSpacing.lg)
                .padding(.vertical, DubSpacing.xs)
        } else {
            ForEach(libraryModel.crates, id: \.id) { crate in
                crateRow(crate).id(LibrarySource.dubCrate(id: crate.id))
            }
        }
    }

    private func crateRow(_ crate: LibraryCrate) -> some View {
        let source = LibrarySource.dubCrate(id: crate.id)
        let isSelected = sidebarSelection == source
        let isDropTarget = crateDropTargetId == crate.id
        let isRenaming = renamingCrateId == crate.id
        return HStack(spacing: DubSpacing.sm) {
            Self.arrowSlot
            Image(systemName: source.systemImage)
                .frame(width: 16)
                .foregroundStyle(isSelected ? DubColor.textPrimary : DubColor.textSecondary)
            if isRenaming {
                TextField("Crate name", text: $crateRenameText)
                    .textFieldStyle(.plain)
                    .libraryRowText()
                    .focused($crateRenameFocused)
                    .onSubmit { commitCrateRename(crate.id) }
                    .onExitCommand { cancelCrateRename() }
                    .onChange(of: crateRenameFocused) { focused in
                        if !focused && renamingCrateId == crate.id {
                            commitCrateRename(crate.id)
                        }
                    }
            } else {
                Text(crate.name)
                    .libraryRowText()
                    .foregroundStyle(DubColor.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
                Text("\(crate.trackCount)")
                    .font(LibraryRowLayout.smallFont)
                    .foregroundStyle(DubColor.textTertiary)
                    .monospacedDigit()
            }
        }
        .padding(.horizontal, DubSpacing.lg)
        .padding(.vertical, LibraryRowLayout.sidebarRowPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(isSelected ? DubColor.surface3 : Color.clear)
        .overlay {
            if isDropTarget {
                RoundedRectangle(cornerRadius: 4)
                    .stroke(DubColor.deckATint, lineWidth: 1.5)
                    .padding(.horizontal, DubSpacing.sm)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture {
            guard !isRenaming else { return }
            select(source)
        }
        // v8 — drag a crate onto a favourites slot (payload decoded in
        // `handleFavoriteDrop`).
        .onDrag {
            NSItemProvider(object: "dubcrate:\(crate.id)" as NSString)
        }
        .onDrop(of: [.fileURL], isTargeted: dropTargetBinding(for: crate.id)) { providers in
            handleCrateDrop(providers, crateId: crate.id)
        }
        .contextMenu {
            Button("Rename") { beginCrateRename(crate) }
            // PRD §8.6: making leaving easy is load-bearing, so it sits
            // on the crate itself rather than only in a menu bar.
            Button("Export As…") {
                LibraryExport.present(
                    library: model.library,
                    crateId: crate.id,
                    crateName: crate.name,
                    onError: { model.surfaceError($0) })
            }
            Divider()
            Button("Delete", role: .destructive) { confirmDeleteCrate(crate) }
        }
    }

    private func dropTargetBinding(for crateId: Int64) -> Binding<Bool> {
        Binding(
            get: { crateDropTargetId == crateId },
            set: { active in crateDropTargetId = active ? crateId : nil }
        )
    }

    // MARK: - Imported Sources section (Serato / Traktor / iTunes)

    /// The read-only "Imported Sources" section: one top-level row per
    /// imported source that has data, with its crate / playlist tree
    /// indented beneath. Hidden entirely when nothing is imported, so the
    /// sidebar doesn't carry a dead heading. Selecting a source row lists
    /// all of that source's tracks; selecting a crate lists that crate's
    /// members (read-only — no rename / drop / reorder, unlike Dub crates).
    @ViewBuilder
    private var importedSourcesSection: some View {
        if !libraryModel.importedSources.isEmpty {
            sectionHeading("Imported Sources")
            if !folding.isSectionFolded("Imported Sources") {
                ForEach(libraryModel.importedSources) { group in
                    importedSourceRow(group).id(LibrarySource.importedSource(kind: group.kind))
                    if !folding.isSourceFolded(group.kind) {
                        ForEach(
                            folding.visibleNodes(group.crates, kind: group.kind), id: \.crate.id
                        ) { node in
                            importedCrateRow(node, kind: group.kind)
                                .id(LibrarySource.importedCrate(id: node.crate.id))
                        }
                    }
                }
            }
        }
    }

    private func importedSourceRow(_ group: ImportedSourceGroup) -> some View {
        let source = LibrarySource.importedSource(kind: group.kind)
        let isCollapsed = folding.isSourceFolded(group.kind)
        // Only a source with playlists/crates has anything to collapse.
        let arrow: SidebarNodeRow.Arrow = group.crates.isEmpty ? .none : (isCollapsed ? .closed : .open)
        return SidebarNodeRow(
            source: source,
            icon: group.kind.systemImage,
            name: group.kind.label,
            count: "\(group.trackCount)",
            arrow: arrow,
            arrowHelp: isCollapsed ? "Show playlists" : "Hide playlists",
            foldKey: SidebarFolding.sourceKey(group.kind),
            leading: DubSpacing.lg,
            isSelected: sidebarSelection == source,
            textSize: CGFloat(libraryTextSize),
            onPick: { select(source) },
            onFold: { fold { $0.toggleSource(group.kind) } })
            .equatable()
            // Dub reads Apple Music's library at launch and on this, never on
            // its own while you play (Daniel, 2026-11-18).
            .contextMenu {
                if group.kind == .itunes {
                    Button {
                        model.reloadItunesLibrary()
                    } label: {
                        Label("Reload Apple Music Library", systemImage: "arrow.clockwise")
                    }
                    .disabled(libraryModel.libraryImportInProgress)
                }
                // Its grids, keys and cues stay in use; only the library
                // leaves the sidebar. Preferences ▸ Library brings it back.
                Button {
                    let showsIt = selectedSource == source
                        || group.crates.contains { sidebarSelection == .importedCrate(id: $0.id) }
                    if showsIt { select(.allTracks) }
                    model.setHiddenInSidebar(group.kind, hidden: true)
                } label: {
                    Label("Hide \(group.kind.label) Library", systemImage: "eye.slash")
                }
            }
    }

    private func importedCrateRow(_ node: SidebarFolding.Node, kind: ImportedSourceKind) -> some View {
        let crate = node.crate
        let source = LibrarySource.importedCrate(id: crate.id)
        let count = node.count
        return SidebarNodeRow(
            source: source,
            icon: node.hasChildren ? "folder" : "list.bullet",
            name: crate.name,
            count: "\(count.value)",
            countHelp: count.isPlaylists
                ? "\(count.value) playlist\(count.value == 1 ? "" : "s")"
                : "\(count.value) track\(count.value == 1 ? "" : "s")",
            // A folder folds, like its source; a playlist keeps the slot
            // empty so the icons line up.
            arrow: node.hasChildren ? (node.isOpen ? .open : .closed) : .none,
            arrowHelp: node.isOpen ? "Fold \(crate.name)" : "Show what's in \(crate.name)",
            foldKey: SidebarFolding.folderKey(kind, path: node.path),
            leading: DubSpacing.lg + CGFloat(node.depth + 1) * DubSpacing.md,
            isSelected: sidebarSelection == source,
            textSize: CGFloat(libraryTextSize),
            // v8 — drag an imported playlist onto a favourites slot.
            dragPayload: "importedcrate:\(crate.id)",
            // A click shows what is in the node — for a folder, every
            // track under it. Folding is the arrow's job alone; a click
            // on a folder used to fold it and show nothing (Daniel,
            // 2026-11-20).
            onPick: { select(source) },
            onFold: { fold { $0.toggleFolder(kind, path: node.path) } })
            .equatable()
    }

    /// The width a folding arrow takes, left empty on a row that has
    /// none. Every sidebar row starts with it, so icons and names stand
    /// in one column whether or not the row folds — rows with an arrow
    /// used to sit a step in from the rows without (Daniel, 2026-11-20).
    private static var arrowSlot: some View {
        Color.clear.frame(width: SidebarNodeRow.arrowWidth, height: 1)
    }

    private func sidebarRow(_ entry: LibrarySource) -> some View {
        // The library's size, on the row that *is* the library. It used
        // to sit in a `LIBRARY` header above the tree, where it was a
        // number floating next to a caption; here it reads as what it
        // is, and matches how every crate row already states its count.
        let counts = entry == .allTracks && libraryModel.libraryTrackCount > 0
        return SidebarNodeRow(
            source: entry,
            icon: entry.systemImage,
            name: entry.label,
            count: counts ? "\(libraryModel.libraryTrackCount)" : nil,
            countHelp: counts ? "Total tracks in library" : nil,
            leading: DubSpacing.lg,
            isSelected: entry == sidebarSelection && entry.isAvailable,
            isAvailable: entry.isAvailable,
            textSize: CGFloat(libraryTextSize),
            onPick: {
                if entry.isAvailable {
                    select(entry)
                } else {
                    searchFocused = false
                    NSApp.keyWindow?.makeFirstResponder(nil)
                }
            })
            .equatable()
    }

    /// Show a node's tracks: what a click on any sidebar row does.
    private func select(_ source: LibrarySource) {
        LibraryListTiming.picked()
        searchFocused = false
        NSApp.keyWindow?.makeFirstResponder(nil)
        openList(source)
    }

    /// Put a list on screen — the whole list. A search left in the box
    /// kept narrowing whatever was picked next, and with its matches from
    /// elsewhere underneath the picked playlist looked exactly like the
    /// search it replaced: "clicking on a playlist doesn't open the
    /// playlist, I have to remove the search first" (Daniel, 2026-12-06).
    /// So picking a list ends the search. The list already on screen,
    /// picked again, is fetched afresh here; any other is fetched by the
    /// change of source, and `refreshTracks` reads the box as it is now.
    private func openList(_ source: LibrarySource) {
        let hadSearch = !searchText.isEmpty
        if hadSearch {
            searchText = ""
            searchClearedByPick = true
        }
        if selectedSource != source {
            selectedSource = source
        } else if hadSearch {
            refreshTracks()
        }
    }

    // MARK: - Right pane (search + track list)

    private var rightPane: some View {
        VStack(spacing: 0) {
            if libraryModel.libraryIsOpen {
                favoritesStrip
                Divider().overlay(DubColor.divider)
            }
            // Under the quick slots and over all that changes with it, so
            // neither they nor the switch move when it is pressed.
            if selectedSource == .realRecords {
                RealRecordsCaption(shown: realRecords) { realRecords = $0 }
                Divider().overlay(DubColor.divider)
            }
            if showsSides {
                // A side is not a track: it has no fingerprint, no grid
                // and nothing to load on a deck, so it gets the pane
                // rather than being forced through the track table's
                // `LibraryTrack` column model.
                pastRipsPane
            } else {
                if showsFilterBar {
                    filterBar
                    Divider().overlay(DubColor.divider)
                }
                if selectedSource == .matching, let ref = libraryModel.matchReference {
                    matchingCaption(ref)
                    Divider().overlay(DubColor.divider)
                }
                trackListContainer
                    .overlay(alignment: .bottomTrailing) { statusTab }
            }
            // The past-rips pane has no track list to carry the status.
            if showsSides {
                Divider().overlay(DubColor.divider)
                footer
            }
        }
        .background(DubColor.surface0)
        .contentShape(Rectangle())
        .onTapGesture {
            searchFocused = false
            NSApp.keyWindow?.makeFirstResponder(nil)
        }
    }

    /// What the Matching crate matches against: the playing track, its
    /// key and tempo, and the window either side.
    private func matchingCaption(_ ref: MatchReference) -> some View {
        let name = [ref.title, ref.artist].compactMap { $0 }.joined(separator: " — ")
        let window = libraryModel.matchWindow
        let keys = ref.key.neighbours(within: window.keySteps).map(\.notation).joined(separator: " ")
        return HStack(spacing: DubSpacing.sm) {
            Text("MATCHING")
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(DubColor.textTertiary)
            Text(name.isEmpty ? "the playing track" : name)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textPrimary)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: DubSpacing.md)
            Text("\(keys) · \(Self.bpmFormat(ref.bpm - window.bpm))–\(Self.bpmFormat(ref.bpm + window.bpm)) BPM"
                 + (window.halfDouble ? " · ½× 2×" : "")
                 + (ref.pitched ? " · as pitched" : ""))
                .font(DubFont.micro)
                .monospacedDigit()
                .foregroundStyle(DubColor.textSecondary)
                .help("Keys within \(window.keySteps) step\(window.keySteps == 1 ? "" : "s") round the Camelot wheel and tempos within ±\(Self.bpmFormat(window.bpm)) BPM of the playing track (\(ref.key.notation), \(String(format: "%.1f", ref.bpm)) BPM). Preferences ▸ Browsing sets both.")
        }
        .padding(.horizontal, DubSpacing.lg)
        .padding(.vertical, DubSpacing.xs)
        .background(DubColor.surface1)
    }

    /// A tempo as the caption prints it: whole BPM, or one decimal when
    /// the window is a half.
    static func bpmFormat(_ bpm: Double) -> String {
        abs(bpm - bpm.rounded()) < 0.05 ? String(format: "%.0f", bpm) : String(format: "%.1f", bpm)
    }

    private var showsSides: Bool { selectedSource == .realRecords && realRecords == .sides }

    /// The sides behind Real Records: committed rips, each re-splittable
    /// from its archive. Re-split opens the side in the review panel
    /// in the column *above* this one — both are on screen at once —
    /// so it is gated on Prep mode, which is where that panel mounts
    /// and where auditioning may commandeer deck A.
    private var pastRipsPane: some View {
        RipPastSessionsPane(
            state: RipPastSessionsPaneState(
                sessions: libraryModel.pastRips,
                isLoading: libraryModel.pastRipsLoading,
                blockedReason: pastRipsBlockedReason),
            callbacks: RipPastSessionsPaneCallbacks(
                resplit: { session in model.resplitRip(sessionDir: session.sessionDir) },
                revealInFinder: { session in
                    NSWorkspace.shared.selectFile(
                        nil, inFileViewerRootedAtPath: session.sessionDir)
                }))
    }

    private var pastRipsBlockedReason: String? {
        if model.ripSession != nil {
            return "Finish the rip in progress before re-splitting another side."
        }
        if model.engineMode != .prep {
            // Offering a mode switch here would restart the audio
            // engine from a browser click, and the switch is itself
            // only honoured when vinyl recording is enabled — so say
            // what to do rather than doing it.
            return model.vinylRecordingEnabled
                ? "Switch to PREP to re-split a side."
                : "Turn on Preferences ▸ Recording ▸ Vinyl recording to re-split a side."
        }
        return nil
    }

    // MARK: - Favourites strip (v8)

    /// The fixed 8-slot quick-access strip above the track list. Drag a
    /// Dub crate or imported playlist from the sidebar onto a slot; click
    /// an occupied slot to load it; right-click → Clear.
    private var favoritesStrip: some View {
        HStack(spacing: DubSpacing.sm) {
            ForEach(0..<8, id: \.self) { index in
                favoriteSlotView(UInt32(index))
            }
        }
        .padding(.horizontal, DubSpacing.lg)
        .padding(.vertical, DubSpacing.xs)
        .background(DubColor.surface1)
    }

    @ViewBuilder
    private func favoriteSlotView(_ index: UInt32) -> some View {
        let slot = libraryModel.favoriteSlots.first { $0.slotIndex == index }
        let isSelected = selectedSource == .favoriteSlot(slot: index)
        let isDropTarget = favoriteDropTarget == index
        // A resolved-but-now-missing target (its source playlist vanished
        // on the last re-scan) renders dimmed.
        let stale = slot != nil && slot?.resolvedId == nil
        Button {
            if slot != nil {
                openList(.favoriteSlot(slot: index))
                showInSidebar(centred: true)
            }
        } label: {
            HStack(spacing: DubSpacing.xs) {
                Image(systemName: slot == nil ? "plus" : "star.fill")
                    .font(.system(size: 10))
                    .foregroundStyle(slot == nil ? DubColor.textTertiary : DubColor.deckATint)
                // Empty slots prompt the drag; occupied slots show the
                // pinned playlist name (dimmed when its target is gone).
                Text(slot?.label ?? "Drag a playlist")
                    .font(DubFont.micro)
                    .foregroundStyle(
                        (slot == nil || stale) ? DubColor.textTertiary : DubColor.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 4)
            .padding(.horizontal, DubSpacing.sm)
            .background(
                RoundedRectangle(cornerRadius: 4)
                    .fill(isSelected ? DubColor.surface3 : DubColor.surface2))
            .overlay(
                // A dashed border on empty slots signals "drop a playlist
                // here"; occupied / drop-hovered slots get a solid ring.
                RoundedRectangle(cornerRadius: 4)
                    .strokeBorder(
                        isDropTarget ? DubColor.deckATint : DubColor.divider,
                        style: StrokeStyle(
                            lineWidth: isDropTarget ? 1.5 : 1,
                            dash: (slot == nil && !isDropTarget) ? [3, 3] : [])))
        }
        .buttonStyle(.plain)
        .help(slotHelp(slot))
        .onDrop(of: [.text], isTargeted: favoriteDropBinding(index)) { providers in
            handleFavoriteDrop(providers, slot: index)
        }
        .contextMenu {
            if slot != nil {
                Button("Clear Slot") {
                    Task { await model.clearFavoriteSlot(slot: index) }
                }
            }
        }
    }

    private func slotHelp(_ slot: LibraryFavoriteSlot?) -> String {
        guard let slot else { return "Drag a crate or playlist here" }
        if slot.resolvedId == nil { return "\(slot.label) — source playlist no longer found" }
        return slot.label
    }

    private func favoriteDropBinding(_ index: UInt32) -> Binding<Bool> {
        Binding(
            get: { favoriteDropTarget == index },
            set: { isTargeted in favoriteDropTarget = isTargeted ? index : nil })
    }

    /// Decode the dragged sidebar payload (`dubcrate:<id>` /
    /// `importedcrate:<id>`) and pin it to `slot`.
    private func handleFavoriteDrop(_ providers: [NSItemProvider], slot: UInt32) -> Bool {
        guard let provider = providers.first else { return false }
        _ = provider.loadObject(ofClass: NSString.self) { obj, _ in
            guard let payload = obj as? String else { return }
            Task { @MainActor in
                if payload.hasPrefix("dubcrate:"),
                    let id = Int64(payload.dropFirst("dubcrate:".count))
                {
                    await model.setFavoriteDubCrate(slot: slot, crateId: id)
                } else if payload.hasPrefix("importedcrate:"),
                    let id = Int64(payload.dropFirst("importedcrate:".count))
                {
                    await model.setFavoriteImportedCrate(slot: slot, importedCrateId: id)
                }
            }
        }
        return true
    }

    /// The import actions, as menu content.
    ///
    /// They used to be a toolbar button in the track pane's top-right.
    /// Importing is a thing you do *to* the library, not to whatever
    /// list happens to be showing, so they live on the right-click of
    /// the sidebar's Library and All Tracks rows instead — where the
    /// thing being imported into actually is.
    @ViewBuilder
    var importMenuItems: some View {
            // A titled section: a bare list of "Folder… / Serato… /
            // Traktor…" in a context menu does not say what it will do
            // with them.
            Text("Import")
            Divider()
            Button {
                presentImportFolderPicker()
            } label: {
                Label("Folder…", systemImage: "folder")
            }
            Divider()
            Button {
                presentImportedSourcePicker(.serato)
            } label: {
                Label("Serato Library…", systemImage: ImportedSourceKind.serato.systemImage)
            }
            Button {
                presentImportedSourcePicker(.traktor)
            } label: {
                Label("Traktor collection.nml…", systemImage: ImportedSourceKind.traktor.systemImage)
            }
            Button {
                presentImportedSourcePicker(.rekordbox)
            } label: {
                Label("rekordbox.xml…", systemImage: ImportedSourceKind.rekordbox.systemImage)
            }
            Button {
                presentImportedSourcePicker(.itunes)
            } label: {
                Label("iTunes Library.xml…", systemImage: ImportedSourceKind.itunes.systemImage)
            }
    }

    private var filterBar: some View {
        VStack(spacing: 0) {
            // The whole line folds and unfolds the bar, not just the
            // chevron and the word: those were a hard target (rig,
            // 2026-11-15). Clear and the box picker are buttons of their
            // own and keep their clicks.
            HStack(spacing: DubSpacing.sm) {
                HStack(spacing: DubSpacing.xs) {
                    Image(systemName: filterBarCollapsed ? "chevron.right" : "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(DubColor.textSecondary)
                    Text("FILTER")
                        .font(DubFont.caps)
                        .foregroundStyle(
                            filterState.isActive ? DubColor.deckATint : DubColor.textTertiary)
                }
                if filterState.isActive {
                    Button {
                        filterState.reset()
                        applyFilterChange()
                    } label: {
                        Text("Clear")
                            .font(DubFont.micro)
                            .foregroundStyle(DubColor.deckATint)
                    }
                    .buttonStyle(.plain)
                }
                // Folded, the line says what the list is filtered by —
                // "Clear" alone did not.
                if filterBarCollapsed, filterState.isActive {
                    Text(filterSummary)
                        .font(DubFont.micro)
                        .foregroundStyle(DubColor.textSecondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(filterSummary)
                }
                Spacer(minLength: DubSpacing.sm)
                filterBoxPicker
            }
            .padding(.horizontal, DubSpacing.lg)
            .padding(.vertical, 6)
            .contentShape(Rectangle())
            .onTapGesture { filterBarCollapsed.toggle() }
            .accessibilityElement(children: .contain)
            .accessibilityAction(named: filterBarCollapsed ? "Open filter" : "Fold filter") {
                filterBarCollapsed.toggle()
            }
            // Built once and kept while folded, at zero height: opening
            // the bar is then a frame change. Built on every open, it
            // cost ~105 ms per toggle — six scroll views and every value
            // row made and torn down (sampled, 2026-11-15).
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(alignment: .top, spacing: DubSpacing.sm) {
                    ForEach(enabledFilterFields) { field in
                        filterBox(field)
                    }
                }
                .padding(.horizontal, DubSpacing.lg)
                .padding(.bottom, DubSpacing.xs)
            }
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(key: LibraryFilterBarWidthKey.self, value: proxy.size.width)
                })
            .onPreferenceChange(LibraryFilterBarWidthKey.self) { filterBarWidth = $0 }
            .frame(height: filterBarCollapsed ? 0 : nil)
            .clipped()
            .opacity(filterBarCollapsed ? 0 : 1)
            .allowsHitTesting(!filterBarCollapsed)
            .accessibilityHidden(filterBarCollapsed)
        }
        .background(DubColor.surface1)
    }

    /// What the boxes list: the values in the list on screen, and nothing
    /// while the bar is folded.
    ///
    /// The boxes are kept while folded (see `filterBar`), and they used to
    /// be kept current too: every list that arrived gave five boxes new
    /// rows and new widths, out of sight. That was the largest single
    /// part of the wait after a click on a playlist — some 290 ms of
    /// 700, with the bar folded (`LibraryBench`, 2026-11-20). Folded,
    /// they now hold nothing and a new list changes nothing in them;
    /// opening the bar fills them.
    private var boxFacets: [LibraryFilterField: [LibraryFacetValue]] {
        filterBarCollapsed ? [:] : facets
    }
    private var boxBpmFacet: [LibraryBpmBucketCount] {
        filterBarCollapsed ? [] : bpmBucketFacet
    }

    /// The active filters in one line, in the bar's box order.
    private var filterSummary: String {
        LibraryFilterSummary.text(enabledFilterFields.compactMap { field -> (field: String, values: [String])? in
            switch field.kind {
            case .categorical:
                let picked = filterState.categorical[field] ?? []
                guard !picked.isEmpty else { return nil }
                return (field.headerLabel, picked.map { $0 ?? "(none)" }.sorted())
            case .bpmBuckets:
                guard !filterState.bpmBuckets.isEmpty else { return nil }
                return (field.headerLabel, filterState.bpmBuckets.sorted { $0.lo < $1.lo }.map(\.label))
            case .ratingThreshold:
                return filterState.ratingThreshold.map { (field.headerLabel, ["≥ \($0)★"]) }
            }
        })
    }

    private func filterBox(_ field: LibraryFilterField) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: DubSpacing.xs) {
                Text(field.headerLabel.uppercased())
                    .font(DubFont.caps)
                    .foregroundStyle(DubColor.textSecondary)
                Spacer(minLength: 0)
                if filterBoxHasSelection(field) {
                    Button {
                        clearFilterBox(field)
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: LibraryFilterBoxWidth.glyphSize))
                            .foregroundStyle(DubColor.textTertiary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, DubSpacing.sm)
            .padding(.vertical, 4)
            Divider().overlay(DubColor.divider)
            filterBoxBody(field)
        }
        .frame(
            width: filterBoxWidth(field),
            height: LibraryFilterBoxHeight.height(libraryHeight: libraryHeight > 0 ? libraryHeight : nil),
            alignment: .top)
        .background(RoundedRectangle(cornerRadius: 4).fill(DubColor.surface2))
        .overlay(RoundedRectangle(cornerRadius: 4).stroke(DubColor.divider, lineWidth: 1))
    }

    /// The box's width, from what is actually in it. Recomputed when the
    /// facets change — the values cascade as other boxes are ticked, so
    /// a box narrows once its list does.
    private func filterBoxWidth(_ field: LibraryFilterField) -> CGFloat {
        let ceiling = LibraryFilterBoxWidth.ceiling(barWidth: filterBarWidth > 0 ? filterBarWidth : nil)
        switch field.kind {
        case .categorical:
            let values = boxFacets[field] ?? []
            return LibraryFilterBoxWidth.width(
                header: field.headerLabel,
                labels: values.map { $0.value ?? "(none)" },
                counts: values.map(\.count),
                hasSwatch: field == .color,
                maxWidth: ceiling)
        case .bpmBuckets:
            return LibraryFilterBoxWidth.width(
                header: field.headerLabel,
                labels: boxBpmFacet.map(\.bucket.label),
                counts: boxBpmFacet.map(\.count),
                hasSwatch: false,
                maxWidth: ceiling)
        case .ratingThreshold:
            // Five stars and "Any rating" — no list to measure, and the
            // floor already clears both.
            return DubLayout.libraryFilterBoxMinWidth
        }
    }

    @ViewBuilder
    private func filterBoxBody(_ field: LibraryFilterField) -> some View {
        switch field.kind {
        case .categorical:
            filterValueList(field)
        case .bpmBuckets:
            bpmBucketList()
        case .ratingThreshold:
            ratingThresholdControl()
        }
    }

    @ViewBuilder
    private func filterValueList(_ field: LibraryFilterField) -> some View {
        let values = boxFacets[field] ?? []
        if values.isEmpty {
            Text("—")
                .font(DubFont.body)
                .foregroundStyle(DubColor.textTertiary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView(showsIndicators: true) {
                // Lazy: a box shows six rows of a list that can run to
                // hundreds (COMMENT), and only those need building.
                LazyVStack(spacing: 0) {
                    ForEach(values) { fv in
                        let selected = filterState.categorical[field]?.contains(fv.value) ?? false
                        filterValueRow(
                            label: fv.value ?? "(none)",
                            count: fv.count,
                            selected: selected,
                            swatch: field == .color ? DubColor.trackLabel(fv.value) : nil,
                            dim: fv.value == nil
                        ) {
                            toggleCategorical(field, fv.value)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func bpmBucketList() -> some View {
        if boxBpmFacet.isEmpty {
            Text("No BPM")
                .font(DubFont.body)
                .foregroundStyle(DubColor.textTertiary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView(showsIndicators: true) {
                // Lazy: a box shows six rows of a list that can run to
                // hundreds (COMMENT), and only those need building.
                LazyVStack(spacing: 0) {
                    ForEach(boxBpmFacet) { row in
                        filterValueRow(
                            label: row.bucket.label,
                            count: row.count,
                            selected: filterState.bpmBuckets.contains(row.bucket),
                            swatch: nil,
                            dim: false
                        ) {
                            toggleBpmBucket(row.bucket)
                        }
                    }
                }
            }
        }
    }

    private func ratingThresholdControl() -> some View {
        VStack(alignment: .leading, spacing: DubSpacing.xs) {
            Text(filterState.ratingThreshold.map { "≥ \($0) stars" } ?? "Any rating")
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
            HStack(spacing: 2) {
                ForEach(1..<6, id: \.self) { star in
                    let n = Int32(star)
                    Button {
                        filterState.ratingThreshold = (filterState.ratingThreshold == n) ? nil : n
                        applyFilterChange()
                    } label: {
                        Image(systemName: n <= (filterState.ratingThreshold ?? 0) ? "star.fill" : "star")
                            .font(.system(size: 18))
                            .foregroundStyle(
                                n <= (filterState.ratingThreshold ?? 0)
                                    ? DubColor.stateTentative : DubColor.textTertiary)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .padding(DubSpacing.sm)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func filterValueRow(
        label: String,
        count: Int,
        selected: Bool,
        swatch: Color?,
        dim: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: DubSpacing.xs) {
                Image(systemName: selected ? "checkmark.square.fill" : "square")
                    .font(.system(size: LibraryFilterBoxWidth.glyphSize))
                    .foregroundStyle(selected ? DubColor.deckATint : DubColor.textTertiary)
                if let swatch {
                    RoundedRectangle(cornerRadius: 2).fill(swatch)
                        .frame(width: LibraryFilterBoxWidth.glyphSize, height: LibraryFilterBoxWidth.glyphSize)
                }
                Text(label)
                    .font(DubFont.body)
                    .foregroundStyle(dim ? DubColor.textTertiary : DubColor.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 2)
                Text("\(count)")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textTertiary)
                    .monospacedDigit()
            }
            .padding(.horizontal, DubSpacing.sm)
            .padding(.vertical, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? DubColor.surface3 : Color.clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    // MARK: - Filter bar actions + picker (v8)

    private func filterBoxHasSelection(_ field: LibraryFilterField) -> Bool {
        switch field.kind {
        case .categorical: return !(filterState.categorical[field]?.isEmpty ?? true)
        case .bpmBuckets: return !filterState.bpmBuckets.isEmpty
        case .ratingThreshold: return filterState.ratingThreshold != nil
        }
    }

    private func clearFilterBox(_ field: LibraryFilterField) {
        switch field.kind {
        case .categorical: filterState.categorical[field] = []
        case .bpmBuckets: filterState.bpmBuckets = []
        case .ratingThreshold: filterState.ratingThreshold = nil
        }
        applyFilterChange()
    }

    private func toggleCategorical(_ field: LibraryFilterField, _ value: String?) {
        var set = filterState.categorical[field] ?? []
        if set.contains(value) { set.remove(value) } else { set.insert(value) }
        filterState.categorical[field] = set
        applyFilterChange()
    }

    private func toggleBpmBucket(_ bucket: BpmBucket) {
        if filterState.bpmBuckets.contains(bucket) {
            filterState.bpmBuckets.remove(bucket)
        } else {
            filterState.bpmBuckets.insert(bucket)
        }
        applyFilterChange()
    }

    /// The "+" menu that toggles which filter boxes are shown, grouped by
    /// category — mirrors the column-visibility picker.
    private var filterBoxPicker: some View {
        Menu {
            ForEach(filterPickerCategories, id: \.self) { category in
                Section(category) {
                    ForEach(
                        LibraryFilterField.configurable.filter { $0.pickerCategory == category }
                    ) { field in
                        Toggle(field.headerLabel, isOn: filterBoxBinding(field))
                    }
                }
            }
        } label: {
            Image(systemName: "plus.circle")
                .font(.system(size: 11))
                .foregroundStyle(DubColor.textSecondary)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
    }

    private var filterPickerCategories: [String] {
        var seen = Set<String>()
        return LibraryFilterField.configurable
            .map(\.pickerCategory)
            .filter { seen.insert($0).inserted }
    }

    private func filterBoxBinding(_ field: LibraryFilterField) -> Binding<Bool> {
        Binding(
            get: { enabledFilterFields.contains(field) },
            set: { setFilterBoxEnabled(field, enabled: $0) })
    }

    private func setFilterBoxEnabled(_ field: LibraryFilterField, enabled: Bool) {
        var fields = enabledFilterFields
        if enabled {
            if !fields.contains(field) { fields.append(field) }
        } else {
            fields.removeAll { $0 == field }
            // Drop the removed box's selection so it stops filtering.
            filterState.categorical[field] = nil
            if field == .bpm { filterState.bpmBuckets = [] }
            if field == .rating { filterState.ratingThreshold = nil }
        }
        filterBoxesStorage = fields.map(\.rawValue).joined(separator: ",")
        applyFilterChange()
    }

    @ViewBuilder
    private var trackListContainer: some View {
        if !libraryModel.libraryIsOpen {
            placeholderPane(
                title: "Preparing library…",
                subtitle: "The library will be ready in a moment.")
        } else if isLoading && tracks.isEmpty {
            placeholderPane(
                title: "Loading…",
                subtitle: nil)
        } else if tracks.isEmpty {
            placeholderPane(
                title: emptyTitle,
                subtitle: emptySubtitle)
        } else if sortedTracks.isEmpty && filterState.isActive {
            // The view has tracks but the active filters hide them all.
            VStack(spacing: DubSpacing.sm) {
                Spacer()
                Text("No tracks match the active filters")
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textSecondary)
                Button {
                    filterState.reset()
                    applyFilterChange()
                } label: {
                    Text("Clear filters")
                        .font(DubFont.body)
                        .foregroundStyle(DubColor.deckATint)
                }
                .buttonStyle(.plain)
                Spacer()
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            trackList
        }
    }

    /// Sorted track buffer for the SwiftUI `Table`. Sort happens
    /// client-side against the in-memory `tracks` snapshot
    /// (~5 000 rows fits comfortably; M11d.4 paging swaps this
    /// for an FFI `listTracksSorted` round-trip when the buffer
    /// exceeds the page size). Client-side sort gives instant
    /// header-click feedback — the FFI is reserved for the
    /// initial fetch + page boundaries.
    ///
    /// Memoised in `@State` and refreshed via
    /// `recomputeSortedTracks(...)` whenever `tracks` or
    /// `sortOrder` changes. Pre-memoisation this was a computed
    /// property that re-sorted on every body re-eval — and was
    /// read three times per re-eval by the SwiftUI row stack that
    /// the `NSTableView` replaced. With 5 000 rows under a
    /// non-empty comparator
    /// that's ~3–6 ms of pure CPU sort cost the LibraryView body
    /// had to pay every time the user clicked a row (state
    /// changes → SwiftUI body invalidation → triple-sort), which
    /// stretched the main-runloop tick wide enough to make the
    /// playing waveform skip a vsync.
    @State private var sortedTracks: [LibraryTrack] = []

    /// Memoised cache of `sortedTracks.map(\.id)`. Used by the
    /// crate-reorder and reveal paths, which need the visible row
    /// order without re-deriving it. Refreshed alongside
    /// `sortedTracks` in `recomputeSortedTracks()`. Same
    /// motivation as `sortedTracks`'s memoisation — avoids a
    /// 5 000-element `[String]` allocation per body re-eval that
    /// was visible in the main-thread cost of every library
    /// click.
    @State private var sortedTrackIds: [String] = []

    /// Scrollable track list. Uses a full-row `onTapGesture` +
    /// AppKit `onDrag` row pattern because SwiftUI `Table` was dropping ~4/5
    /// clicks and turning drags outside the Title column into
    /// arrow-key-style selection changes.
    private var trackList: some View {
        VStack(spacing: 0) {
            LibraryTable(
                tracks: sortedTracks,
                columns: tableColumnSpecs,
                rowSelection: rowSelection,
                contentRevision: tracksContentRevision,
                rowState: { rowState(for: $0) },
                rowActions: { rowActions(for: $0) },
                scrollToTrackId: keyboardScrollTarget,
                dividerAboveTrackId: LibrarySearchGroups.firstElsewhere(
                    sortedTracks, elsewhere: elsewhereIds),
                callbacks: LibraryTableCallbacks(
                    onToggleSort: { field in toggleSort(field) },
                    onColumnResized: { field, width in
                        persistColumnWidth(field, to: width)
                    },
                    onColumnsReordered: { order in
                        // The `#` column is injected at render time and
                        // is not part of the persisted set.
                        persistColumnOrder(order.filter { $0 != .crateOrder })
                    },
                    onSelectionChanged: syncModelPrimarySelection,
                    dragURL: { libraryDragURL(for: $0) },
                    crateReorderEnabled: { isCrateManualOrder },
                    onCrateReorder: { ids, slot in
                        performCrateReorder(draggedIds: ids, toSlot: slot)
                    },
                    menuForRow: { row in
                        guard sortedTracks.indices.contains(row) else { return nil }
                        return rowMenu(for: sortedTracks[row])
                    },
                    menuForHeader: { columnMenu() },
                    onScrollHandled: { keyboardScrollTarget = nil }))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        // Clicks, ⇧/⌘-click range and toggle, and ↑/↓ are all
        // `NSTableView`'s own, as first responder.
        //
        // There is no `.onChange(of:)` on the selection: it lives on
        // `rowSelection`, a non-observed class reference, so
        // `LibraryView.body` never re-evaluates on a selection change
        // and `.onChange` would never fire. The table's
        // `onSelectionChanged` callback drives
        // `syncModelPrimarySelection()` instead, and the remaining
        // write sites (`navigateToSibling`, `completeReveal`,
        // `refreshTracks`) call it explicitly, so the model-side
        // `librarySelection` stays in lock-step.
        .onDrop(of: [.fileURL], delegate: LibraryDropDelegate(
            manualOrder: { isCrateManualOrder }, onImport: importDropped,
            onMoveToEnd: { ids in performCrateReorder(draggedIds: ids, toSlot: sortedTrackIds.count) }))
    }

    /// The table's columns: the pinned indicator gutter, then the
    /// displayed set at their committed widths and sort state.
    private var tableColumnSpecs: [LibraryTableColumnSpec] {
        displayedColumns.map { field in
            LibraryTableColumnSpec(
                field: field,
                title: field == .key ? keyColumnHeader : field.headerLabel,
                width: storedColumnWidth(field),
                isSortActive: activeSortColumn == field,
                sortAscending: sortAscending,
                // `#` is the crate's manual order; resizing or moving
                // it would be meaningless.
                isPinned: field == .crateOrder)
        }
    }

    /// Build the header's column picker. Read fresh on every popup so
    /// the checkmarks match the live column set — the same contract as
    /// `rowMenu(for:)`.
    private func columnMenu() -> NSMenu {
        let builder = columnMenuBuilder
        builder.visibleColumns = visibleColumns
        builder.keyNotationIsCamelot = keyNotationMode == .camelot
        builder.onSetVisibility = { field, visible in
            setColumnVisibility(field, visible: visible)
        }
        builder.onToggleKeyNotation = { keyNotationMode = keyNotationMode.toggled }
        return builder.menu()
    }

    /// Build the right-click menu for one row. The builder reads the
    /// live selection so a multi-select label is correct at click time.
    private func rowMenu(for track: LibraryTrack) -> NSMenu {
        let builder = rowMenuBuilder
        builder.tracks = sortedTracks
        builder.selectedTrackIds = rowSelection.selectedTrackIds
        builder.analysisBatchInProgress = libraryModel.analysisBatchTotal > 0
        builder.onAnalyzeRequested = { ids in
            Task { @MainActor in await model.analyzeTracks(ids) }
        }
        builder.onSetGridLocked = { trackId, locked in
            Task { @MainActor in
                await model.setGridLocked(trackId: trackId, locked: locked)
            }
        }
        if model.followChoiceOffered {
            let library = model.library
            builder.gridFollowWord = { trackId in
                (try? library.gridFollow(trackId: trackId)) ?? nil
            }
            builder.onSetGridFollow = { trackId, follow in
                Task { @MainActor in
                    await model.setGridFollow(trackId: trackId, follow: follow)
                }
            }
        } else {
            builder.gridFollowWord = nil
            builder.onSetGridFollow = nil
        }
        builder.onRemoveMissing = selectedSource == .missing
            ? { ids in confirmRemoveMissing(ids) } : nil
        builder.crateId = selectedSource.crateId
        builder.onCrateRemove = { ids in
            guard let crateId = selectedSource.crateId else { return }
            for id in ids { model.removeTrackFromCrate(crateId, trackId: id) }
        }
        // Offered only in manual order, mirroring the drag-reorder
        // gate: with a foreign column sort active, "Move Up" would not
        // map to a persistent position.
        builder.onCrateMove = isCrateManualOrder
            ? { trackId, move in
                guard let crateId = selectedSource.crateId else { return }
                let reordered = reorderedCrateIds(
                    moving: trackId, move: move, current: sortedTrackIds)
                model.setCrateOrder(crateId, orderedTrackIds: reordered)
            }
            : nil
        return builder.menu(for: track)
    }

    /// User-ordered visible columns. Artist + Title are always present
    /// but may be swapped relative to each other (PRD §8.5.3.1).
    ///
    /// Memoised: `displayedColumns` drives the per-row `ForEach`, so
    /// the uncached parse below ran once per *row*. See
    /// `columnParseCaches`.
    private var visibleColumns: [LibraryColumnField] {
        visibleColumnsCache ?? computeVisibleColumns()
    }

    private func computeVisibleColumns() -> [LibraryColumnField] {
        let raw = visibleColumnsStorage
            .split(separator: ",")
            .map { String($0).trimmingCharacters(in: .whitespaces) }
        var parsed = raw.compactMap { LibraryColumnField(rawValue: $0) }
        if parsed.isEmpty {
            parsed = LibraryColumnField.fixedPrefix + LibraryColumnField.defaultTrailing
        }
        // Migrate older trailing-only storage (`duration,bpm,…`).
        if !parsed.contains(.artist) || !parsed.contains(.title) {
            parsed = LibraryColumnField.fixedPrefix + parsed.filter { !$0.isFixed }
        }
        var seen = Set<String>()
        parsed = parsed.filter { seen.insert($0.rawValue).inserted }
        for fixed in LibraryColumnField.fixedPrefix where !parsed.contains(fixed) {
            parsed.insert(fixed, at: 0)
        }
        return parsed
    }

    /// `true` while a manual Dub crate is the selected source.
    private var isCrateView: Bool { selectedSource.crateId != nil }

    /// Columns actually rendered. A crate view pins the `#`
    /// (manual-order) column ahead of the user-configurable set;
    /// every other source renders `visibleColumns` unchanged. Kept
    /// separate from `visibleColumns` so the `#` column never leaks
    /// into the persisted column order / picker / header-reorder
    /// machinery.
    private var displayedColumns: [LibraryColumnField] {
        isCrateView ? [.crateOrder] + visibleColumns : visibleColumns
    }

    /// `true` when the open crate is showing its manual order — i.e.
    /// no foreign column sort is active. Manual order is the only
    /// state where drag-to-reorder has a persistent meaning, so this
    /// gates both the reorder drag payload and the drop targets.
    /// Both the explicit `#`-ascending sort and the unsorted FFI
    /// order (`activeSortColumn == nil`) count as manual order; they
    /// render identically because `crateOrdinal` is dense `0..n`.
    private var isCrateManualOrder: Bool {
        guard isCrateView else { return false }
        // v8: drag-to-reorder operates on the visible (filtered) ids; a
        // reorder over a partial list would drop hidden rows, so disable
        // it while a filter is active.
        if filterState.isActive { return false }
        // A search shows part of the crate, and rows from outside it.
        if !searchText.isEmpty { return false }
        if activeSortColumn == nil { return true }
        return activeSortColumn == .crateOrder && sortAscending
    }

    private func persistColumnOrder(_ columns: [LibraryColumnField]) {
        var cols = columns
        for fixed in LibraryColumnField.fixedPrefix where !cols.contains(fixed) {
            cols.insert(fixed, at: 0)
        }
        visibleColumnsStorage = cols.map(\.rawValue).joined(separator: ",")
    }

    private func setColumnVisibility(_ field: LibraryColumnField, visible: Bool) {
        guard !field.isFixed else { return }
        var cols = visibleColumns
        let isVisible = cols.contains(field)
        if visible {
            guard !isVisible else { return }
            cols.append(field)
            persistColumnOrder(cols)
        } else {
            let removable = cols.filter { !$0.isFixed }
            guard isVisible, removable.count > 1 else { return }
            cols.removeAll { $0 == field }
            if activeSortColumn == field {
                activeSortColumn = nil
                sortOrder = []
                // Replaces the removed `.onChange(of: sortOrder)`
                // handler — see the comment block at the
                // `selectedSource` onChange for why we route the
                // resort manually now.
                recomputeSortedTracks()
            }
            persistColumnOrder(cols)
        }
    }

    private func toggleSort(_ column: LibraryColumnField) {
        if activeSortColumn == column {
            if sortAscending {
                sortAscending = false
            } else {
                activeSortColumn = nil
                sortAscending = true
                sortOrder = []
            }
        } else {
            activeSortColumn = column
            sortAscending = true
        }
        if activeSortColumn != nil {
            syncSortOrderFromHeader()
        }
        // M11d.6 round 3 — replaces the removed
        // `.onChange(of: sortOrder)` handler. Refresh
        // `sortedTracks` / `sortedTrackIds` exactly once on the
        // tick the user clicked the header, instead of as a
        // side effect of the SwiftUI observation chain (which
        // also fired on sidebar swaps and caused the
        // double rootView swap).
        recomputeSortedTracks()
    }

    private func syncSortOrderFromHeader() {
        guard let column = activeSortColumn else {
            sortOrder = []
            return
        }
        let order: SortOrder = sortAscending ? .forward : .reverse
        switch column {
        case .extra(let id):
            // A column whose cells aren't loaded yet (the set changed
            // but the rows haven't come back) sorts by nothing rather
            // than by a stale index.
            guard let index = extraColumnIndex[id],
                let info = LibraryColumnCatalog.shared.info(for: id)
            else {
                sortOrder = []
                return
            }
            sortOrder = [
                LibraryRowComparator(
                    extraIndex: index, numeric: info.kind.isNumeric, order: order)
            ]
        case .crateOrder:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.crateOrderSortKey, order: order), column: .crateOrder, order: order)
            ]
        case .artist:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.artistSortKey, order: order), column: .artist, order: order)
            ]
        case .title:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.titleSortKey, order: order), column: .title, order: order)
            ]
        case .duration:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.durationSortKey, order: order), column: .duration, order: order)
            ]
        case .bpm:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.bpmSortKey, order: order), column: .bpm, order: order)
            ]
        case .album:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.albumSortKey, order: order), column: .album, order: order)
            ]
        case .genre:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.genreSortKey, order: order), column: .genre, order: order)
            ]
        case .year:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.yearSortKey, order: order), column: .year, order: order)
            ]
        case .key:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.keySortKey, order: order), column: .key, order: order)
            ]
        case .comment:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.commentSortKey, order: order), column: .comment, order: order)
            ]
        case .versionTokens:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.versionTokensSortKey, order: order), column: .versionTokens, order: order)
            ]
        case .source:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.sourceSortKey, order: order), column: .source, order: order)
            ]
        case .composer:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.composerSortKey, order: order), column: .composer, order: order)
            ]
        case .trackNumber:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.trackNumberSortKey, order: order), column: .trackNumber, order: order)
            ]
        case .rating:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.ratingSortKey, order: order), column: .rating, order: order)
            ]
        case .color:
            sortOrder = [
                LibraryRowComparator(
                    field: KeyPathComparator(\.colorSortKey, order: order), column: .color, order: order)
            ]
        }
    }

    private func defaultColumnWidth(_ field: LibraryColumnField) -> CGFloat {
        switch field {
        case .crateOrder: return 40
        case .artist: return 120
        case .title: return 180
        case .duration: return 52
        case .bpm: return 56
        case .year: return 48
        // Wide enough for "KEY · CAMELOT" — the header names the notation
        // (U-17).
        case .key: return 104
        case .comment, .album, .genre, .versionTokens, .source: return 140
        case .composer: return 120
        case .trackNumber: return 52
        case .rating: return 92
        case .color: return 44
        case .extra(let id):
            switch LibraryColumnCatalog.shared.info(for: id)?.kind {
            case .flag: return 56
            case .bpm, .integer, .real: return 72
            case .timestamp: return 88
            case .bytes: return 76
            default: return 140
            }
        }
    }

    /// Memoised: applied to every cell, so the uncached decode below
    /// ran once per *cell*. See `columnParseCaches`.
    private var parsedColumnWidths: [String: CGFloat] {
        columnWidthCache ?? computeParsedColumnWidths()
    }

    private func computeParsedColumnWidths() -> [String: CGFloat] {
        guard let data = columnWidthsStorage.data(using: .utf8),
              let dict = try? JSONDecoder().decode([String: CGFloat].self, from: data)
        else {
            return [:]
        }
        return dict
    }

    /// Reparse both persisted column strings. Called on appear and
    /// whenever either string changes — never per render.
    private func refreshColumnParseCaches() {
        columnWidthCache = computeParsedColumnWidths()
        visibleColumnsCache = computeVisibleColumns()
    }

    private func storedColumnWidth(_ field: LibraryColumnField) -> CGFloat {
        let stored = parsedColumnWidths[field.rawValue]
        let width = stored ?? defaultColumnWidth(field)
        return clampColumnWidth(width)
    }

    private func clampColumnWidth(_ width: CGFloat) -> CGFloat {
        min(max(width, LibraryColumnLayout.minWidth), LibraryColumnLayout.maxWidth)
    }

    private func persistColumnWidth(_ field: LibraryColumnField, to width: CGFloat) {
        let clamped = clampColumnWidth(width)
        var dict = parsedColumnWidths
        dict[field.rawValue] = clamped
        guard let data = try? JSONEncoder().encode(dict),
              let encoded = String(data: data, encoding: .utf8)
        else {
            return
        }
        columnWidthsStorage = encoded
    }

    /// Commits a drag-reorder to a 0-based insertion slot in `0…count`
    /// (the value the AppKit document wrapper computes from the drop's
    /// y-position; `count` means "after the last row"). Removes the
    /// dragged block from the current manual order and reinserts it at
    /// the slot, anchored to the first non-dragged row at or after it
    /// so dropping into the middle of a multi-selection still lands
    /// predictably. The `crateContentGeneration` bump that
    /// `setCrateOrder` triggers re-fetches the crate so the `#` ranks
    /// resettle to a dense `0..n`.
    private func performCrateReorder(draggedIds: [String], toSlot slot: Int) {
        guard let crateId = selectedSource.crateId else { return }
        let draggedSet = Set(draggedIds)
        guard !draggedSet.isEmpty else { return }
        let current = sortedTrackIds

        // The row that currently occupies `slot` (skipping any dragged
        // rows) becomes the insertion anchor; nil means append.
        var anchorId: String?
        var probe = max(0, min(slot, current.count))
        while probe < current.count {
            if !draggedSet.contains(current[probe]) {
                anchorId = current[probe]
                break
            }
            probe += 1
        }

        var order = current
        order.removeAll { draggedSet.contains($0) }
        let insertAt: Int
        if let anchorId, let idx = order.firstIndex(of: anchorId) {
            insertAt = idx
        } else {
            insertAt = order.count
        }
        order.insert(contentsOf: draggedIds, at: insertAt)
        guard order != current else { return }
        model.setCrateOrder(crateId, orderedTrackIds: order)
    }

    private func syncModelPrimarySelection() {
        if let trackId = primarySelectedTrackId,
           let snapshot = tracks.first(where: { $0.id == trackId })
        {
            model.selectLibraryTrack(trackId, snapshot: snapshot)
        } else if rowSelection.selectedTrackIds.isEmpty {
            // Write through `librarySelection` (the new
            // side-channel) instead of `libraryModel` — both
            // fields no longer live on `LibraryAppModel`. See
            // `LibrarySelectionModel`'s header for the cascade-
            // cost rationale.
            model.librarySelection.selectedLibraryTrackId = nil
            model.librarySelection.selectedLibraryTrack = nil
        }
    }

    private func applyAnalysisUpdate(_ update: LibraryRowAnalysisUpdate) {
        guard let idx = tracks.firstIndex(where: { $0.id == update.trackId }) else {
            return
        }
        let old = tracks[idx]
        tracks[idx] = old.patchedAfterAnalysis(update)
        repositionRow(old: old, new: tracks[idx])
        tracksContentRevision &+= 1
    }

    /// Apply a rating / colour change to its row in place. Rating can
    /// be the active sort column, so the memoised arrays are recomputed;
    /// `tracksContentRevision` then forces the row host to re-render
    /// without changing the row id list.
    private func applyRowAttributePatch(_ patch: LibraryRowAttributePatch) {
        guard let idx = tracks.firstIndex(where: { $0.id == patch.trackId }) else {
            return
        }
        var row = tracks[idx]
        switch patch.attribute {
        case let .rating(value): row.rating = value
        case let .color(value): row.color = value
        }
        let old = tracks[idx]
        tracks[idx] = row
        repositionRow(old: old, new: row)
        tracksContentRevision &+= 1
    }

    /// Put one changed row where it now belongs in `sortedTracks` and
    /// `sortedTrackIds`, without sorting the rest.
    ///
    /// One analysis result changes one row. Both callers used to answer
    /// it with `recomputeSortedTracks()`: a sort of the whole view and
    /// then a comparison of the whole result with what was there. On a
    /// 2,600-row view that is hundreds of milliseconds, a load fires
    /// several results in a row, and loading a few tracks one after
    /// another froze the app for four seconds at a time
    /// (`MainThreadWatchdog`, 2026-11-19: `sortedRows` and
    /// `LibraryTrack.==` under `applyAnalysisUpdate`). Now the row is
    /// overwritten where it stands when nothing it is sorted or filtered
    /// by changed, and otherwise taken out and put back at the place a
    /// binary search finds.
    private func repositionRow(old: LibraryTrack, new: LibraryTrack) {
        let wasShown = !filterState.isActive || filterState.passes(old)
        let isShown = !filterState.isActive || filterState.passes(new)
        guard wasShown || isShown else { return }
        let at = wasShown ? sortedTracks.firstIndex(where: { $0.id == new.id }) : nil
        if wasShown, at == nil {
            // The memoised arrays are behind `tracks`; start over.
            recomputeSortedTracks()
            return
        }
        if let at, isShown,
           sortOrder.isEmpty || Self.compare(old, new, by: sortOrder) == .orderedSame
        {
            sortedTracks[at] = new
            return
        }
        if !sortOrder.isEmpty || !isShown {
            if let at {
                sortedTracks.remove(at: at)
                sortedTrackIds.remove(at: at)
            }
            if isShown {
                let to = Self.insertionIndex(for: new, in: sortedTracks, by: sortOrder)
                sortedTracks.insert(new, at: to)
                sortedTrackIds.insert(new.id, at: to)
            }
            return
        }
        // Newly let through the filter with no sort: its place is its
        // place in `tracks`, which only the full pass knows.
        recomputeSortedTracks()
    }

    /// `a` against `b` by each comparator in turn, as `sorted(using:)`
    /// reads a list of them.
    nonisolated private static func compare(
        _ a: LibraryTrack, _ b: LibraryTrack, by order: [LibraryRowComparator]
    ) -> ComparisonResult {
        for comparator in order {
            let result = comparator.compare(a, b)
            if result != .orderedSame { return result }
        }
        return .orderedSame
    }

    /// Where `row` goes in `sorted`: after every row that does not sort
    /// after it.
    nonisolated private static func insertionIndex(
        for row: LibraryTrack, in sorted: [LibraryTrack], by order: [LibraryRowComparator]
    ) -> Int {
        var (low, high) = (0, sorted.count)
        while low < high {
            let middle = (low + high) / 2
            if compare(sorted[middle], row, by: order) == .orderedDescending {
                high = middle
            } else {
                low = middle + 1
            }
        }
        return low
    }

    /// Refresh the memoised `sortedTracks` and `sortedTrackIds`
    /// from the current `tracks` + `sortOrder`. Call sites:
    ///
    /// * `refreshTracks(...)` after the FFI listing returns a
    ///   new `rows` buffer.
    /// * `applyAnalysisUpdate(...)` after a per-row patch so the
    ///   memoised array reflects the new field values (BPM, key,
    ///   analyzed-flag, etc.) the next time the LazyVStack
    ///   ForEach reads it.
    /// * `toggleSort(...)` and the hide-column path inside
    ///   `setColumnVisibility(...)` so a column-header click
    ///   resort lands on the same tick the user clicked.
    ///   M11d.6 round 3 deliberately dropped the
    ///   `.onChange(of: sortOrder)` handler that used to live
    ///   here — that handler caused a redundant rootView swap
    ///   on every sidebar click (first against the stale
    ///   tracks buffer, then again ~50 ms later against the
    ///   real rows). Sidebar swaps now flip `sortOrder` and
    ///   call `refreshTracks(...)`; the resort happens once,
    ///   when `refreshTracks` lands the new rows.
    /// * `.onAppear` so an early-render of the body sees a
    ///   populated cache before the async first fetch lands.
    ///
    /// Calling this from inside a body re-eval is safe — the
    /// `@State` writes coalesce into a single follow-up
    /// invalidation that fires after the current re-eval
    /// completes, which is the normal SwiftUI write-during-body
    /// idiom. The cost is one sort + one map per real change,
    /// down from three sorts + two maps per body re-eval pre-fix.
    private func recomputeSortedTracks() {
        let sorted = Self.sortedRows(
            tracks, filter: filterState, order: sortOrder, elsewhere: elsewhereIds)
        if sorted != sortedTracks {
            sortedTracks = sorted
            sortedTrackIds = sorted.map(\.id)
        }
    }

    /// v8: sort the FILTERED subset. `tracks` stays the full current
    /// view (so the filter boxes can list its distinct values); every
    /// render path reads `sortedTracks` / `sortedTrackIds`, so the
    /// whole table inherits filtering from this one choke point.
    ///
    /// Pure and static so `refreshTracks` can run it off the main
    /// thread: with a `KeyPathComparator` over `String` this is an ICU
    /// collation per comparison, and it sat inside a one-second
    /// main-thread stall at launch (`MainThreadWatchdog`, 2026-09-14).
    /// `nonisolated` is load-bearing, not decoration: `View` is a
    /// `@MainActor` protocol in the current SDK, so a static on a view
    /// is main-actor-isolated by inference and a call from a detached
    /// task silently hops back to the main thread — the watchdog caught
    /// exactly that the first time round.
    nonisolated private static func sortedRows(
        _ rows: [LibraryTrack], filter: LibraryFilterState, order: [LibraryRowComparator],
        elsewhere: Set<String>
    ) -> [LibraryTrack] {
        let base = filter.isActive ? rows.filter { filter.passes($0) } : rows
        let sorted: [LibraryTrack]
        if order.count == 1, let byText = order[0].sortedByText(base) {
            sorted = byText
        } else {
            sorted = order.isEmpty ? base : base.sorted(using: order)
        }
        return LibrarySearchGroups.hereFirst(sorted, elsewhere: elsewhere)
    }

    // MARK: - Filter bar (v8)

    /// Enabled filter boxes, parsed from `@Stored` exactly like
    /// `visibleColumns`: drop unknowns, dedupe, fall back to the default
    /// set when empty.
    private var enabledFilterFields: [LibraryFilterField] {
        var seen = Set<LibraryFilterField>()
        let parsed = filterBoxesStorage
            .split(separator: ",")
            .map { String($0).trimmingCharacters(in: .whitespaces) }
            .compactMap { LibraryFilterField(rawValue: $0) }
            .filter { seen.insert($0).inserted }
        return parsed.isEmpty ? LibraryFilterField.defaultEnabled : parsed
    }

    /// The current view narrowed by the active filters (the full,
    /// unfiltered `tracks` when nothing is selected).
    private var filteredTracks: [LibraryTrack] {
        filterState.isActive ? tracks.filter { filterState.passes($0) } : tracks
    }

    /// Rebuild the memoized facet value-lists from the full view. Each
    /// categorical box tallies its values over the *other* boxes' active
    /// filters (self-excluded → cascading counts). BPM bucket boundaries
    /// come from the full view's span (stable); their counts cascade.
    private func recomputeFacets() {
        let computed = Self.computedFacets(
            tracks, open: libraryModel.libraryIsOpen,
            fields: enabledFilterFields, filter: filterState)
        facets = computed.facets
        bpmBucketFacet = computed.bpm
    }

    /// The facet lists for the filter boxes. Pure and static for the
    /// same reason as `sortedRows`: it walks every row once per enabled
    /// box, and `refreshTracks` runs it off the main thread.
    nonisolated private static func computedFacets(
        _ tracks: [LibraryTrack], open: Bool,
        fields: [LibraryFilterField], filter: LibraryFilterState
    ) -> (facets: [LibraryFilterField: [LibraryFacetValue]], bpm: [LibraryBpmBucketCount]) {
        guard open, !tracks.isEmpty else { return ([:], []) }
        var out: [LibraryFilterField: [LibraryFacetValue]] = [:]
        for field in fields where field.kind == .categorical {
            var counts: [String?: Int] = [:]
            for t in tracks where filter.passes(t, excluding: field) {
                for v in field.categoricalValues(of: t) {
                    counts[v, default: 0] += 1
                }
            }
            out[field] = counts
                .map { LibraryFacetValue(value: $0.key, count: $0.value) }
                .sorted { lhs, rhs in
                    // "(none)" last; then count desc, then label asc.
                    if (lhs.value == nil) != (rhs.value == nil) { return rhs.value == nil }
                    if lhs.count != rhs.count { return lhs.count > rhs.count }
                    return (lhs.value ?? "") < (rhs.value ?? "")
                }
        }

        var bpm: [LibraryBpmBucketCount] = []
        if fields.contains(.bpm) {
            let buckets = Self.bpmBuckets(for: tracks)
            bpm = buckets.compactMap { bucket in
                let count = tracks.filter {
                    filter.passes($0, excluding: .bpm)
                        && ($0.bpm.map(bucket.contains) ?? false)
                }.count
                return count > 0 ? LibraryBpmBucketCount(bucket: bucket, count: count) : nil
            }
        }
        return (out, bpm)
    }

    /// Auto tempo buckets covering the view's BPM span, with a nice-
    /// rounded width targeting ~10 buckets so the ranges read cleanly.
    nonisolated private static func bpmBuckets(for tracks: [LibraryTrack]) -> [BpmBucket] {
        let bpms = tracks.compactMap(\.bpm)
        guard let lo = bpms.min(), let hi = bpms.max(), hi > lo else {
            // All one tempo (or none analysed): a single tight bucket.
            if let only = bpms.first {
                return [BpmBucket(lo: only.rounded(.down), hi: only.rounded(.down) + 1)]
            }
            return []
        }
        let span = hi - lo
        let width = [1.0, 2, 5, 10, 20].first { span / $0 <= 10 } ?? 20
        let start = (lo / width).rounded(.down) * width
        var buckets: [BpmBucket] = []
        var edge = start
        while edge <= hi {
            buckets.append(BpmBucket(lo: edge, hi: edge + width))
            edge += width
        }
        return buckets
    }

    /// Apply a filter-box change: re-sort the filtered set, rebuild the
    /// cascaded facets, prune selection to the now-visible rows, and bump
    /// the revision so the AppKit table repaints.
    private func applyFilterChange() {
        recomputeSortedTracks()
        recomputeFacets()
        let visible = Set(sortedTrackIds)
        rowSelection.selectedTrackIds.formIntersection(visible)
        if let anchor = rowSelection.selectionAnchorId, !visible.contains(anchor) {
            rowSelection.selectionAnchorId = rowSelection.selectedTrackIds.sorted().first
        }
        syncModelPrimarySelection()
        tracksContentRevision &+= 1
    }

    /// Finder drag-and-drop onto the library listing. Folders are
    /// walked recursively; individual audio files import via the
    /// same `import_folder` entry point (WalkDir yields one file).
    ///
    /// `provider.loadItem` callbacks fire on an arbitrary queue, so
    /// the URL collector is serialised through a dedicated queue
    /// before the main-actor import hop.
    private func importDropped(_ providers: [NSItemProvider]) -> Bool {
        guard libraryModel.libraryIsOpen, !libraryModel.libraryImportInProgress else { return false }
        let collector = DispatchQueue(label: "com.dub.library-drop-collector")
        var urls: [URL] = []
        let group = DispatchGroup()
        for provider in providers {
            group.enter()
            provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                defer { group.leave() }
                let resolved: URL?
                if let url = item as? URL {
                    resolved = url
                } else if let data = item as? Data,
                          let url = URL(dataRepresentation: data, relativeTo: nil)
                {
                    resolved = url
                } else {
                    resolved = nil
                }
                guard let resolved else { return }
                collector.sync { urls.append(resolved) }
            }
        }
        group.notify(queue: .main) {
            let collected: [URL] = collector.sync { urls }
            let importable = collected.filter { url in
                var isDir: ObjCBool = false
                guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir)
                else { return false }
                if isDir.boolValue { return true }
                return Self.isSupportedAudioFile(url)
            }
            guard !importable.isEmpty else { return }
            Task { @MainActor in
                for url in importable {
                    await model.importLibraryFolder(url)
                }
            }
        }
        return !providers.isEmpty
    }

    private static func isSupportedAudioFile(_ url: URL) -> Bool {
        let ext = url.pathExtension.lowercased()
        return ["mp3", "wav", "flac", "aiff", "aif", "m4a", "aac", "alac", "ogg"].contains(ext)
    }

    // MARK: - Dub crate actions (M11d-next)

    /// Create a crate with a unique default name, then drop the user
    /// straight into inline-rename so the common "create + name it"
    /// flow is one gesture. The default-name uniqueness avoids a
    /// name-conflict error when the user spams the `+` button.
    private func createCrateAndRename() {
        let name = uniqueDefaultCrateName()
        guard let id = model.createCrate(named: name) else { return }
        beginInlineRename(crateId: id, seed: name)
    }

    /// "New Crate", then "New Crate 2", "New Crate 3", … skipping any
    /// already taken among the current top-level crates.
    private func uniqueDefaultCrateName() -> String {
        let existing = Set(libraryModel.crates.map(\.name))
        let base = "New Crate"
        if !existing.contains(base) { return base }
        var n = 2
        while existing.contains("\(base) \(n)") { n += 1 }
        return "\(base) \(n)"
    }

    private func beginCrateRename(_ crate: LibraryCrate) {
        beginInlineRename(crateId: crate.id, seed: crate.name)
    }

    private func beginInlineRename(crateId: Int64, seed: String) {
        crateRenameText = seed
        renamingCrateId = crateId
        // Defer focus to the next runloop tick so the TextField has
        // actually been installed by the time we request first
        // responder (SwiftUI attaches it on the same body pass that
        // flips `renamingCrateId`).
        DispatchQueue.main.async { crateRenameFocused = true }
    }

    private func commitCrateRename(_ crateId: Int64) {
        guard renamingCrateId == crateId else { return }
        let newName = crateRenameText.trimmingCharacters(in: .whitespacesAndNewlines)
        renamingCrateId = nil
        crateRenameFocused = false
        guard !newName.isEmpty else { return }
        // Skip the FFI write when nothing changed (a plain focus-loss
        // on an untouched field).
        if libraryModel.crates.first(where: { $0.id == crateId })?.name == newName { return }
        model.renameCrate(crateId, to: newName)
    }

    private func cancelCrateRename() {
        renamingCrateId = nil
        crateRenameFocused = false
    }

    /// Compute the full member-id order after moving `trackId` per
    /// `move` within `current` (the visible crate order). Returns
    /// `current` unchanged when the move is a no-op (already at the
    /// edge, or the id isn't present). The result is handed straight
    /// to `setCrateTrackOrder`, which rewrites ordinals 0..n.
    private func reorderedCrateIds(
        moving trackId: String, move: CrateMove, current: [String]
    ) -> [String] {
        guard let from = current.firstIndex(of: trackId) else { return current }
        var ids = current
        ids.remove(at: from)
        let to: Int
        switch move {
        case .up:     to = max(0, from - 1)
        case .down:   to = min(ids.count, from + 1)
        case .top:    to = 0
        case .bottom: to = ids.count
        }
        ids.insert(trackId, at: to)
        return ids
    }

    /// Confirm-then-delete a crate. Deleting cascades the crate's
    /// membership (and any child crates) so a misclick is worth one
    /// modal. The tracks themselves are never touched.
    private func confirmDeleteCrate(_ crate: LibraryCrate) {
        let alert = NSAlert()
        alert.messageText = "Delete the crate \"\(crate.name)\"?"
        alert.informativeText =
            "This removes the crate and its track list. The tracks themselves stay in your library."
        alert.alertStyle = .warning
        alert.addButton(withTitle: "Delete")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let wasSelected = selectedSource.crateId == crate.id
        model.deleteCrate(crate.id)
        if wasSelected {
            selectedSource = .allTracks
        }
    }

    /// Drop handler for a crate sidebar row. Collects the dragged
    /// file URLs (same payload the track rows produce for deck
    /// loads) and adds the matching library tracks to the crate.
    private func handleCrateDrop(_ providers: [NSItemProvider], crateId: Int64) -> Bool {
        guard libraryModel.libraryIsOpen else { return false }
        let collector = DispatchQueue(label: "com.dub.crate-drop-collector")
        var urls: [URL] = []
        let group = DispatchGroup()
        for provider in providers {
            group.enter()
            provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                defer { group.leave() }
                let resolved: URL?
                if let url = item as? URL {
                    resolved = url
                } else if let data = item as? Data,
                          let url = URL(dataRepresentation: data, relativeTo: nil)
                {
                    resolved = url
                } else {
                    resolved = nil
                }
                guard let resolved else { return }
                collector.sync { urls.append(resolved) }
            }
        }
        group.notify(queue: .main) {
            let collected: [URL] = collector.sync { urls }
            guard !collected.isEmpty else { return }
            Task { @MainActor in
                model.addDroppedURLsToCrate(crateId, urls: collected)
            }
        }
        return !providers.isEmpty
    }

    /// PRD §8.5.3 leftmost-gutter indicators. Order, top to
    /// bottom of visual priority:
    ///
    /// * `A` / `B` accent-tinted badge — track is loaded on
    ///   that deck right now. Two badges when both decks carry
    ///   the same track (Instant Doubles, §7.3).
    /// * Link glyph — `potentialDuplicateId` is non-nil; sibling-
    ///   version per §8.1 dedupe. Click navigates to the sibling.
    /// * Dim red exclamation — primary volume isn't reachable
    ///   per the model's `volumeReachability` cache; the track
    ///   is currently missing.
    ///
    /// Glyphs are deliberately small (10–11 pt) so they fit in
    /// the 36 pt gutter without crowding the title row.
    /// Resolve the live values a row needs into a snapshot. The four
    /// impure ones — both deck ids, `libraryIsOpen`, and the volume
    /// reachability verdict — are read here so the row view itself
    /// stays a pure function of values, which is what lets a reused
    /// cell render it.
    private func rowState(for track: LibraryTrack) -> LibraryRowState {
        LibraryRowState(
            cell: LibraryCellState(
                track: track,
                sessionFromTitle: sessionFromTitles[track.id],
                keyNotationMode: keyNotationMode,
                movingGridsShown: libraryModel.movingGridsShown,
                played: libraryModel.playedThisSession.contains(track.id),
                extraIndexById: extraColumnIndex),
            isOnDeckA: model.deckTrackIds.a == track.id,
            isOnDeckB: model.deckTrackIds.b == track.id,
            showsUnreachableWarning: libraryModel.libraryIsOpen
                && !model.isTrackReachable(track),
            unreachableTooltip: missingFileTooltip(for: track))
    }

    private func rowActions(for track: LibraryTrack) -> LibraryRowActions {
        LibraryRowActions(
            cell: LibraryCellActions(
                onRate: { rating in
                    Task { @MainActor in
                        await model.setTrackRating(trackId: track.id, rating: rating)
                    }
                },
                onColor: { token in
                    Task { @MainActor in
                        await model.setTrackColor(trackId: track.id, color: token)
                    }
                }),
            onDuplicateJump: {
                if let sibling = track.potentialDuplicateId {
                    navigateToSibling(sibling)
                }
            })
    }

    private func missingFileTooltip(for track: LibraryTrack) -> String {
        if track.primaryVolumeMountPoint == nil {
            return "Source volume is not mounted."
        }
        return "Source volume is offline — plug it back in or use Relocate."
    }

    /// Ask, then take the missing tracks out of the library
    /// (`RemoveMissingQuestion`).
    private func confirmRemoveMissing(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        let library = model.library
        Task { @MainActor in
            // Asks the drives, and one that sleeps answers late.
            let split = await Task.detached(priority: .userInitiated) {
                try? library.splitMissing(trackIds: ids)
            }.value
            guard let split else { return }
            if let question = RemoveMissingQuestion(split) {
                guard question.confirmed() else { return }
                do {
                    _ = try await Task.detached(priority: .userInitiated) {
                        try library.removeMissingTracks(
                            trackIds: ids, includeUnplugged: question.unplugged)
                    }.value
                } catch {
                    model.surfaceError("Nothing was removed: \(error.localizedDescription)")
                    return
                }
            }
            rowSelection.selectedTrackIds = []
            rowSelection.selectionAnchorId = nil
            model.refreshMissingTrackCount()
            refreshTracks()
        }
    }

    /// The song a deck suggests, in the Matching crate it came from: it
    /// selected, the rest of what fits around it. The crate may still have
    /// to be listed, so the selection waits for that.
    private func revealMatch(_ trackId: String) {
        if selectedSource == .matching, searchText.isEmpty, sortedTrackIds.contains(trackId) {
            completeReveal(trackId)
            return
        }
        pendingRevealTrackId = trackId
        let listsAnyway = selectedSource != .matching || !searchText.isEmpty
        openList(.matching)
        showInSidebar(centred: true)
        if !listsAnyway { refreshTracks() }
    }

    /// Select one revealed track and scroll it into view. The scroll
    /// is a one-shot through `keyboardScrollTarget`, which the table
    /// clears once it has acted — the row may not exist yet when the
    /// reveal is requested, so it cannot be a direct call.
    private func completeReveal(_ trackId: String) {
        NSApp.keyWindow?.makeFirstResponder(nil)
        rowSelection.selectedTrackIds = [trackId]
        rowSelection.selectionAnchorId = trackId
        syncModelPrimarySelection()
        keyboardScrollTarget = trackId
    }

    /// The mapped next / previous track key: one row from the selection,
    /// in the order the list shows. With nothing selected it starts at
    /// the top (next) or the bottom (previous); at either end it stays.
    /// Leaves the search field, so Space loads what it lands on.
    private func browse(next: Bool, extend: Bool = false, steps: Int = 1) {
        if extend, let grown = Self.extendedSelection(
            rowSelection.selectedTrackIds, anchor: rowSelection.selectionAnchorId,
            in: sortedTrackIds, next: next)
        {
            searchFocused = false
            NSApp.keyWindow?.makeFirstResponder(nil)
            rowSelection.selectedTrackIds = Set(grown.selection)
            syncModelPrimarySelection()
            keyboardScrollTarget = grown.edge
            return
        }
        guard let target = Self.browseTarget(
            from: primarySelectedTrackId, in: sortedTrackIds, next: next, steps: steps)
        else { return }
        searchFocused = false
        completeReveal(target)
    }

    /// Shift with a next / previous track key: the selection as a
    /// Shift-click one row further would leave it. The row the selection
    /// started from stays put and the other end moves, so the same key
    /// the other way shrinks it again. `nil` where there is no run to
    /// grow — nothing selected, or rows picked apart with ⌘ — and the
    /// key then just moves.
    static func extendedSelection<ID: Hashable>(
        _ selected: Set<ID>, anchor: ID?, in ids: [ID], next: Bool
    ) -> (selection: [ID], edge: ID)? {
        guard let anchor, let from = ids.firstIndex(of: anchor), selected.contains(anchor)
        else { return nil }
        let at = ids.indices.filter { selected.contains(ids[$0]) }
        guard let low = at.first, let high = at.last, high - low + 1 == at.count,
              from == low || from == high
        else { return nil }
        let edge = from == low ? high : low
        let to = next ? min(edge + 1, ids.count - 1) : max(edge - 1, 0)
        return (Array(ids[min(from, to)...max(from, to)]), ids[to])
    }

    // MARK: - Sidebar keys (⌘⇧ arrows by default)

    /// One row the sidebar keys can land on, in the order the tree draws
    /// them — only rows on screen: a folded section, source or folder
    /// hides its rows from the keys as from the eye.
    private struct SidebarStop {
        let source: LibrarySource
        /// An imported source's row, when it has playlists to fold.
        var foldsSource: ImportedSourceKind? = nil
        /// An imported playlist or folder: its source and path.
        var node: (kind: ImportedSourceKind, path: [String], hasChildren: Bool, isOpen: Bool)? = nil
    }

    private var sidebarStops: [SidebarStop] {
        var stops: [SidebarStop] = []
        func section(_ heading: String, _ entries: [LibrarySource]) {
            guard !folding.isSectionFolded(heading) else { return }
            stops += entries.filter(\.isAvailable).map { SidebarStop(source: $0) }
        }
        section("Library", libraryEntries)
        section("Smart Crates", [.matching, .recentlyPlayed, .sessionHistory, .justImported])
        section("Dub Crates", libraryModel.crates.map { .dubCrate(id: $0.id) })
        if !libraryModel.importedSources.isEmpty, !folding.isSectionFolded("Imported Sources") {
            for group in libraryModel.importedSources {
                stops.append(SidebarStop(
                    source: .importedSource(kind: group.kind),
                    foldsSource: group.crates.isEmpty ? nil : group.kind))
                guard !folding.isSourceFolded(group.kind) else { continue }
                for n in folding.visibleNodes(group.crates, kind: group.kind) {
                    stops.append(SidebarStop(
                        source: .importedCrate(id: n.crate.id),
                        node: (group.kind, n.path, n.hasChildren, n.isOpen)))
                }
            }
        }
        section("Real Records", [.realRecords])
        return stops
    }

    /// The playlist keys: one row down or up the tree. A folder is a stop
    /// too, so it can be opened from the keys; selecting it lists nothing.
    private func walkSidebar(next: Bool, steps: Int = 1) {
        let stops = sidebarStops
        let ids = stops.map(\.source)
        guard let target = Self.browseTarget(
            from: ids.contains(sidebarSelection) ? sidebarSelection : nil, in: ids, next: next, steps: steps)
        else { return }
        selectSidebar(target)
    }

    /// The folder keys, as in a Finder list: open shows a folder's (or a
    /// source's) playlists; close folds it, and on a playlist or a folder
    /// already closed moves up to the folder that holds it.
    private func foldSidebar(open: Bool) {
        guard let stop = sidebarStops.first(where: { $0.source == sidebarSelection }) else { return }
        if let kind = stop.foldsSource {
            if folding.isSourceFolded(kind) == open { fold { $0.toggleSource(kind) } }
            return
        }
        guard let node = stop.node else { return }
        if node.hasChildren, node.isOpen != open {
            fold { $0.toggleFolder(node.kind, path: node.path) }
            return
        }
        guard !open else { return }
        // Up to the parent: the folder one level up, or the source itself.
        let parentPath = Array(node.path.dropLast())
        let parent = sidebarStops.first {
            parentPath.isEmpty
                ? $0.source == .importedSource(kind: node.kind)
                : ($0.node.map { $0.kind == node.kind && $0.path == parentPath } ?? false)
        }
        if let parent { selectSidebar(parent.source) }
    }

    private func selectSidebar(_ source: LibrarySource) {
        searchFocused = false
        NSApp.keyWindow?.makeFirstResponder(nil)
        openList(source)
        showInSidebar(centred: false)
    }

    /// The row a browse lands on — pure, so it is tested without a view.
    static func browseTarget<ID: Equatable>(
        from current: ID?, in ids: [ID], next: Bool, steps: Int = 1
    ) -> ID? {
        guard !ids.isEmpty else { return nil }
        guard let current, let at = ids.firstIndex(of: current) else {
            return next ? ids.first : ids.last
        }
        let to = next ? min(at + steps, ids.count - 1) : max(at - steps, 0)
        return ids[to]
    }

    /// Highlight a track id in the visible list, scrolling it
    /// into view if necessary. Used by the sibling-version link
    /// glyph. When the sibling isn't currently visible (e.g.
    /// filtered out by an active search) the navigation no-ops
    /// gracefully — clearing the search would surface it but
    /// auto-clearing on click would be too aggressive.
    private func navigateToSibling(_ trackId: String) {
        guard tracks.contains(where: { $0.id == trackId }) else { return }
        NSApp.keyWindow?.makeFirstResponder(nil)
        rowSelection.selectedTrackIds = [trackId]
        rowSelection.selectionAnchorId = trackId
        syncModelPrimarySelection()
    }

    /// Resolve a track's drag URL synchronously. Returns `nil`
    /// when the source volume is unmounted or the canonical row
    /// no longer resolves to an on-disk path. Every table cell
    /// uses this to decide whether to install `.onDrag` at all:
    /// unreachable rows are non-draggable rather than dragging a
    /// sentinel that the deck loader would only reject after a
    /// decode failure. Pre-fix this returned a `/dev/null` fallback
    /// for the modifier, which violated the "drop target rejects
    /// cleanly" contract because `/dev/null` is a real filesystem
    /// path that hands the audio decoder a zero-byte stream — the
    /// deck would flash a decoder error mid-load instead of silently
    /// doing nothing. The visible row already carries the missing-
    /// file glyph (see `rowIndicators`) and the Space-load path
    /// in `selectLibraryTrack` already refuses unreachable tracks,
    /// so disabling drag here is consistent with the rest of the
    /// unreachable-row affordances.
    ///
    /// Drag uses the AppKit `onDrag { NSItemProvider }` path on
    /// every column (see `libraryRowCell`) so the OS snapshots the
    /// row under the cursor. SwiftUI's `.draggable(_:preview:)`
    /// rendered the preview at the row's layout position first and
    /// then animated it toward the cursor — the "fly-in from row"
    /// effect the user reported on library → deck drops.
    ///
    /// Pre-fix this called `library.trackPath(trackId:)` per
    /// row per render — a SQLite round-trip executed thousands
    /// of times when scrolling a 5 000 track listing. The fields
    /// we need (`primaryVolumeMountPoint`, `primaryRelativePath`)
    /// are already in the `LibraryTrack` row from the FFI's
    /// `TRACK_ROW_SELECT`, so reconstruct the URL locally and
    /// keep the FFI for paths the row doesn't carry (e.g. the
    /// `selectLibraryTrack` resolve-on-click guard, where we
    /// also want the FFI's "volume unmounted right now" check).
    private func libraryDragURL(for track: LibraryTrack) -> URL? {
        guard let mount = track.primaryVolumeMountPoint, !mount.isEmpty,
              let rel   = track.primaryRelativePath,    !rel.isEmpty
        else { return nil }
        // Mirror `Library::resolve_track_path` — concatenate
        // mount + relative without re-running the FFI. The
        // unmounted-volume case falls out naturally: an
        // unmounted volume publishes a nil mount point in the
        // row, so we return nil here without touching SQLite.
        let base = URL(fileURLWithPath: mount, isDirectory: true)
        return base.appendingPathComponent(rel)
    }

    /// Whether the FILTER line is drawn — and so carries the status.
    private var showsFilterBar: Bool {
        !showsSides && libraryModel.libraryIsOpen && !enabledFilterFields.isEmpty
    }

    /// The status in a tab over the right end of the track list's last
    /// row (2026-11-15). The table scrolls one row past its end
    /// (`LibraryTable`'s bottom inset), so at the bottom of a list the
    /// last track sits clear of it.
    private var statusTab: some View {
        libraryStatus
            .padding(.horizontal, DubSpacing.md)
            .frame(height: LibraryRowLayout.estimatedHeight)
            .background(
                TopLeadingRoundedRectangle(radius: DubRadius.panel)
                    .fill(DubColor.surface1))
            .overlay(
                TopLeadingRoundedRectangle(radius: DubRadius.panel)
                    .stroke(DubColor.divider, lineWidth: 1))
    }

    /// The bottom row, for the past-rips pane, which has no track list.
    private var footer: some View {
        HStack(spacing: DubSpacing.md) {
            libraryStatus
        }
        .padding(.horizontal, DubSpacing.lg)
        .padding(.vertical, DubSpacing.xs)
        .background(DubColor.surface1)
        .contentShape(Rectangle())
        .onTapGesture {
            searchFocused = false
            NSApp.keyWindow?.makeFirstResponder(nil)
        }
    }

    /// The library's status: what is happening (a notice, an import, an
    /// analysis), missing files, and how many tracks are listed.
    ///
    /// It had a 23 pt row of its own under the list and now rides on the
    /// FILTER line (2026-11-15). The last import's result shows for a few
    /// seconds after it lands instead of for the rest of the session —
    /// "0 added, 356 refreshed, 358 skipped" from the launch scan was
    /// still on screen hours later.
    @ViewBuilder
    private var libraryStatus: some View {
        HStack(spacing: DubSpacing.md) {
            if let notice = libraryModel.lastNotice {
                // U-15: the quiet channel. Informational, so it takes the
                // import summary's slot for a few seconds rather than a
                // banner across the window.
                Text(notice)
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            } else if importSummaryVisible, let summary = libraryModel.lastImportSummary {
                Text(importSummaryLine(summary))
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textTertiary)
                    .lineLimit(1)
            } else if libraryModel.libraryImportInProgress {
                Text("Importing…")
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textSecondary)
            }
            // M11c.1 — batch-analyze progress. Shown only while a
            // batch is in flight (single deck-load analyses bump
            // `analysisInFlightCount` without setting
            // `analysisBatchTotal`, so they don't crowd the
            // footer with one-second blips).
            if libraryModel.analysisBatchTotal > 0 {
                HStack(spacing: 4) {
                    ProgressView()
                        .scaleEffect(0.5)
                        .frame(width: 12, height: 12)
                    Text(analyzeProgressLine(
                        completed: libraryModel.analysisBatchCompleted,
                        total: libraryModel.analysisBatchTotal))
                        .font(DubFont.micro)
                        .foregroundStyle(DubColor.textSecondary)
                }
            } else if libraryModel.analysisInFlightCount > 0 {
                // U-14: a single deck-load analysis (`ensureTrackAnalyzed`)
                // used to run with no trace — the BPM column read "—" until
                // the worker finished and the number appeared. The same
                // spinner, quieter copy, so the DJ can tell "in flight" from
                // "stuck".
                HStack(spacing: 4) {
                    ProgressView()
                        .scaleEffect(0.5)
                        .frame(width: 12, height: 12)
                    Text(libraryModel.analysisInFlightCount == 1
                         ? "Analyzing 1 track…"
                         : "Analyzing \(libraryModel.analysisInFlightCount) tracks…")
                        .font(DubFont.micro)
                        .foregroundStyle(DubColor.textTertiary)
                }
            }
            if libraryModel.keysToHear > 0 {
                Text("Listening for keys, \(libraryModel.keysToHear) songs to go")
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textTertiary)
                    .help("Dub hears keys better than it used to and goes through your songs "
                        + "again. It waits while a deck plays.")
            }
            if libraryModel.missingTrackCount > 0 {
                Button(action: { showRelocateSheet = true }) {
                    HStack(spacing: 4) {
                        Image(systemName: "exclamationmark.triangle.fill")
                        Text("\(libraryModel.missingTrackCount) missing")
                    }
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.stateTentative)
                }
                .buttonStyle(.plain)
                .help("\(libraryModel.missingTrackCount) tracks can't be found. "
                    + "Click to point Dub at the folder that holds them.")
            }
            Text(DubDataDir.statusPrefix(for: DubDataDir.current) + LibraryStatusCount.text(
                listed: tracks.count, shown: filteredTracks.count,
                filtered: filterState.isActive))
                .font(DubFont.micro)
                .monospacedDigit()
                .foregroundStyle(DubColor.textTertiary)
        }
        .fixedSize()
        .task(id: libraryModel.lastImportSummary.map(importSummaryLine)) {
            guard libraryModel.lastImportSummary != nil else { return }
            importSummaryVisible = true
            try? await Task.sleep(nanoseconds: 6_000_000_000)
            importSummaryVisible = false
        }
    }

    /// "Analyzing N of M…" — N is the 1 based index of the track
    /// currently being processed, M is the batch total. The
    /// model publishes `analysisBatchCompleted` as the count of
    /// tracks already *finished* (success or failure), so the
    /// active track is `completed + 1`, clamped to `total` so we
    /// never render "Analyzing 11 of 10…" on the boundary tick
    /// between the last per-track completion and the deferred
    /// batch cleanup.
    private func analyzeProgressLine(completed: UInt32, total: UInt32) -> String {
        guard total > 0 else { return "Analyzing…" }
        let active = min(completed + 1, total)
        return "Analyzing \(active) of \(total)…"
    }

    // MARK: - Helpers

    private var emptyTitle: String {
        if !searchText.isEmpty {
            return "No matches for “\(searchText)”."
        }
        switch selectedSource {
        case .allTracks:
            return "Library is empty."
        case .recentlyPlayed:
            return "No play history yet."
        case .sessionHistory:
            return "Nothing played this session yet."
        case .justImported:
            return "No imports this session."
        case .missing:
            return "No missing tracks."
        case .matching:
            return libraryModel.matchReference == nil
                ? "Play a track and what mixes with it shows here."
                : "Nothing in key and tempo with this one."
        case .dubCrate:
            return "This crate is empty."
        case .importedSource(let kind):
            return "No \(kind.label) tracks."
        case .importedCrate:
            return "This playlist is empty."
        case .favoriteSlot:
            return "This favourite is empty."
        case .realRecords:
            return "Nothing recorded yet."
        }
    }

    private var emptySubtitle: String? {
        if !searchText.isEmpty {
            return "Try a shorter or different query."
        }
        switch selectedSource {
        case .allTracks:
            return "Use the Import menu (or Preferences ▸ Library) to add tracks."
        case .recentlyPlayed:
            return "Tracks you load on a deck show up here."
        case .sessionHistory:
            return "Tracks you play this session show up here, in set order."
        case .justImported:
            return "Tracks imported this session show up here."
        case .missing:
            return "Every track's file is where Dub expects it."
        case .matching:
            return "Its key and tempo window is in Preferences ▸ Browsing. Tracks with no BPM or key yet don't show."
        case .dubCrate:
            return "Drag tracks onto the crate in the sidebar to add them."
        case .importedSource(let kind):
            return "Enable and scan \(kind.label) in Preferences ▸ Library."
        case .realRecords:
            return "Record a side with REC in the top bar and its tracks show up here."
        case .importedCrate, .favoriteSlot:
            return nil
        }
    }

    @ViewBuilder
    private func placeholderPane(title: String, subtitle: String?) -> some View {
        VStack(spacing: DubSpacing.sm) {
            Spacer()
            Text(title)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textTertiary)
            if let subtitle {
                Text(subtitle)
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textPlaceholder)
            }
            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func importSummaryLine(_ summary: LibraryImportSummary) -> String {
        // Compact one-line summary; the full per-file `errors`
        // list lands in a v1.x detail sheet.
        var parts: [String] = []
        parts.append("\(summary.added) added")
        if summary.merged > 0 { parts.append("\(summary.merged) merged") }
        if summary.siblingVersions > 0 { parts.append("\(summary.siblingVersions) sibling") }
        if summary.refreshed > 0 { parts.append("\(summary.refreshed) refreshed") }
        if summary.skipped > 0 { parts.append("\(summary.skipped) skipped") }
        return "Last import: \(parts.joined(separator: ", "))"
    }

    // MARK: - Async refresh

    /// Tell the library handle which configurable columns to select
    /// (PRD §8.5.3.1), then reload the page so the rows carry their
    /// cells.
    ///
    /// The index map is rebuilt from what the FFI *applied*, not from
    /// what we asked for: a persisted id this build's registry no
    /// longer knows is dropped there, and reading the returned order
    /// is what keeps the remaining columns pointed at the right cells.
    /// The configurable columns currently loaded, in cell order.
    private var orderedExtraColumnIds: [String] {
        extraColumnIndex.sorted { $0.value < $1.value }.map(\.key)
    }

    private func applyExtraColumns(preserveSelection: Bool = false) {
        let ids = visibleColumns.compactMap(\.extraId)
        let library = model.library
        guard libraryModel.libraryIsOpen else {
            extraColumnIndex = [:]
            refreshTracks(preserveSelection: preserveSelection)
            return
        }
        Task.detached(priority: .userInitiated) {
            let applied = (try? library.setVisibleColumns(columnIds: ids)) ?? []
            await MainActor.run {
                var index: [String: Int] = [:]
                for (offset, id) in applied.enumerated() {
                    index[id] = offset
                }
                self.extraColumnIndex = index
                // A sort on a configurable column was resolved against
                // the old indices; re-resolve before the rows land.
                if self.activeSortColumn?.extraId != nil {
                    self.syncSortOrderFromHeader()
                }
                self.refreshTracks(preserveSelection: preserveSelection)
            }
        }
    }

    private func refreshTracks(preserveSelection: Bool = false) {
        guard libraryModel.libraryIsOpen else {
            tracks = []
            recomputeSortedTracks()
            recomputeFacets()
            rowSelection.selectedTrackIds = []
            rowSelection.selectionAnchorId = nil
            syncModelPrimarySelection()
            return
        }
        // Switching source / search / library state invalidates the
        // visible selection — drop both the local Table selection
        // and the model-level browserSelection so a Space-load
        // doesn't fire on a row that's no longer in view.
        //
        // M11c.1 — when the refresh is triggered by an analysis-
        // completion bump (BPM landed on a row), the selection
        // *should* persist; the rows haven't moved. The caller
        // opts into that via `preserveSelection: true`.
        if !preserveSelection {
            rowSelection.selectedTrackIds = []
            rowSelection.selectionAnchorId = nil
            syncModelPrimarySelection()
        }
        let preservedSelection = rowSelection.selectedTrackIds
        let preservedAnchor = rowSelection.selectionAnchorId
        let source = selectedSource
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        let limit = Self.listingLimit
        let library = model.library
        let searchHidden = model.searchHiddenSources
        let since = model.appLaunchUnixSeconds
        // What the sort and the facets depend on, taken now so the
        // background pass sees one consistent view. If either moves
        // while the fetch is in flight, the landing recomputes on the
        // main thread as before.
        let sortSnapshot = sortOrder
        let filterSnapshot = filterState
        let fieldsSnapshot = enabledFilterFields
        let libraryOpen = libraryModel.libraryIsOpen
        let reachabilityBefore = libraryModel.volumeReachability
        let matchReference = libraryModel.matchReference
        let matchWindow = libraryModel.matchWindow
        let matchSources = libraryModel.importedSources.map(\.kind)

        isLoading = true
        let clickedAt = ProcessInfo.processInfo.systemUptime
        let pickedAt = LibraryListTiming.takePick(before: clickedAt)
        Task.detached(priority: .userInitiated) {
            let startedAt = ProcessInfo.processInfo.systemUptime
            var fetched: [LibraryTrack]
            // M11d-history: per-row "← from <track>" annotations,
            // populated only by the Session History source so the
            // dict doubles as the "is this source active" gate at
            // render time.
            var fromTitles: [String: String] = [:]
            var elsewhere: Set<String> = []
            do {
                // Search finds the record wherever it is (Daniel,
                // 2026-11-22), and shows the list on screen first. All
                // Tracks is the collection, which has its own search;
                // every other list — another app's library, a playlist,
                // a crate, history — is fetched as it is browsed and
                // narrowed to the rows the search matches, so it keeps
                // its own order. Under those come the matches from the
                // rest of the library (`elsewhere`). Search used to go to
                // the collection whatever was selected, and most tracks
                // in another app's library are not in it: with Apple
                // Music selected it found nothing at all (2026-11-19).
                var searchesCollection = false
                if case .allTracks = source { searchesCollection = true }
                if !query.isEmpty, searchesCollection {
                    fetched = try library.search(query: query, limit: limit)
                } else {
                    switch source {
                    case .allTracks:
                        fetched = try library.listTracks(limit: limit, offset: 0)
                    case .recentlyPlayed:
                        fetched = try library.recentlyPlayed(limit: limit)
                    case .sessionHistory:
                        let plays = try library.sessionHistory(limit: limit)
                        fetched = plays.map(\.track)
                        for play in plays {
                            if let from = play.fromTrackTitle {
                                fromTitles[play.track.id] = from
                            }
                        }
                    case .justImported:
                        fetched = try library.justImported(
                            sinceUnixSecs: since, limit: limit)
                    case .missing:
                        fetched = try library.missingTracks(limit: limit)
                    case .dubCrate(let crateId):
                        fetched = try library.crateTracks(crateId: crateId)
                    case .importedSource(let kind):
                        fetched = try library.listTracksBySource(
                            source: kind.sourceTag, limit: limit, offset: 0)
                    case .importedCrate(let id):
                        fetched = try library.importedCrateTracks(importedCrateId: id)
                    case .favoriteSlot(let slot):
                        fetched = try library.favoriteSlotTracks(slot: slot)
                    case .realRecords:
                        fetched = try library.rippedTracks(limit: limit)
                    case .matching:
                        // The whole library, not the browser's page: a
                        // match can be anywhere in 30 000 tracks. Off the
                        // main thread, and only when the playing track
                        // changes.
                        if let matchReference {
                            fetched = TrackMatching.matches(
                                try TrackMatching.pool(in: library, sources: matchSources),
                                against: matchReference, window: matchWindow)
                        } else {
                            fetched = []
                        }
                    }
                    if !query.isEmpty {
                        let matched = Set(try library.searchTrackIds(
                            query: query, limit: Self.searchMatchLimit))
                        fetched = fetched.filter { matched.contains($0.id) }
                    }
                }
                if !query.isEmpty {
                    let here = Set(fetched.map(\.id))
                    let others = try library.searchAnywhere(
                        query: query, limit: limit, hiddenSources: searchHidden
                    ).filter { !here.contains($0.id) }
                    elsewhere = Set(others.map(\.id))
                    fetched += others
                }
            } catch {
                let message = error.localizedDescription
                await MainActor.run {
                    model.surfaceError("Library refresh failed: \(message)")
                }
                fetched = []
            }
            let rows = fetched
            let elsewhereIds = elsewhere
            let fetchedAt = ProcessInfo.processInfo.systemUptime
            // Immutable snapshot — the @Sendable MainActor closure
            // can't capture the mutated local `var` directly.
            let resolvedFromTitles = fromTitles
            // The heavy, pure part — the sort, the facet tallies and the
            // volume probes — still off the main thread. The landing
            // below is then assignments and one table reload; it used
            // to be a second of main thread at launch, with the
            // waveform links and every deck update queued behind it.
            let sorted = Self.sortedRows(
                rows, filter: filterSnapshot, order: sortSnapshot, elsewhere: elsewhereIds)
            let sortedIds = sorted.map(\.id)
            let sortedAt = ProcessInfo.processInfo.systemUptime
            let facetsPrepared = Self.computedFacets(
                rows, open: libraryOpen, fields: fieldsSnapshot, filter: filterSnapshot)
            let reachability = WaveformAppModel.probeVolumeReachability(
                for: rows, previous: reachabilityBefore)
            let preparedAt = ProcessInfo.processInfo.systemUptime
            await MainActor.run {
                let landingAt = ProcessInfo.processInfo.systemUptime
                self.tracks = rows
                self.elsewhereIds = elsewhereIds
                self.sessionFromTitles = resolvedFromTitles
                if self.sortOrder == sortSnapshot, self.filterState == filterSnapshot {
                    // Assigned outright. This used to compare the whole
                    // new list with the old one first, row by row and
                    // field by field on the main thread, to skip an
                    // invalidation that `tracksContentRevision` below
                    // causes anyway.
                    self.sortedTracks = sorted
                    self.sortedTrackIds = sortedIds
                    self.facets = facetsPrepared.facets
                    self.bpmBucketFacet = facetsPrepared.bpm
                } else {
                    self.recomputeSortedTracks()
                    self.recomputeFacets()
                }
                self.model.applyVolumeReachability(reachability)
                self.tracksContentRevision &+= 1
                self.isLoading = false
                let landedAt = ProcessInfo.processInfo.systemUptime
                let rowCount = rows.count
                LibraryListTiming.begin()
                LibraryListTiming.afterPaint {
                    let paintedAt = ProcessInfo.processInfo.systemUptime
                    LibraryListTiming.log(
                        rows: rowCount,
                        lead: clickedAt - pickedAt,
                        queued: startedAt - clickedAt,
                        fetch: fetchedAt - startedAt,
                        prepare: preparedAt - fetchedAt,
                        sort: sortedAt - fetchedAt,
                        hop: landingAt - preparedAt,
                        landing: landedAt - landingAt,
                        paint: paintedAt - landedAt,
                        total: paintedAt - pickedAt,
                        pass: LibraryListTiming.end(),
                        paintedAt: paintedAt)
                }
                // M11d-history: a reveal staged across this refresh
                // lands now that the rows are in. Always clears —
                // a track that vanished from the library drops the
                // reveal silently rather than ambushing a later
                // unrelated refresh.
                if let pending = self.pendingRevealTrackId {
                    self.pendingRevealTrackId = nil
                    if rows.contains(where: { $0.id == pending }) {
                        self.completeReveal(pending)
                    }
                }
                if preserveSelection {
                    // Prune to the visible (filtered + sorted) set, not the
                    // full `rows`, so a filter active across the refresh
                    // can't resurrect selection on now-hidden rows.
                    let visible = Set(self.sortedTrackIds)
                    self.rowSelection.selectedTrackIds =
                        preservedSelection.intersection(visible)
                    if let anchor = preservedAnchor,
                       self.rowSelection.selectedTrackIds.contains(anchor)
                    {
                        self.rowSelection.selectionAnchorId = anchor
                    } else {
                        self.rowSelection.selectionAnchorId =
                            self.rowSelection.selectedTrackIds.sorted().first
                    }
                    self.syncModelPrimarySelection()
                }
            }
        }
    }

    // MARK: - Bench

    /// Click through a fixed round of lists, once per entry of
    /// `LibraryBench.rounds`. See `LibraryBench`.
    private func runBenchIfAsked() async {
        guard LibraryBench.isAsked else { return }
        func pause(_ ms: UInt64) async { try? await Task.sleep(nanoseconds: ms * 1_000_000) }
        for _ in 0..<300 where !libraryModel.libraryIsOpen || libraryModel.importedSources.isEmpty {
            await pause(100)
        }
        // Launch has its own refreshes and analysis; let them finish.
        await pause(8_000)
        let round = benchRound()
        guard round.count > 2 else {
            LibraryListTiming.note("bench: no lists to click through")
            return
        }
        LibraryListTiming.note("bench: \(round.count) lists a round, \(LibraryBench.rounds.count) rounds")
        let filterWasFolded = filterBarCollapsed
        for (name, filterOpen) in LibraryBench.rounds {
            filterBarCollapsed = filterOpen ? false : filterWasFolded
            // The first pick of a round also pays for whatever the round
            // changed; it is labelled apart. It is a list
            // the round neither ends on nor starts with: picking the list
            // already showing does nothing.
            for (index, source) in ([round[round.count / 2]] + round).enumerated() {
                LibraryBench.label = index == 0 ? "[\(name), settling] " : "[\(name)] "
                let shown = LibraryListTiming.listsShown
                select(source)
                for _ in 0..<100 where LibraryListTiming.listsShown == shown { await pause(50) }
                // Whatever the main thread still does once the list is
                // up shows as this task being resumed late.
                var late: TimeInterval = 0
                for _ in 0..<25 {
                    let asked = LibraryListTiming.now
                    await pause(10)
                    late = max(late, LibraryListTiming.now - asked - 0.010)
                }
                if late > 0.020 {
                    LibraryListTiming.note(
                        "\(LibraryBench.label)then the main thread was held \(Int(late * 1_000)) ms more")
                }
            }
        }
        LibraryBench.label = ""
        filterBarCollapsed = filterWasFolded
        select(.allTracks)
        LibraryListTiming.note("bench: done")
    }

    /// The lists a round clicks through: imported playlists from the
    /// shortest to the longest, a whole imported library, the collection
    /// — ordered so the list on screen both grows and shrinks.
    private func benchRound() -> [LibrarySource] {
        let crates = libraryModel.importedSources
            .flatMap(\.crates)
            .filter { $0.trackCount > 0 }
            .sorted { ($0.trackCount, $0.id) < ($1.trackCount, $1.id) }
        guard crates.count >= 4, let group = libraryModel.importedSources.max(by: { $0.trackCount < $1.trackCount })
        else { return [] }
        let at = { (share: Double) in LibrarySource.importedCrate(id: crates[Int(Double(crates.count - 1) * share)].id) }
        let whole = LibrarySource.importedSource(kind: group.kind)
        return [at(0.1), at(0.5), at(1), at(0.2), whole, at(0.7), .allTracks, at(0.9), at(0)]
    }

    // MARK: - NSOpenPanel (Import Folder…)

    private func presentImportFolderPicker() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Import"
        panel.message = "Choose a folder of audio files to add to the library."
        if panel.runModal() == .OK, let url = panel.url {
            Task { @MainActor in
                await model.importLibraryFolder(url)
            }
        }
    }

    /// Manual picker for an external source. Serato is a folder (the
    /// `_Serato_` directory); Traktor / rekordbox / iTunes are single files
    /// (`collection.nml` / `rekordbox.xml` / `Library.xml`). The Preferences ▸ Library
    /// toggles are the primary, auto-scanning path — this is the
    /// pick-it-anywhere fallback (e.g. a library on an external drive).
    private func presentImportedSourcePicker(_ kind: ImportedSourceKind) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.prompt = "Import"
        switch kind {
        case .serato:
            // Serato 3: the `_Serato_` folder. Serato 4: its `master.sqlite`
            // (Library/Application Support/Serato/Library).
            panel.canChooseFiles = true
            panel.canChooseDirectories = true
            panel.message = "Choose a “_Serato_” folder, or Serato 4’s “master.sqlite”, to import."
        case .traktor:
            panel.canChooseFiles = true
            panel.canChooseDirectories = false
            panel.message = "Choose a Traktor “collection.nml” to import."
        case .rekordbox:
            panel.canChooseFiles = true
            panel.canChooseDirectories = false
            panel.message = "Choose a rekordbox “rekordbox.xml” export to import."
        case .itunes:
            panel.canChooseFiles = true
            panel.canChooseDirectories = false
            panel.message = "Choose an iTunes “Library.xml” to import."
        }
        if panel.runModal() == .OK, let url = panel.url {
            // With the Apple Music source on, picking an XML picks the
            // library Dub watches; importing it once beside the watched one
            // would have the two take the Apple Music node from each other.
            if kind == .itunes, model.itunesImportEnabled {
                model.chooseItunesLibrary(url.path)
                return
            }
            Task { @MainActor in
                await model.importExternalSource(kind, path: url.path)
            }
        }
    }
}

/// Notation mode for the LibraryView Key column. Persisted across
/// app launches via `@Stored("libraryKeyNotationMode")`.
/// Canonical Camelot is the default — it's the dominant
/// scratch-DJ convention (MixedInKey + Serato display) and the
/// notation Dub stores internally (`track_keys.key_notation`).
/// Musical notation (e.g. `C major`) is opt-in for users who
/// learned theory before they learned the wheel.
enum KeyNotationMode: String, CaseIterable, Identifiable {
    case camelot
    case musical

    var id: String { rawValue }

    /// Display name for the column header. Both modes name themselves
    /// (U-17): a bare "Key" said nothing about which notation the cells
    /// were in, and the toggle behind the header's right-click was
    /// undiscoverable.
    var columnLabel: String {
        switch self {
        case .camelot: return "Key · Camelot"
        case .musical: return "Key · Musical"
        }
    }

    /// Toggle helper — keeps the click handler's mutation logic
    /// out of the cell body so the cell stays a pure function of
    /// `(track, mode)`.
    var toggled: KeyNotationMode {
        switch self {
        case .camelot: return .musical
        case .musical: return .camelot
        }
    }
}

extension LibraryView {
    var keyColumnHeader: String { keyNotationMode.columnLabel }
}

struct LibraryColumnLayout {
    static let minWidth: CGFloat = 48
    static let maxWidth: CGFloat = 480
    /// The leading gutter before the first column (row colour chip /
    /// add button). It is the table's pinned `LibraryGutterColumn`.
    static let gutterWidth: CGFloat = 36
    /// Breathing room between the header label and the column divider,
    /// so the uppercase micro headers don't sit flush against the rule.
    /// Purely visual — `NSTableView` owns the resize hit zone.
    static let columnTrailingInset: CGFloat = 14
    /// Breathing room between the column divider (`|`) and the
    /// header label / row text. Without this the uppercase micro
    /// headers sit flush against the 1 px rule.
    static let columnLeadingInset: CGFloat = DubSpacing.sm
}

enum LibraryRowLayout {
    /// How strongly a track already played this session is drawn.
    static let playedAlpha: CGFloat = 0.4

    /// The size of the browser's text — track rows and the sidebar's
    /// nodes — is the DJ's to set (Preferences ▸ Browsing ▸ Text size).
    /// It was a fixed 14 pt, which read "much smaller than in Traktor"
    /// on the rig (Daniel, 2026-11-20). Traktor's own "14" and "21" are
    /// in its scaled units, not points, so the numbers do not carry
    /// over; the eye does.
    static let textSizeKey = "dub.libraryTextSize"
    static let textSizeRange: ClosedRange<Double> = 12...24
    static let defaultTextSize: Double = 18

    /// The stored size, inside the range; the default when none is stored.
    static var textSize: CGFloat {
        let stored = UserDefaults.standard.double(forKey: textSizeKey)
        let size = stored == 0 ? defaultTextSize : stored
        return CGFloat(min(max(size, textSizeRange.lowerBound), textSizeRange.upperBound))
    }

    /// Extra space between letters, growing with the size. The system
    /// font sets itself tighter and narrower as it gets bigger — its
    /// headline cut, from about 18 pt — and a list of track names in it
    /// reads as tall and squeezed ("a bit stretched vertically", Daniel,
    /// 2026-11-20). This gives back the openness of the small-text cut:
    /// none at 14 pt, a third of a point at 18.
    static var tracking: CGFloat { max(0, (textSize - 14) * 0.08) }

    /// A row's main text, and its smaller companions (counts, notes).
    static var font: Font { .system(size: textSize) }
    static var smallFont: Font { .system(size: max(textSize - 3, 10)) }

    /// A track row: the text and room around it, 31 pt at the default.
    static var estimatedHeight: CGFloat { (textSize * 1.7).rounded() }
    /// Space above and below a sidebar row's label, to match.
    static var sidebarRowPadding: CGFloat { (textSize * 0.25).rounded() }
    /// The column header: the 10 pt caps label with 4 pt above and
    /// below. Was AppKit's 28 pt default.
    static let headerHeight: CGFloat = 20
}

/// One row of the sidebar's tree, as values.
///
/// The rows were built by `LibraryView` itself, so every change to any of
/// its state — the pick, the loading flag, the list arriving — built all
/// of them again and left SwiftUI to compare what it got: with some
/// hundred playlists showing, about 90 ms of each click
/// (`LibraryBench`, 2026-11-20). A row that is a view of its own and
/// `Equatable` is skipped when its values are the ones it already shows,
/// which between two clicks is every row but the two whose highlight
/// moved.
///
/// `==` leaves the closures out, as it must. They are safe to keep from
/// an earlier build of the row because everything they capture is in the
/// comparison: the source they pick and the key they fold.
private struct SidebarNodeRow: View, Equatable {
    enum Arrow: Equatable { case none, closed, open }

    static let arrowWidth: CGFloat = 10

    var source: LibrarySource
    var icon: String
    var name: String
    var count: String?
    var countHelp: String?
    var arrow: Arrow = .none
    var arrowHelp: String = ""
    var foldKey: String = ""
    /// The space left of the arrow slot: the tree's indent.
    var leading: CGFloat
    var isSelected: Bool
    /// A node not built yet: dimmed, with a lock.
    var isAvailable: Bool = true
    /// The DJ's text size. The row reads it from the stored setting; it is
    /// carried so that a change of it is a change of the row.
    var textSize: CGFloat
    /// What the row drags as, onto a favourites slot.
    var dragPayload: String?
    var onPick: () -> Void
    var onFold: () -> Void = {}

    static func == (a: SidebarNodeRow, b: SidebarNodeRow) -> Bool {
        a.source == b.source && a.icon == b.icon && a.name == b.name && a.count == b.count
            && a.countHelp == b.countHelp && a.arrow == b.arrow && a.arrowHelp == b.arrowHelp
            && a.foldKey == b.foldKey && a.leading == b.leading && a.isSelected == b.isSelected
            && a.isAvailable == b.isAvailable && a.textSize == b.textSize
            && a.dragPayload == b.dragPayload
    }

    var body: some View {
        if let dragPayload {
            row.onDrag { NSItemProvider(object: dragPayload as NSString) }
        } else {
            row
        }
    }

    private var row: some View {
        HStack(spacing: DubSpacing.sm) {
            Group {
                if arrow != .none {
                    Button(action: onFold) {
                        Image(systemName: "chevron.right")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(DubColor.textTertiary)
                            .rotationEffect(.degrees(arrow == .open ? 90 : 0))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(arrowHelp)
                }
            }
            .frame(width: Self.arrowWidth)
            Image(systemName: icon)
                .frame(width: 16)
                .foregroundStyle(
                    isAvailable
                        ? (isSelected ? DubColor.textPrimary : DubColor.textSecondary)
                        : DubColor.textPlaceholder)
            Text(name)
                .libraryRowText()
                .foregroundStyle(isAvailable ? DubColor.textPrimary : DubColor.textPlaceholder)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 0)
            if let count {
                Text(count)
                    .font(LibraryRowLayout.smallFont)
                    .foregroundStyle(DubColor.textTertiary)
                    .monospacedDigit()
                    .help(countHelp ?? "")
            }
            if !isAvailable {
                Image(systemName: "lock.fill")
                    .font(.system(size: 9))
                    .foregroundStyle(DubColor.textPlaceholder)
                    .help("Coming soon.")
            }
        }
        .padding(.leading, leading)
        .padding(.trailing, DubSpacing.lg)
        .padding(.vertical, LibraryRowLayout.sidebarRowPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(isSelected ? DubColor.surface3 : Color.clear)
        .contentShape(Rectangle())
        .onTapGesture(perform: onPick)
    }
}

/// How long a list took to appear, in the unified log:
///
///     /usr/bin/log show --predicate 'subsystem == "com.dub.app" AND \
///         category == "list"' --last 5m --style compact
///
/// A click on a node should read as instant, and "it feels slow" does not
/// say whether the wait is the library's query, the sort, or the table.
/// `lead` is the pick reaching the library call, `queued` the wait for a
/// worker, `fetch` the library call with its rows crossing into Swift,
/// `prepare` the sort, facets and volume probe, `hop` the wait for the
/// main thread, `landing` the assignments there, and `paint` everything
/// the main thread then does before it next comes to rest.
///
/// `paint` is most of it, and none of it is our code running, so it is
/// split by the moments our code is called on the way (`Pass`): `wait`
/// until SwiftUI starts on the views, `update` until it has handed the
/// table its rows, `window` until the table is laid out — the rest of the
/// window's SwiftUI and its layout — `rows` until the last cell is, and
/// `draw` for what is left.
/// In Release builds too: one line a list, and a Debug build's numbers
/// say little about the app a DJ runs.
enum LibraryListTiming {
    private static let logger = Logger(subsystem: "com.dub.app", category: "list")

    static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    /// One list's arrival on the main thread, from the landing to rest.
    struct Pass {
        var landedAt: TimeInterval
        var firstBodyAt: TimeInterval?
        var libraryBodies = 0
        var windowBodies = 0
        var tableUpdatedAt: TimeInterval?
        var refill: TimeInterval = 0
        var tableLayoutAt: TimeInterval?
        var lastCellAt: TimeInterval?
        var cellLayout: TimeInterval = 0
        var cellLayouts = 0
        var cellsMoved = 0
    }

    @MainActor private static var pass: Pass?
    @MainActor private static var pickedAt: TimeInterval?
    /// Lists that have finished appearing, for `LibraryBench` to wait on.
    @MainActor private(set) static var listsShown = 0

    /// A node was picked. The library call starts a SwiftUI update later.
    @MainActor static func picked() { pickedAt = now }

    /// The pick this refresh answers, if one just happened.
    @MainActor static func takePick(before start: TimeInterval) -> TimeInterval {
        defer { pickedAt = nil }
        guard let pickedAt, start - pickedAt < 1 else { return start }
        return pickedAt
    }

    @MainActor static func begin() { pass = Pass(landedAt: now) }
    @MainActor static func end() -> Pass? {
        defer { pass = nil }
        listsShown += 1
        return pass
    }

    @MainActor static func libraryBody() {
        guard pass != nil else { return }
        pass?.libraryBodies += 1
        if pass?.firstBodyAt == nil { pass?.firstBodyAt = now }
    }
    @MainActor static func windowBody() {
        guard pass != nil else { return }
        pass?.windowBodies += 1
        if pass?.firstBodyAt == nil { pass?.firstBodyAt = now }
    }
    @MainActor static func tableUpdated(refill: TimeInterval) {
        guard pass != nil else { return }
        pass?.tableUpdatedAt = now
        pass?.refill += refill
    }
    @MainActor static func tableLayout() {
        guard pass != nil, pass?.tableLayoutAt == nil else { return }
        pass?.tableLayoutAt = now
    }
    @MainActor static var isTiming: Bool { pass != nil }
    @MainActor static func cellLaidOut(took: TimeInterval) {
        pass?.cellLayout += took
        pass?.cellLayouts += 1
        pass?.lastCellAt = now
        if pass?.tableLayoutAt == nil { pass?.tableLayoutAt = now - took }
    }
    @MainActor static func cellMoved() { pass?.cellsMoved += 1 }

    /// Run `body` when the main thread next goes idle: after the layout
    /// and display pass the current turn of the run loop has queued.
    @MainActor
    static func afterPaint(_ body: @escaping () -> Void) {
        let observer = CFRunLoopObserverCreateWithHandler(
            kCFAllocatorDefault, CFRunLoopActivity.beforeWaiting.rawValue, false, CFIndex.max
        ) { _, _ in body() }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }

    @MainActor
    static func log(
        rows: Int, lead: TimeInterval, queued: TimeInterval, fetch: TimeInterval,
        prepare: TimeInterval, sort: TimeInterval, hop: TimeInterval, landing: TimeInterval, paint: TimeInterval,
        total: TimeInterval, pass: Pass?, paintedAt: TimeInterval
    ) {
        let ms = { (t: TimeInterval) in Int((t * 1_000).rounded()) }
        var line = "\(LibraryBench.label)\(rows) rows: lead \(ms(lead)), queued \(ms(queued)), "
            + "fetch \(ms(fetch)), prepare \(ms(prepare)), sort \(ms(sort)), hop \(ms(hop)), landing \(ms(landing)), "
            + "paint \(ms(paint)), total \(ms(total)) ms"
        if let pass {
            // Each mark falls back to the one after it, so a phase our
            // code was never called in reads as 0 rather than as a gap.
            let rowsDone = pass.lastCellAt ?? paintedAt
            let tableAt = pass.tableLayoutAt ?? rowsDone
            let updatedAt = pass.tableUpdatedAt ?? tableAt
            let bodyAt = pass.firstBodyAt ?? updatedAt
            line += " | wait \(ms(bodyAt - pass.landedAt)), update \(ms(updatedAt - bodyAt)), "
                + "window \(ms(tableAt - updatedAt)), rows \(ms(rowsDone - tableAt)), "
                + "draw \(ms(paintedAt - rowsDone))"
                + " | bodies \(pass.libraryBodies)+\(pass.windowBodies), refill \(ms(pass.refill)), "
                + "cells \(pass.cellLayouts) in \(ms(pass.cellLayout)), moved \(pass.cellsMoved)"
        }
        logger.notice("\(line, privacy: .public)")
    }

    static func note(_ text: String) {
        logger.notice("\(text, privacy: .public)")
    }
}

/// The browser clicking through its own lists, so what a click costs can
/// be measured without a hand on the mouse — and measured again after a
/// change, on the same lists in the same order.
///
///     open Dub.app --args -dubLibraryBench 1
///
/// It picks a handful of lists of different lengths, in an order that
/// goes from short to long and back, and clicks through them once for
/// each entry of `rounds`. Each list is one `LibraryListTiming` line,
/// labelled with its round. Use a Release build: a Debug build's numbers
/// are several times these.
///
/// To find what a part of the browser costs, leave it out for a round
/// and take the difference. That is how the folded filter bar (290 ms of
/// a 670 ms click), the sidebar's rows (90) and the cells' SwiftUI hosts
/// (170) were found on 2026-11-20, none of which a profile named: the
/// time was all inside SwiftUI and AppKit.
enum LibraryBench {
    /// `filterOpen` runs the round with the filter bar unfolded, whatever
    /// the DJ has it set to; the bench puts it back.
    static let rounds: [(name: String, filterOpen: Bool)] = [
        ("as it is", false),
        ("filter bar open", true),
        ("as it is, again", false),
    ]

    static var isAsked: Bool { UserDefaults.standard.bool(forKey: "dubLibraryBench") }

    /// Goes in front of each timing line while the bench runs. Main
    /// thread only.
    static var label = ""
}

extension View {
    /// The browser's text: its size and its letter spacing.
    func libraryRowText() -> some View {
        font(LibraryRowLayout.font).tracking(LibraryRowLayout.tracking)
    }
}

/// Where a "Move…" crate context-menu item places the track within
/// its crate (M11d-next reorder without a drag, friendlier to verify
/// than a drag-and-drop reorder in the bespoke AppKit table).
enum CrateMove {
    case up
    case down
    case top
    case bottom
}

/// One item in a lazily-built menu.
enum LazyMenuEntry {
    case item(title: String, symbol: String, tint: NSColor?, action: () -> Void)
    case separator
}

/// A transparent click target that pops an `NSMenu` built **when it is
/// shown**, not when the view is built.
///
/// The colour swatch used a SwiftUI `Menu` purely to catch its click.
/// SwiftUI builds menu content eagerly, so every row carried ~10
/// pre-built palette items — and rebuilding the table constructed all
/// of them, ~1,160 menu items per frame during a resize drag. That was
/// the dominant term in a ~1.15 ms row rebuild.
///
/// AppKit builds a menu when it opens. This is the same reason the row
/// right-click menu is built in
/// `LibraryTable.Coordinator.menuNeedsUpdate(_:)` rather than with
/// SwiftUI's `.contextMenu` — see the note there.
struct LazyMenuClickTarget: NSViewRepresentable {
    /// Evaluated on click. Cheap to *store*, which is the whole point.
    let entries: () -> [LazyMenuEntry]

    func makeNSView(context: Context) -> NSView {
        let view = ClickView()
        view.entries = entries
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        (nsView as? ClickView)?.entries = entries
    }

    final class ClickView: NSView {
        var entries: (() -> [LazyMenuEntry])?

        /// NSMenuItem holds its target weakly; without keeping the
        /// targets alive the actions would die before they dispatch.
        /// Same hazard `Coordinator.menuActionAnchors` guards against.
        private var anchors: [LibraryMenuActionTarget] = []

        override func mouseDown(with event: NSEvent) {
            guard let entries = entries?(), !entries.isEmpty else { return }
            anchors.removeAll()
            let menu = NSMenu()
            for entry in entries {
                switch entry {
                case .separator:
                    menu.addItem(.separator())
                case let .item(title, symbol, tint, action):
                    let item = NSMenuItem(
                        title: title,
                        action: #selector(LibraryMenuActionTarget.dubMenuPerform(_:)),
                        keyEquivalent: "")
                    let target = LibraryMenuActionTarget(action)
                    anchors.append(target)
                    item.target = target
                    item.image = .menuIcon(symbol: symbol, tint: tint)
                    menu.addItem(item)
                }
            }
            menu.popUp(positioning: nil, at: NSPoint(x: 0, y: bounds.height), in: self)
        }
    }
}

/// Tiny `NSObject` wrapper so an `NSMenuItem` can fire a Swift
/// closure. `NSMenuItem` only accepts an Objective-C-style
/// (`target`, `action:`) pair; this class bridges that to a
/// `() -> Void` closure. Lifetime is managed by the Coordinator
/// (see `menuActionAnchors`) because `NSMenuItem.target` is weak.
///
/// IMPORTANT: the action method MUST NOT be named `perform(_:)`.
/// Selector `perform:` collides with the long-deprecated
/// `-[NSObject perform:]` method (an old alias for
/// `performSelector:` that still lives in the Obj-C runtime).
/// When AppKit dispatches the menu item action by selector
/// `perform:`, the runtime resolves it against the base NSObject
/// implementation instead of our override (the signatures differ
/// enough that the override does not actually shadow it) and the
/// closure silently never fires. The menu item visibly clicks,
/// no exception is thrown, and "nothing happens" — a UI bug
/// class that wasted multiple debugging rounds before the
/// collision was identified. Using a project-scoped name like
/// `dubMenuPerform:` sidesteps the collision entirely.
final class LibraryMenuActionTarget: NSObject {
    private let work: () -> Void

    init(_ work: @escaping () -> Void) {
        self.work = work
    }

    @objc func dubMenuPerform(_ sender: Any?) {
        work()
    }
}

/// Resigns library search focus on any click that lands outside
/// an editable text field. SwiftUI `@FocusState` alone is
/// unreliable with AppKit-hosted table rows.
///
/// ## SwiftUI ↔ AppKit bridge contract
///
/// **Snapshot props**: none. The bridge has no SwiftUI inputs; it
/// exists purely as a parent-attached background that installs a
/// global mouse-down monitor on `makeNSView`.
///
/// **Closure props**: none. Side-effect-only — the monitor calls
/// `NSApp.keyWindow?.makeFirstResponder(nil)` directly.
///
/// **Lifecycle**: the local-monitor handle is owned by the
/// `Coordinator`. `dismantleNSView` calls `uninstall()` which
/// removes the monitor; without this the monitor outlives the
/// SwiftUI view tree and fires against a stale window.
///
/// **Hit-test contract**: the hit-test for "is the click on an
/// editable text view?" runs at the `contentView` of the key
/// window using `event.locationInWindow` (NOT converted). Using
/// converted coordinates produced false positives on the search
/// field and broke the dismiss.
private struct LibraryTextFocusDismissMonitor: NSViewRepresentable {
    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSView {
        let view = NSView(frame: .zero)
        context.coordinator.install()
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {}

    static func dismantleNSView(_ nsView: NSView, coordinator: Coordinator) {
        coordinator.uninstall()
    }

    final class Coordinator {
        private var monitor: Any?

        func install() {
            guard monitor == nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { event in
                guard Self.isEditableTextFirstResponder() else { return event }
                guard !Self.eventTargetsEditableText(event) else { return event }
                NSApp.keyWindow?.makeFirstResponder(nil)
                return event
            }
        }

        func uninstall() {
            if let monitor {
                NSEvent.removeMonitor(monitor)
            }
            monitor = nil
        }

        private static func isEditableTextFirstResponder() -> Bool {
            guard let responder = NSApp.keyWindow?.firstResponder else { return false }
            if responder is NSTextView { return true }
            if let field = responder as? NSTextField, field.isEditable {
                return true
            }
            return false
        }

        private static func eventTargetsEditableText(_ event: NSEvent) -> Bool {
            // `NSView.hitTest(_:)` expects the point in the
            // receiver's superview coordinate space. Window
            // coordinates ARE the contentView's effective parent
            // space, so pass `locationInWindow` directly — do not
            // convert into contentView-local coordinates first.
            guard let window = event.window,
                  let contentView = window.contentView
            else { return false }
            var candidate: NSView? = contentView.hitTest(event.locationInWindow)
            while let view = candidate {
                if view is NSTextView { return true }
                if let field = view as? NSTextField, field.isEditable { return true }
                candidate = view.superview
            }
            return false
        }
    }
}

// MARK: - Conditional view modifier

private extension View {
    @ViewBuilder
    func `if`<Transform: View>(
        _ condition: Bool,
        transform: (Self) -> Transform
    ) -> some View {
        if condition {
            transform(self)
        } else {
            self
        }
    }
}

// MARK: - LibraryTrack analysis patch

private extension LibraryTrack {
    func patchedAfterAnalysis(_ update: LibraryRowAnalysisUpdate) -> LibraryTrack {
        LibraryTrack(
            id: id,
            title: title,
            artist: artist,
            album: album,
            genre: genre,
            year: year,
            bpm: update.bpm ?? bpm,
            key: update.key ?? key,
            durationMs: durationMs,
            versionTokens: versionTokens,
            potentialDuplicateId: potentialDuplicateId,
            source: source,
            primaryVolumeUuid: primaryVolumeUuid,
            primaryVolumeMountPoint: primaryVolumeMountPoint,
            primaryRelativePath: primaryRelativePath,
            isAnalyzed: update.isAnalyzed || isAnalyzed,
            keyDisagreement: keyDisagreement,
            comment: comment,
            composer: composer,
            trackNumber: trackNumber,
            gridLocked: gridLocked,
            gridDriftQuality: gridDriftQuality,
            rating: rating,
            color: color,
            crateOrdinal: crateOrdinal,
            // Analysis can land a second grid on a track that already
            // had an imported one, so the ⚠ has to survive the patch;
            // the row is only re-fetched on the next refresh.
            bpmDisagreement: bpmDisagreement,
            tempoMapKind: tempoMapKind,
            tempoBpmMin: tempoBpmMin,
            tempoBpmMax: tempoBpmMax,
            extras: extras)
    }
}

// MARK: - Relocate sheet

/// Modal sheet driving the M11d.4 Relocate workflow per PRD §8.5.5.
///
/// The user points Dub at a directory; the sheet walks the directory
/// via the FFI's `try_relocate_candidate`, which decodes each
/// candidate file, computes its Chromaprint fingerprint, and commits
/// a fresh `track_files` row for every missing track that matches
/// the candidate's `(fingerprint similarity ≥ 0.98, |duration| < 200 ms)`
/// pair. The original (missing) `track_files` row is left intact —
/// PRD §8.5.5 mandates that metadata is never deleted when a file
/// goes missing, so when the touring SSD comes back online the
/// previous path resurrects on its own.
private struct RelocateSheet: View {
    @ObservedObject var model: WaveformAppModel
    /// Library/analysis state passed through from the parent.
    /// See `LibraryView.libraryModel`'s doc comment for the
    /// performance rationale.
    @ObservedObject var libraryModel: LibraryAppModel
    @Binding var isPresented: Bool
    @State private var lastRunSummary: (matched: UInt32, unmatched: UInt32)? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: DubSpacing.lg) {
            HStack(spacing: DubSpacing.sm) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red.opacity(0.85))
                Text("Relocate Missing Files")
                    .font(DubFont.title)
            }
            Text(headline)
                .font(DubFont.body)
                .foregroundStyle(DubColor.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            if let summary = lastRunSummary {
                summaryView(summary)
            }

            if libraryModel.relocateInProgress {
                HStack(spacing: DubSpacing.sm) {
                    ProgressView()
                        .controlSize(.small)
                    Text("Scanning candidate folder…")
                        .font(DubFont.micro)
                        .foregroundStyle(DubColor.textSecondary)
                }
            }

            HStack {
                Button("Close") { isPresented = false }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button(action: presentMatchFolderPicker) {
                    Text("Match Folder…")
                }
                .keyboardShortcut(.defaultAction)
                .disabled(libraryModel.relocateInProgress || libraryModel.missingTrackCount == 0)
            }
        }
        .padding(DubSpacing.xl)
        .frame(minWidth: 460, idealWidth: 520, maxWidth: 640)
        .background(DubColor.surface0)
    }

    private var headline: String {
        if libraryModel.missingTrackCount == 0 {
            return "All known files are reachable. Nothing to relocate right now."
        }
        let n = libraryModel.missingTrackCount
        let label = n == 1 ? "track is" : "tracks are"
        return "\(n) \(label) currently flagged as missing. Pick a folder Dub should search — files matching by fingerprint and duration will be reattached without disturbing the original library entries."
    }

    @ViewBuilder
    private func summaryView(_ summary: (matched: UInt32, unmatched: UInt32)) -> some View {
        if summary.matched == 0 && summary.unmatched == 0 {
            EmptyView()
        } else {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Image(systemName: summary.matched > 0
                          ? "checkmark.circle.fill"
                          : "info.circle")
                        .foregroundStyle(summary.matched > 0 ? Color.green : DubColor.textSecondary)
                    Text(
                        summary.matched > 0
                            ? "Relocated \(summary.matched) of \(summary.matched + summary.unmatched) missing tracks."
                            : "No matches in the supplied folder."
                    )
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textPrimary)
                }
                if summary.unmatched > 0 {
                    Text("\(summary.unmatched) still missing. Try another folder or re-import.")
                        .font(DubFont.micro)
                        .foregroundStyle(DubColor.textTertiary)
                        .padding(.leading, 20)
                }
            }
            .padding(.vertical, DubSpacing.xs)
        }
    }

    private func presentMatchFolderPicker() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Match"
        panel.message = "Choose the folder that now holds the relocated files."
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task { @MainActor in
            let result = await model.runRelocate(matchingFolder: url)
            lastRunSummary = result
        }
    }
}


/// A search lists the matches from the list on screen first and the
/// matches from the rest of the library under them.
enum LibrarySearchGroups {
    /// `rows` with the ones from elsewhere moved to the end. Each group
    /// keeps the order it came in, so a column sort sorts within both.
    static func hereFirst(_ rows: [LibraryTrack], elsewhere: Set<String>) -> [LibraryTrack] {
        hereFirst(rows, id: \.id, elsewhere: elsewhere)
    }

    static func hereFirst<Row>(
        _ rows: [Row], id: (Row) -> String, elsewhere: Set<String>
    ) -> [Row] {
        guard !elsewhere.isEmpty else { return rows }
        return rows.filter { !elsewhere.contains(id($0)) }
            + rows.filter { elsewhere.contains(id($0)) }
    }

    /// The row the divider is drawn above: the first one from elsewhere.
    static func firstElsewhere(_ rows: [LibraryTrack], elsewhere: Set<String>) -> String? {
        firstElsewhere(rows.map(\.id), elsewhere: elsewhere)
    }

    static func firstElsewhere(_ ids: [String], elsewhere: Set<String>) -> String? {
        guard !elsewhere.isEmpty else { return nil }
        return ids.first { elsewhere.contains($0) }
    }

    /// What the search found where, under the search field. `nil` when
    /// no search is on.
    static func caption(
        shown: [String], elsewhere: Set<String>, searching: Bool, inCollection: Bool
    ) -> String? {
        guard searching else { return nil }
        let others = shown.filter { elsewhere.contains($0) }.count
        let here = shown.count - others
        let place = inCollection ? "in your collection" : "in this list"
        return "\(here) \(place) · \(others) elsewhere"
    }
}
