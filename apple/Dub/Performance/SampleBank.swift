import Foundation

/// One loaded sampler slot as persisted: the file, and the Quick
/// Scratch pad it sits on, if any.
struct SampleSlot: Codable, Equatable {
    var url: URL
    /// Quick Scratch pad (0-based, `< SampleBank.quickScratchCount`)
    /// this sample answers to on the deck columns, or `nil`. One slot
    /// per pad — see `SampleBank.setQuickScratch`.
    var quickScratch: Int?
    /// The DJ's own name for the pad, set with Rename…; `nil` shows the
    /// filename. Optional so a table persisted before it decodes as-is.
    var name: String?
    /// Whether its Quick Scratch record brings the sound back as the platter
    /// comes round, `nil` for what its length makes of it; and how many
    /// semitones it is tuned. Optional for the same reason.
    var everyTurn: Bool?
    var tone: Int?
    /// The colour of its Quick Scratch sleeve, out of the palette the tracks
    /// are labelled with (`DubColor.trackLabel`); `nil` is plain card.
    var color: String?

    init(url: URL, quickScratch: Int? = nil, name: String? = nil) {
        self.url = url
        self.quickScratch = quickScratch
        self.name = name
    }
}

/// Why a loaded slot has no sound behind it. The pad keeps its place
/// and name — the DJ put it there — but must not look ready: a name
/// with no shape read as "still loading" (rig, 2026-11-16).
enum SampleFault: Equatable {
    /// The file was moved or deleted since it went on the pad.
    case missing(String)
    /// The file is there and the decoder refused it.
    case unreadable(String)

    /// The word the pad wears.
    var badge: String {
        switch self {
        case .missing: "MISSING"
        case .unreadable: "UNREADABLE"
        }
    }

    /// The notice a press or a push raises.
    var sentence: String {
        switch self {
        case .missing(let file): "\(file) is gone. Drop a sample on the pad."
        case .unreadable(let file): "\(file) could not be read. Drop another sample on the pad."
        }
    }
}

/// The sampler: eight positional slots, each holding a sample file or
/// nothing (M17 §7.1).
///
/// One table for both surfaces. Prep's SAMPLES shelf loads slot *n*;
/// Performance's SAMPLER fires slot *n*; and a slot **tagged** with a
/// Quick Scratch pad (§7.2) is what that pad puts on a deck. There used
/// to be two things here — a plain list ("the bank") and a separate
/// four-pad binding layer configured in Preferences with its own gain
/// and output — and a slot loaded on the shelf was not, by itself, a
/// pad you could fire. Now it is, and Quick Scratch is a tag on it
/// rather than a third table.
///
/// **Slots are positional.** Unloading slot 2 leaves 3 where it was: a
/// pad is a place the hand learns, and a list that slid left on every
/// unload would move every pad above it. The earlier list-backed bank
/// did exactly that, against its own doc comment.
struct SampleBank: Equatable {
    /// Eight, laid out on the shelf as two rows of four (1–4 over 5–8).
    /// The engine is the authority at runtime (`sampler_slot_count`);
    /// this is the persisted width.
    static let count = 8
    /// Quick Scratch pads per deck column. Four: a row of them sits
    /// under the loop, and four is what a hand finds without looking.
    static let quickScratchCount = 4

    private var slots: [SampleSlot?]

    init() {
        slots = Array(repeating: nil, count: Self.count)
    }

    /// A bank with `urls` in slots 0, 1, 2… — how a legacy list-form
    /// bank migrates, and a convenience for tests.
    init(urls: [URL]) {
        self.init()
        for (index, url) in urls.prefix(Self.count).enumerated() {
            slots[index] = SampleSlot(url: url)
        }
    }

    /// What the pads hold until the DJ has put a sample on one: the voice
    /// on the upper four, which are also the four Quick Scratch pads, and
    /// the gear below.
    static let starters = [
        "Ahh", "Fresh", "Ah Yeah", "Bass",
        "Siren Stab", "Siren Dive", "Snare Fat Thunder", "Laser Dub",
    ]

    /// The starting pads, from the library's own copies in `folder`. A sound
    /// that is not there leaves its pad empty.
    static func starter(in folder: URL) -> SampleBank {
        var bank = SampleBank()
        for (index, name) in starters.enumerated() {
            let file = folder.appendingPathComponent("\(name).flac")
            guard FileManager.default.fileExists(atPath: file.path) else { continue }
            bank.load(file, into: index)
            if index < quickScratchCount { bank.setQuickScratch(index, for: index) }
        }
        return bank
    }

    /// Restore from [`persisted`]. Unreadable input comes back empty
    /// rather than throwing — the bank is read while building a view.
    ///
    /// Three generations of this string exist: the plain `[URL]` list,
    /// the positional `[URL?]` table, and the `[SampleSlot?]` table with
    /// tags. The first two are the same JSON shape (strings and nulls),
    /// and decode into the third with no tags, so nobody's samples
    /// vanish on upgrade.
    init(persisted: String) {
        let tagged: [SampleSlot?] = SlotPersistence.decodeSlots(persisted, count: Self.count)
        if tagged.contains(where: { $0 != nil }) {
            slots = tagged
            return
        }
        let plain: [URL?] = SlotPersistence.decodeSlots(persisted, count: Self.count)
        slots = plain.map { $0.map { SampleSlot(url: $0) } }
    }

    var persisted: String { SlotPersistence.encodeSlots(slots) }

    /// Every slot, in slot order; `nil` is empty.
    var all: [URL?] { slots.map { $0?.url } }

    /// The loaded files, in slot order.
    var loaded: [URL] { slots.compactMap { $0?.url } }

    var isEmpty: Bool { loaded.isEmpty }

    /// The file in slot `index`, or `nil` when empty or out of range.
    func slot(_ index: Int) -> URL? {
        slots.indices.contains(index) ? slots[index]?.url : nil
    }

    /// What slot `index` reads as on its pads: the DJ's name for it,
    /// else the filename; `nil` when empty.
    func label(_ index: Int) -> String? {
        guard slots.indices.contains(index), let slot = slots[index] else { return nil }
        return slot.name ?? Self.label(for: slot.url)
    }

    /// The DJ's own name for slot `index`, if they gave it one.
    func customName(_ index: Int) -> String? {
        slots.indices.contains(index) ? slots[index]?.name : nil
    }

    /// Name slot `index`; blank or `nil` goes back to the filename. An
    /// empty slot has nothing to name.
    mutating func rename(_ index: Int, to name: String?) {
        guard slots.indices.contains(index), slots[index] != nil else { return }
        let trimmed = name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        slots[index]?.name = trimmed.isEmpty ? nil : trimmed
    }

    /// Put `url` in slot `index`, replacing whatever was there. Dropping
    /// onto a full slot is the same gesture as filling an empty one, and
    /// the slot keeps its Quick Scratch tag — the tag names the pad, not
    /// the file. A name does not survive, nor a sleeve's colour: they went
    /// with the sound that left.
    mutating func load(_ url: URL, into index: Int) {
        guard slots.indices.contains(index) else { return }
        slots[index] = SampleSlot(url: url, quickScratch: slots[index]?.quickScratch)
    }

    mutating func unload(_ index: Int) {
        guard slots.indices.contains(index) else { return }
        slots[index] = nil
    }

    // MARK: - Quick Scratch tags

    /// The Quick Scratch pad slot `index` answers to, if any.
    func quickScratchTag(_ index: Int) -> Int? {
        slots.indices.contains(index) ? slots[index]?.quickScratch : nil
    }

    /// The sampler slot on Quick Scratch pad `pad`, or `nil` when the
    /// pad is empty.
    func quickScratchSlot(pad: Int) -> Int? {
        slots.firstIndex { $0?.quickScratch == pad }
    }

    /// Tag slot `index` with Quick Scratch pad `pad`, or clear its tag
    /// with `nil`. A pad names one slot, so the tag moves: tagging slot
    /// 5 with pad 2 untags whichever slot had pad 2. An empty slot
    /// cannot be tagged.
    mutating func setQuickScratch(_ pad: Int?, for index: Int) {
        guard slots.indices.contains(index), slots[index] != nil else { return }
        if let pad {
            guard (0..<Self.quickScratchCount).contains(pad) else { return }
            for i in slots.indices where slots[i]?.quickScratch == pad {
                slots[i]?.quickScratch = nil
            }
        }
        slots[index]?.quickScratch = pad
    }

    /// The colour of the sleeve slot `index` stands in on its pad.
    func color(_ index: Int) -> String? {
        slots.indices.contains(index) ? slots[index]?.color : nil
    }

    mutating func setColor(_ token: String?, for index: Int) {
        guard slots.indices.contains(index) else { return }
        slots[index]?.color = token
    }

    // MARK: - The scratch record

    /// How a slot's sample is pressed for scratching.
    struct Pressing: Equatable {
        /// `nil`: a sample of up to two turns comes back, a longer one plays
        /// once.
        var everyTurn: Bool?
        var tone = 0
    }

    /// How far TONE goes, either way: the engine's own limit.
    static let toneRange = 12

    /// `nil` for a slot no Quick Scratch pad plays.
    func pressing(_ index: Int) -> Pressing? {
        guard slots.indices.contains(index), let slot = slots[index], slot.quickScratch != nil
        else { return nil }
        return Pressing(everyTurn: slot.everyTurn, tone: slot.tone ?? 0)
    }

    mutating func setEveryTurn(_ on: Bool, for index: Int) {
        guard slots.indices.contains(index) else { return }
        slots[index]?.everyTurn = on
    }

    mutating func setTone(_ semitones: Int, for index: Int) {
        guard slots.indices.contains(index) else { return }
        let held = min(max(semitones, -Self.toneRange), Self.toneRange)
        slots[index]?.tone = held == 0 ? nil : held
    }

    /// Display name for a slot — the filename, which is what a DJ
    /// recognises, without its ending: a pad is narrow, and ".flac" on
    /// every one of them told nobody anything (2026-12-27). Full path is
    /// the tooltip's job.
    static func label(for url: URL) -> String {
        url.deletingPathExtension().lastPathComponent
    }
}

/// Encoding for the slot tables (M17).
///
/// Extracted because the sampler and Quick Scratch need the same
/// contract, and it is the contract rather than the payload that
/// matters: a preferences string that is empty, truncated, or written
/// by another build must resolve to *nothing bound* rather than
/// throwing at the call site, which for these types is a keypress or
/// a view build.
enum SlotPersistence {

    /// Decode a fixed-width slot table, padding or trimming to `count`.
    ///
    /// Normalising rather than rejecting means changing the slot count
    /// later (§7.1 keeps widening on the table) does not reset
    /// everyone's bindings.
    static func decodeSlots<Slot: Decodable>(_ persisted: String, count: Int) -> [Slot?] {
        var slots = [Slot?](repeating: nil, count: count)
        guard let data = persisted.data(using: .utf8),
            let decoded = try? JSONDecoder().decode([Slot?].self, from: data)
        else {
            return slots
        }
        for (index, slot) in decoded.prefix(count).enumerated() {
            slots[index] = slot
        }
        return slots
    }

    static func encodeSlots<Slot: Encodable>(_ slots: [Slot?]) -> String {
        guard let data = try? JSONEncoder().encode(slots),
            let text = String(data: data, encoding: .utf8)
        else {
            return ""
        }
        return text
    }
}
