//
//  UsbInterfaceWatch.swift
//  Dub
//
//  Says when an interface comes or goes that Dub talks to over USB itself.
//  CoreAudio does not know the SL 1 (no driver of it runs on a current
//  Mac), so its own word of devices coming and going never covers it. The
//  sound is the engine's business, `crates/dub-audio/src/sl1`.
//

import Foundation
import IOKit
import IOKit.usb

final class UsbInterfaceWatch {

    /// The Rane / Serato SL 1, as the engine looks for it.
    static let sl1 = (vendor: 0x13E5, product: 0x0001)

    private let changed: @MainActor () -> Void
    private let port: IONotificationPortRef
    private var notices: [io_iterator_t] = []

    /// `changed` is called on the main thread for as long as this lives, not
    /// for what is plugged in already. Nil when macOS will not tell.
    init?(_ box: (vendor: Int, product: Int) = sl1, changed: @escaping @MainActor () -> Void) {
        guard let port = IONotificationPortCreate(kIOMainPortDefault) else { return nil }
        self.changed = changed
        self.port = port
        IONotificationPortSetDispatchQueue(port, .main)
        let me = Unmanaged.passUnretained(self).toOpaque()
        for notice in [kIOMatchedNotification, kIOTerminatedNotification] {
            guard let matching = IOServiceMatching(kIOUSBDeviceClassName) as NSMutableDictionary? else { continue }
            matching[kUSBVendorID] = box.vendor
            matching[kUSBProductID] = box.product
            var found: io_iterator_t = 0
            let status = IOServiceAddMatchingNotification(port, notice, matching, { me, found in
                guard let me, UsbInterfaceWatch.drain(found) else { return }
                let watch = Unmanaged<UsbInterfaceWatch>.fromOpaque(me).takeUnretainedValue()
                MainActor.assumeIsolated { watch.changed() }
            }, me, &found)
            guard status == KERN_SUCCESS else { continue }
            // Only once it has been read to the end is the next one told.
            Self.drain(found)
            notices.append(found)
        }
        guard notices.count == 2 else { return nil }
    }

    deinit {
        notices.forEach { IOObjectRelease($0) }
        IONotificationPortDestroy(port)
    }

    /// Whether there was anything.
    @discardableResult
    private static func drain(_ found: io_iterator_t) -> Bool {
        var any = false
        while case let service = IOIteratorNext(found), service != 0 {
            any = true
            IOObjectRelease(service)
        }
        return any
    }
}
