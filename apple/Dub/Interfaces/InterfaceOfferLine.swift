//
//  InterfaceOfferLine.swift
//  Dub
//

/// What the status strip needs to ask about an interface.
struct InterfaceOfferLine {
    let name: String
    let open: () -> Void
}
