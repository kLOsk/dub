//
//  KontrolUsb.swift
//  Dub
//
//  The first X1's USB port. It is no HID device and speaks Native
//  Instruments' own way, for which macOS has had no driver since Catalina;
//  so nobody else wants it and Dub opens it whole. What it says comes in on
//  one pipe, its lights go out on another, and each frame of lights is
//  answered with a byte that has to be fetched.
//

import Foundation
import IOKit
import IOUSBHost

final class KontrolUsb: KontrolLink {
    let layout: KontrolLayout
    private let queue: DispatchQueue
    private let tell: (KontrolNews) -> Void

    private static let said = 0x84, lights = 0x01, answer = 0x81
    /// `kIOMessageServiceIsTerminated`, a macro Swift does not see.
    private static let terminated: UInt32 = 0xE000_0010
    /// Reads that fail in a row before it is given up until it is plugged
    /// in again.
    private static let patience = 20

    private var notices: IONotificationPortRef?
    private var arrivals: [io_iterator_t] = [0, 0]
    /// Held open only when nobody had switched the X1 on yet.
    private var whole: IOUSBHostDevice?
    private var opened: IOUSBHostInterface?
    private var input: IOUSBHostPipe?
    private var output: IOUSBHostPipe?
    private var answers: IOUSBHostPipe?
    /// macOS writes into these on its own time and does not hold on to them:
    /// one let go while it was at it took the app down. They stay as long as
    /// this does, and each pipe has one thing on its way at most.
    private let saidBuffer = NSMutableData(length: 64) ?? NSMutableData()
    private let answerBuffer = NSMutableData(length: 64) ?? NSMutableData()
    private let lightBuffer = NSMutableData()
    private var failures = 0
    /// The newest frame that is not out yet.
    private var waiting: [UInt8]?
    private var isWriting = false

    init(_ layout: KontrolLayout, on queue: DispatchQueue, tell: @escaping (KontrolNews) -> Void) {
        self.layout = layout
        self.queue = queue
        self.tell = tell
    }

    // MARK: Coming and going

    func start() {
        guard let port = IONotificationPortCreate(kIOMainPortDefault) else { return }
        notices = port
        IONotificationPortSetDispatchQueue(port, queue)
        let vendor = NSNumber(value: KontrolLayout.usbVendor), product = NSNumber(value: layout.usbProduct)
        let part = IOUSBHostInterface.__createMatchingDictionary(
            withVendorID: vendor, productID: product, bcdDevice: nil, interfaceNumber: 0, configurationValue: 1,
            interfaceClass: nil, interfaceSubclass: nil, interfaceProtocol: nil, speed: nil, productIDArray: nil)
        let device = IOUSBHostDevice.__createMatchingDictionary(
            withVendorID: vendor, productID: product, bcdDevice: nil, deviceClass: nil, deviceSubclass: nil,
            deviceProtocol: nil, speed: nil, productIDArray: nil)
        let me = Unmanaged.passUnretained(self).toOpaque()
        IOServiceAddMatchingNotification(port, kIOMatchedNotification, part.takeRetainedValue(), { me, found in
            KontrolUsb.this(me)?.each(found) { $0.open($1) }
        }, me, &arrivals[0])
        each(arrivals[0]) { $0.open($1) }
        IOServiceAddMatchingNotification(port, kIOMatchedNotification, device.takeRetainedValue(), { me, found in
            KontrolUsb.this(me)?.each(found) { $0.switchOn($1) }
        }, me, &arrivals[1])
        each(arrivals[1]) { $0.switchOn($1) }
    }

    private static func this(_ me: UnsafeMutableRawPointer?) -> KontrolUsb? {
        me.map { Unmanaged<KontrolUsb>.fromOpaque($0).takeUnretainedValue() }
    }

    /// Everything found, to the last one: only then is the next arrival told.
    private func each(_ found: io_iterator_t, _ body: (KontrolUsb, io_service_t) -> Void) {
        while case let service = IOIteratorNext(found), service != 0 {
            body(self, service)
            IOObjectRelease(service)
        }
    }

    /// With no driver for it, macOS may leave the X1 as it was plugged in.
    /// Asking for its one configuration brings up the part `open` waits for.
    private func switchOn(_ service: io_service_t) {
        let set = IORegistryEntryCreateCFProperty(service, "kUSBCurrentConfiguration" as CFString, nil, 0)
        guard (set?.takeRetainedValue() as? Int ?? 0) == 0 else { return }
        do {
            let device = try IOUSBHostDevice(__ioService: service, options: [], queue: queue, interestHandler: nil)
            try device.__configure(withValue: 1, matchInterfaces: true)
            whole = device
        } catch {
            dubLog.error("\(self.layout.device, privacy: .public): not switched on, \(error, privacy: .public)")
        }
    }

    private func open(_ service: io_service_t) {
        guard opened == nil else { return }
        do {
            let new = try IOUSBHostInterface(__ioService: service, options: [], queue: queue) {
                [weak self] object, message, _ in
                guard message == Self.terminated else { return }
                self?.queue.async { self?.close(object) }
            }
            opened = new
            input = try new.copyPipe(withAddress: Self.said)
            output = try new.copyPipe(withAddress: Self.lights)
            answers = try new.copyPipe(withAddress: Self.answer)
        } catch {
            dubLog.error("\(self.layout.device, privacy: .public): not opened, \(error, privacy: .public)")
            opened?.destroy()
            forget()
            return
        }
        failures = 0
        tell(.came)
        listen()
    }

    private func close(_ gone: IOUSBHostObject? = nil) {
        guard let opened, gone == nil || gone === opened else { return }
        opened.destroy()
        forget()
        tell(.gone)
    }

    private func forget() {
        whole?.destroy()
        (whole, opened, input, output, answers, waiting) = (nil, nil, nil, nil, nil, nil)
        isWriting = false
    }

    // MARK: What it says

    private func listen() {
        guard let input else { return }
        do {
            try input.enqueueIORequest(with: saidBuffer, completionTimeout: 0) { [weak self] status, count in
                guard let self, self.input === input else { return }
                self.heard(status, Array(self.saidBuffer.prefix(count)))
            }
        } catch {
            heard(kIOReturnError, [])
        }
    }

    private func heard(_ status: IOReturn, _ report: [UInt8]) {
        if status == kIOReturnSuccess {
            failures = 0
            tell(.said(report))
            listen()
            return
        }
        failures += 1
        guard failures < Self.patience else {
            dubLog.error("\(self.layout.device, privacy: .public): went silent (\(status, privacy: .public))")
            return close()
        }
        try? input?.clearStall()
        queue.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.listen() }
    }

    // MARK: Its lights

    func write(_ frame: [UInt8]) {
        waiting = frame
        writeNext()
    }

    private func writeNext() {
        guard !isWriting, let output, let frame = waiting else { return }
        waiting = nil
        isWriting = true
        do {
            lightBuffer.setData(Data(frame))
            try output.enqueueIORequest(with: lightBuffer, completionTimeout: 0.1) { [weak self] _, _ in
                guard let self, self.output === output else { return }
                self.fetchAnswer()
            }
        } catch {
            isWriting = false
        }
    }

    private func fetchAnswer() {
        let done: IOUSBHostCompletionHandler = { [weak self] _, _ in
            self?.isWriting = false
            self?.writeNext()
        }
        do {
            try answers?.enqueueIORequest(with: answerBuffer, completionTimeout: 0.05, completionHandler: done)
        } catch {
            done(kIOReturnError, 0)
        }
    }

    func writeNow(_ frame: [UInt8]) {
        let data = NSMutableData(bytes: frame, length: frame.count)
        try? output?.__sendIORequest(with: data, bytesTransferred: nil, completionTimeout: 0.1)
    }
}
