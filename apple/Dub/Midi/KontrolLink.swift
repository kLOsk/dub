//
//  KontrolLink.swift
//  Dub
//

import Foundation

/// One kind of Traktor Kontrol on its USB port. Everything here, and all it
/// says, is on the queue it was given.
protocol KontrolLink: AnyObject {
    var layout: KontrolLayout { get }
    /// Look for it, now and for good.
    func start()
    func write(_ frame: [UInt8])
    /// The same, and be done with it: Dub is about to be gone.
    func writeNow(_ frame: [UInt8])
}

enum KontrolNews {
    case came
    case said([UInt8])
    case gone
}
