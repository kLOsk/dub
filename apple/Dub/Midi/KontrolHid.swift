//
//  KontrolHid.swift
//  Dub
//
//  The F1's USB port: a plain HID device, which macOS hands to any app
//  that asks and to several at once.
//

import Foundation
import IOKit.hid

final class KontrolHid: KontrolLink {
    let layout: KontrolLayout
    private let queue: DispatchQueue
    private let tell: (KontrolNews) -> Void
    private let manager = IOHIDManagerCreate(kCFAllocatorDefault, IOOptionBits(kIOHIDOptionsTypeNone))
    private var device: IOHIDDevice?

    init(_ layout: KontrolLayout, on queue: DispatchQueue, tell: @escaping (KontrolNews) -> Void) {
        self.layout = layout
        self.queue = queue
        self.tell = tell
    }

    func start() {
        let wanted = [kIOHIDVendorIDKey: KontrolLayout.usbVendor, kIOHIDProductIDKey: layout.usbProduct]
        IOHIDManagerSetDeviceMatching(manager, wanted as CFDictionary)
        let me = Unmanaged.passUnretained(self).toOpaque()
        IOHIDManagerRegisterDeviceMatchingCallback(manager, { me, _, _, device in
            KontrolHid.this(me)?.came(device)
        }, me)
        IOHIDManagerRegisterDeviceRemovalCallback(manager, { me, _, _, device in
            KontrolHid.this(me)?.gone(device)
        }, me)
        IOHIDManagerRegisterInputReportCallback(manager, { me, _, sender, _, _, bytes, count in
            KontrolHid.this(me)?.said(Array(UnsafeBufferPointer(start: bytes, count: count)), by: sender)
        }, me)
        IOHIDManagerSetDispatchQueue(manager, queue)
        let opened = IOHIDManagerOpen(manager, IOOptionBits(kIOHIDOptionsTypeNone))
        if opened != kIOReturnSuccess {
            dubLog.error("\(self.layout.device, privacy: .public): not opened (\(opened, privacy: .public))")
        }
        IOHIDManagerActivate(manager)
    }

    func write(_ frame: [UInt8]) {
        guard let device, let id = frame.first else { return }
        let sent = IOHIDDeviceSetReport(device, kIOHIDReportTypeOutput, CFIndex(id), frame, frame.count)
        if sent != kIOReturnSuccess {
            dubLog.error("\(self.layout.device, privacy: .public): lights (\(sent, privacy: .public))")
        }
    }

    func writeNow(_ frame: [UInt8]) { write(frame) }

    private static func this(_ me: UnsafeMutableRawPointer?) -> KontrolHid? {
        me.map { Unmanaged<KontrolHid>.fromOpaque($0).takeUnretainedValue() }
    }

    private func came(_ new: IOHIDDevice) {
        // A second one of the same would share the first one's map and lights.
        guard device == nil else { return }
        device = new
        tell(.came)
        // It speaks only when something moves. Unasked, the first press
        // would be taken for how things stood.
        if let stands = ask(new) { tell(.said(stands)) }
    }

    private func ask(_ device: IOHIDDevice) -> [UInt8]? {
        guard let id = layout.reportID else { return nil }
        var report = [UInt8](repeating: 0, count: layout.reportLength), length = report.count
        let got = IOHIDDeviceGetReport(device, kIOHIDReportTypeInput, CFIndex(id), &report, &length)
        return got == kIOReturnSuccess ? Array(report.prefix(length)) : nil
    }

    private func gone(_ old: IOHIDDevice) {
        guard device == old else { return }
        device = nil
        tell(.gone)
    }

    private func said(_ report: [UInt8], by sender: UnsafeMutableRawPointer?) {
        guard let device, sender == Unmanaged.passUnretained(device).toOpaque() else { return }
        tell(.said(report))
    }
}
