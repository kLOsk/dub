//
//  KeyLine.swift
//  Dub
//

/// One line of the Keys page: an action, or the same one on both decks.
struct KeyLine: Hashable {
    /// What stands in the first column: deck A's, or the only one.
    let first: DubAction
    let deckB: DubAction?

    init(of action: DubAction) {
        first = action.onDecks?.a ?? action
        deckB = action.onDecks?.b
    }
}
