//
//  ImportOrder.swift
//  Dub
//

/// Whose beat grid, key and hot cues a track gets when more than one app has
/// it, as the DJ sees it: only the apps that are switched on. The library
/// keeps an order for all of them, so an app switched on again finds its
/// old place.
struct ImportOrder: Equatable {
    /// Every app with grids and cues, first first (`Library::import_order`).
    let all: [String]
    /// The apps switched on.
    let on: Set<String>

    var shown: [String] { all.filter(on.contains) }

    /// With one app there is nothing to put in order.
    var isChoice: Bool { shown.count > 1 }

    /// The whole order with `app` one place higher among those shown.
    func raising(_ app: String) -> [String] {
        guard let place = shown.firstIndex(of: app), place > 0,
              let from = all.firstIndex(of: app), let to = all.firstIndex(of: shown[place - 1])
        else { return all }
        var order = all
        order.swapAt(from, to)
        return order
    }

    /// "Traktor, then Serato".
    var names: String {
        shown.map(Self.name).joined(separator: ", then ")
    }

    static func name(_ app: String) -> String {
        ImportedSourceKind(rawValue: app)?.label ?? app
    }
}
