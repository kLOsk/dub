//! The few calls of IOKit's USB library the SL 1 needs, behind types that
//! own what they opened. Declared by hand from `IOKit/usb/IOUSBLib.h`: it is
//! a dozen calls, and no crate in the workspace brings them.
//!
//! The library hands out tables of functions in the manner of COM. Only the
//! entries used here have names; the test at the end holds their places
//! against the ones the C compiler gives.

use std::ffi::{c_char, c_void};
use std::ptr::{self, NonNull};
use std::sync::atomic::{fence, AtomicBool, Ordering};
use std::time::{Duration, Instant};

use objc2_core_foundation::{
    kCFRunLoopDefaultMode, CFDictionary, CFNumber, CFRetained, CFRunLoop, CFRunLoopRunResult,
    CFRunLoopSource, CFString, CFType, CFUUIDBytes, CFUUID,
};

use super::packets::PACKET_BYTES;
use super::pump::{Packet, Pipe, Refusal, BATCH};
use super::time::ns_from_ticks;

pub(super) type IoReturn = i32;
type IoObject = u32;
type Hidden = *const c_void;

/// `kIOReturn…`, as the header has them.
pub(super) mod code {
    use super::IoReturn;
    const fn io(code: u32) -> IoReturn {
        #[allow(clippy::cast_possible_wrap)] // the same bits, as C has them
        {
            code as i32
        }
    }
    pub(in super::super) const SUCCESS: IoReturn = 0;
    pub(in super::super) const EXCLUSIVE_ACCESS: IoReturn = io(0xE000_02C5);
    /// Nothing in that port, or nothing that answers.
    pub(in super::super) const NO_DEVICE: IoReturn = io(0xE000_02C0);
    /// A packet was asked for in a frame that is over, or about to start.
    pub(in super::super) const ISO_TOO_OLD: IoReturn = io(0xE000_02EE);
    /// Or in one too far ahead: the bus has started counting again.
    pub(in super::super) const ISO_TOO_NEW: IoReturn = io(0xE000_02EF);
    /// A packet shorter than there was room for.
    pub(in super::super) const UNDERRUN: IoReturn = io(0xE000_02E7);
}

/// A packet's frame, written by the kernel as soon as it is over.
#[repr(C)]
#[derive(Clone, Copy)]
struct LowLatencyFrame {
    status: IoReturn,
    asked: u16,
    actual: u16,
    /// Mach ticks.
    stamp: u64,
}

/// Not a status there is: what a packet says until the kernel has written.
const NOT_YET: IoReturn = 0x7FFF_FFFF;

#[repr(C)]
struct ControlRequest {
    kind: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
    data: *mut c_void,
    done: u32,
    no_data_timeout_ms: u32,
    completion_timeout_ms: u32,
}

#[repr(C)]
struct FindInterface {
    class: u16,
    subclass: u16,
    protocol: u16,
    alternate: u16,
}

type Completion = unsafe extern "C" fn(refcon: *mut c_void, result: IoReturn, arg: *mut c_void);
type Plain = unsafe extern "C" fn(*mut c_void) -> IoReturn;
type Isoch = unsafe extern "C" fn(
    this: *mut c_void,
    pipe: u8,
    data: *mut c_void,
    first_frame: u64,
    frames: u32,
    update_every: u32,
    list: *mut LowLatencyFrame,
    done: Completion,
    refcon: *mut c_void,
) -> IoReturn;

/// To or from a pipe, reported when it is over.
type Transfer = unsafe extern "C" fn(
    this: *mut c_void,
    pipe: u8,
    data: *mut c_void,
    length: u32,
    done: Completion,
    refcon: *mut c_void,
) -> IoReturn;

#[repr(C)]
struct PlugInTable {
    reserved: Hidden,
    query_interface: unsafe extern "C" fn(*mut c_void, CFUUIDBytes, *mut *mut c_void) -> i32,
    add_ref: Hidden,
    release: unsafe extern "C" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct DeviceTable {
    unused_0: [Hidden; 3],
    release: unsafe extern "C" fn(*mut c_void) -> u32,
    unused_4: [Hidden; 4],
    open: Plain,
    close: Plain,
    unused_10: [Hidden; 12],
    get_configuration: unsafe extern "C" fn(*mut c_void, *mut u8) -> IoReturn,
    set_configuration: unsafe extern "C" fn(*mut c_void, u8) -> IoReturn,
    unused_24: [Hidden; 4],
    create_interface_iterator:
        unsafe extern "C" fn(*mut c_void, *const FindInterface, *mut IoObject) -> IoReturn,
}

#[repr(C)]
struct InterfaceTable {
    unused_0: [Hidden; 3],
    release: unsafe extern "C" fn(*mut c_void) -> u32,
    create_event_source: unsafe extern "C" fn(*mut c_void, *mut *const CFRunLoopSource) -> IoReturn,
    unused_5: [Hidden; 3],
    open: Plain,
    close: Plain,
    unused_10: [Hidden; 12],
    set_alternate: unsafe extern "C" fn(*mut c_void, u8) -> IoReturn,
    get_bus_frame: unsafe extern "C" fn(*mut c_void, *mut u64, *mut u64) -> IoReturn,
    unused_24: [Hidden; 2],
    /// Direction, number, kind, largest packet, interval.
    get_pipe_properties: unsafe extern "C" fn(
        *mut c_void,
        u8,
        *mut u8,
        *mut u8,
        *mut u8,
        *mut u16,
        *mut u8,
    ) -> IoReturn,
    unused_27: [Hidden; 1],
    abort_pipe: unsafe extern "C" fn(*mut c_void, u8) -> IoReturn,
    unused_29: [Hidden; 4],
    read_pipe: Transfer,
    write_pipe: Transfer,
    unused_35: [Hidden; 2],
    control_request: unsafe extern "C" fn(*mut c_void, u8, *mut ControlRequest) -> IoReturn,
    unused_38: [Hidden; 11],
    read_isoch: Isoch,
    write_isoch: Isoch,
    create_buffer: unsafe extern "C" fn(*mut c_void, *mut *mut c_void, usize, u32) -> IoReturn,
    destroy_buffer: unsafe extern "C" fn(*mut c_void, *mut c_void) -> IoReturn,
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut CFDictionary;
    /// Takes `matching` over.
    fn IOServiceGetMatchingService(port: u32, matching: *const CFDictionary) -> IoObject;
    fn IOIteratorNext(iterator: IoObject) -> IoObject;
    fn IOObjectRelease(object: IoObject) -> IoReturn;
    fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: &CFString,
        allocator: *const c_void,
        options: u32,
    ) -> *mut CFType;
    fn IOCreatePlugInInterfaceForService(
        service: IoObject,
        plug_in: &CFUUID,
        interface: &CFUUID,
        table: *mut *mut *const PlugInTable,
        score: *mut i32,
    ) -> IoReturn;
}

extern "C" {
    fn CFDictionarySetValue(dictionary: *mut CFDictionary, key: &CFString, value: &CFNumber);
}

const fn uuid(b: [u8; 16]) -> CFUUIDBytes {
    CFUUIDBytes {
        byte0: b[0],
        byte1: b[1],
        byte2: b[2],
        byte3: b[3],
        byte4: b[4],
        byte5: b[5],
        byte6: b[6],
        byte7: b[7],
        byte8: b[8],
        byte9: b[9],
        byte10: b[10],
        byte11: b[11],
        byte12: b[12],
        byte13: b[13],
        byte14: b[14],
        byte15: b[15],
    }
}

/// `kIOCFPlugInInterfaceID`.
const PLUG_IN: CFUUIDBytes = uuid([
    0xC2, 0x44, 0xE8, 0x58, 0x10, 0x9C, 0x11, 0xD4, 0x91, 0xD4, 0x00, 0x50, 0xE4, 0xC6, 0x42, 0x6F,
]);
/// `kIOUSBDeviceUserClientTypeID`.
const DEVICE_CLIENT: CFUUIDBytes = uuid([
    0x9D, 0xC7, 0xB7, 0x80, 0x9E, 0xC0, 0x11, 0xD4, 0xA5, 0x4F, 0x00, 0x0A, 0x27, 0x05, 0x28, 0x61,
]);
/// `kIOUSBDeviceInterfaceID182`.
const DEVICE: CFUUIDBytes = uuid([
    0x15, 0x2F, 0xC4, 0x96, 0x48, 0x91, 0x11, 0xD5, 0x9D, 0x52, 0x00, 0x0A, 0x27, 0x80, 0x1E, 0x86,
]);
/// `kIOUSBInterfaceUserClientTypeID`.
const INTERFACE_CLIENT: CFUUIDBytes = uuid([
    0x2D, 0x97, 0x86, 0xC6, 0x9E, 0xF3, 0x11, 0xD4, 0xAD, 0x51, 0x00, 0x0A, 0x27, 0x05, 0x28, 0x61,
]);
/// `kIOUSBInterfaceInterfaceID300`.
const INTERFACE: CFUUIDBytes = uuid([
    0xBC, 0xEA, 0xAD, 0xDC, 0x88, 0x4D, 0x4F, 0x27, 0x83, 0x40, 0x36, 0xD6, 0x9F, 0xAB, 0x90, 0xF6,
]);

fn cf_uuid(bytes: CFUUIDBytes) -> Option<CFRetained<CFUUID>> {
    CFUUID::from_uuid_bytes(None, bytes)
}

/// A kernel object, let go when dropped.
struct Service(IoObject);

impl Service {
    fn new(object: IoObject) -> Option<Self> {
        (object != 0).then_some(Self(object))
    }

    fn number(&self, key: &str) -> Option<i64> {
        // SAFETY: the entry is live as long as `self`; the call returns a
        // value we own or null.
        let value = unsafe {
            IORegistryEntryCreateCFProperty(self.0, &CFString::from_str(key), ptr::null(), 0)
        };
        // SAFETY: a Create function: the one reference is ours.
        let value = unsafe { CFRetained::from_raw(NonNull::new(value)?) };
        value.downcast_ref::<CFNumber>()?.as_i64()
    }

    /// The table of functions behind this object: `client` is the kind of
    /// plug-in that drives it, `table` the version asked for.
    fn plug_in(&self, client: CFUUIDBytes, table: CFUUIDBytes) -> Option<NonNull<c_void>> {
        let mut plug_in: *mut *const PlugInTable = ptr::null_mut();
        let mut score = 0;
        // SAFETY: both identifiers live through the call and the two results
        // are written to our stack.
        let status = unsafe {
            IOCreatePlugInInterfaceForService(
                self.0,
                &*cf_uuid(client)?,
                &*cf_uuid(PLUG_IN)?,
                &raw mut plug_in,
                &raw mut score,
            )
        };
        if status != code::SUCCESS || plug_in.is_null() {
            return None;
        }
        let mut found: *mut c_void = ptr::null_mut();
        // SAFETY: a plug-in just handed out is a pointer to a pointer to its
        // table; it is released once, after its only use.
        unsafe {
            ((**plug_in).query_interface)(plug_in.cast(), table, &raw mut found);
            ((**plug_in).release)(plug_in.cast());
        }
        NonNull::new(found)
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: ours, and released once.
        unsafe { IOObjectRelease(self.0) };
    }
}

/// A box on the bus, found but not opened.
pub(super) struct Found {
    service: Service,
    /// The port it is in.
    pub(super) location: u32,
}

impl Found {
    /// The box's interfaces by number, once all of `wanted` are there.
    fn interfaces(&self, wanted: &[u8]) -> Result<Vec<(i64, Service)>, IoReturn> {
        /// They turn up a moment after the configuration is set.
        const PATIENCE: Duration = Duration::from_secs(1);
        let device = self
            .service
            .plug_in(DEVICE_CLIENT, DEVICE)
            .map(Device)
            .ok_or(code::NO_DEVICE)?;
        device.configure()?;
        let asked = Instant::now();
        loop {
            let there: Vec<(i64, Service)> = device
                .interfaces()
                .into_iter()
                .filter_map(|s| Some((s.number("bInterfaceNumber")?, s)))
                .collect();
            let all = wanted
                .iter()
                .all(|id| there.iter().any(|(n, _)| *n == i64::from(*id)));
            if all {
                return Ok(there);
            }
            if asked.elapsed() > PATIENCE {
                return Err(code::NO_DEVICE);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The first device with these numbers. Only reads the registry.
pub(super) fn find(vendor: i32, product: i32) -> Option<Found> {
    // SAFETY: a C string of ours; the dictionary is ours until the lookup
    // takes it over.
    let service = unsafe {
        let matching = IOServiceMatching(c"IOUSBDevice".as_ptr());
        if matching.is_null() {
            return None;
        }
        for (key, value) in [("idVendor", vendor), ("idProduct", product)] {
            CFDictionarySetValue(
                matching,
                &CFString::from_str(key),
                &CFNumber::new_i32(value),
            );
        }
        Service::new(IOServiceGetMatchingService(0, matching))?
    };
    let location = service.number("locationID").unwrap_or(0);
    Some(Found {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 32 bits of it
        location: location as u32,
        service,
    })
}

struct Device(NonNull<c_void>);

impl Device {
    fn table(&self) -> &DeviceTable {
        // SAFETY: what `plug_in` returned points to a pointer to its table,
        // and both live until the release in `drop`.
        unsafe { &**self.0.as_ptr().cast::<*const DeviceTable>() }
    }

    /// Have the box in its only configuration. macOS leaves a device alone
    /// that no driver wants, so it may still be as it was plugged in.
    fn configure(&self) -> Result<(), IoReturn> {
        let (this, table) = (self.0.as_ptr(), self.table());
        let mut now = 0;
        // SAFETY: a live device, and a result on our stack.
        let known = unsafe { (table.get_configuration)(this, &raw mut now) };
        if known == code::SUCCESS && now == 1 {
            return Ok(());
        }
        // SAFETY: as above. Closed again whatever came of it.
        let status = unsafe {
            let opened = (table.open)(this);
            if opened != code::SUCCESS {
                return Err(opened);
            }
            let status = (table.set_configuration)(this, 1);
            (table.close)(this);
            status
        };
        if status == code::SUCCESS {
            Ok(())
        } else {
            Err(status)
        }
    }

    fn interfaces(&self) -> Vec<Service> {
        const ANY: u16 = 0xFFFF;
        let all = FindInterface {
            class: ANY,
            subclass: ANY,
            protocol: ANY,
            alternate: ANY,
        };
        let mut iterator = 0;
        // SAFETY: a live device; `all` and the result are on our stack.
        let status = unsafe {
            (self.table().create_interface_iterator)(
                self.0.as_ptr(),
                &raw const all,
                &raw mut iterator,
            )
        };
        let Some(iterator) = Service::new(iterator).filter(|_| status == code::SUCCESS) else {
            return Vec::new();
        };
        // SAFETY: the iterator is live, and each object it hands out is ours.
        std::iter::from_fn(|| Service::new(unsafe { IOIteratorNext(iterator.0) })).collect()
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: released once, and nothing uses it after.
        unsafe { (self.table().release)(self.0.as_ptr()) };
    }
}

/// Which way a stream's packets go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    In,
    Out,
}

/// One of the box's streams.
#[derive(Debug, Clone, Copy)]
pub(super) struct StreamId {
    pub(super) interface: u8,
    pub(super) endpoint: u8,
    pub(super) way: Way,
    pub(super) batches: usize,
}

/// A batch of packets on their way, in buffers the kernel writes to (or
/// reads from) directly.
struct Batch {
    data: NonNull<u8>,
    list: NonNull<LowLatencyFrame>,
    first_frame: u64,
    /// Until the kernel reports that it is through with the buffers. Boxed:
    /// it holds the address.
    with_the_kernel: Box<AtomicBool>,
}

unsafe extern "C" fn batch_done(refcon: *mut c_void, _: IoReturn, _: *mut c_void) {
    // SAFETY: a batch's flag, which `Stream::drop` keeps until the kernel has
    // called for every batch.
    unsafe { &*refcon.cast::<AtomicBool>() }.store(false, Ordering::Release);
}

/// One stream of the box, opened and running at its rate. Used on the thread
/// that opened it only: that thread's run loop brings the kernel's reports.
pub(super) struct Stream {
    this: NonNull<c_void>,
    way: Way,
    batches: Vec<Batch>,
}

impl Stream {
    /// Every stream here has one pipe.
    const PIPE: u8 = 1;
    const BUFFER_FOR_WRITING: u32 = 0;
    const BUFFER_FOR_READING: u32 = 1;
    const BUFFER_FOR_LISTS: u32 = 2;

    fn open(service: &Service, id: StreamId, rate: u32) -> Result<Self, IoReturn> {
        let this = service
            .plug_in(INTERFACE_CLIENT, INTERFACE)
            .ok_or(code::NO_DEVICE)?;
        // From here on `drop` puts everything back, however far this gets.
        let mut stream = Self {
            this,
            way: id.way,
            batches: Vec::with_capacity(id.batches),
        };
        let table = stream.table();
        // SAFETY: a live interface, opened before it is used.
        unsafe {
            check((table.open)(this.as_ptr()))?;
            // The setting with packets in it; 0 is the one without.
            check((table.set_alternate)(this.as_ptr(), 1))?;
        }
        stream.set_rate(id.endpoint, rate)?;
        listen(this)?;
        for _ in 0..id.batches {
            let batch = stream.batch()?;
            stream.batches.push(batch);
        }
        Ok(stream)
    }

    fn table(&self) -> &'static InterfaceTable {
        interface_table(self.this)
    }

    /// The usual request of USB Audio 1.0: `SET_CUR`, sampling frequency.
    fn set_rate(&self, endpoint: u8, rate: u32) -> Result<(), IoReturn> {
        let [a, b, c, _] = rate.to_le_bytes();
        let mut hz = [a, b, c];
        let mut request = ControlRequest {
            kind: 0x22, // class, endpoint
            request: 0x01,
            value: 0x0100,
            index: u16::from(endpoint),
            length: 3,
            data: hz.as_mut_ptr().cast(),
            done: 0,
            no_data_timeout_ms: 1_000,
            completion_timeout_ms: 1_000,
        };
        // SAFETY: the request and its three bytes live through the call.
        check(unsafe { (self.table().control_request)(self.this.as_ptr(), 0, &raw mut request) })
    }

    fn batch(&self) -> Result<Batch, IoReturn> {
        let kind = match self.way {
            Way::In => Self::BUFFER_FOR_READING,
            Way::Out => Self::BUFFER_FOR_WRITING,
        };
        let data = self.buffer(PACKET_BYTES * BATCH, kind)?;
        let list = self.buffer(
            std::mem::size_of::<LowLatencyFrame>() * BATCH,
            Self::BUFFER_FOR_LISTS,
        )?;
        Ok(Batch {
            data,
            // The library maps whole pages, so it is aligned for anything.
            #[allow(clippy::cast_ptr_alignment)]
            list: list.cast(),
            first_frame: 0,
            with_the_kernel: Box::default(),
        })
    }

    fn buffer(&self, bytes: usize, kind: u32) -> Result<NonNull<u8>, IoReturn> {
        let mut buffer: *mut c_void = ptr::null_mut();
        // SAFETY: a live interface and a result on our stack.
        let status = unsafe {
            (self.table().create_buffer)(self.this.as_ptr(), &raw mut buffer, bytes, kind)
        };
        check(status)?;
        let buffer = NonNull::new(buffer.cast::<u8>()).ok_or(code::NO_DEVICE)?;
        // SAFETY: `bytes` of shared memory just made for us.
        unsafe { ptr::write_bytes(buffer.as_ptr(), 0, bytes) };
        Ok(buffer)
    }

    /// The frame that is on, and a moment inside it in mach ticks.
    pub(super) fn look_at_bus(&self) -> Option<(u64, u64)> {
        let (mut frame, mut ticks) = (0, 0);
        // SAFETY: a live interface and two results on our stack.
        let status = unsafe {
            (self.table().get_bus_frame)(self.this.as_ptr(), &raw mut frame, &raw mut ticks)
        };
        (status == code::SUCCESS).then_some((frame, ticks))
    }
}

impl Pipe for Stream {
    fn batches(&self) -> usize {
        self.batches.len()
    }

    fn is_free(&self, b: usize) -> bool {
        !self.batches[b].with_the_kernel.load(Ordering::Acquire)
    }

    /// Known from the packets themselves before the kernel's report, which
    /// has been seen to come 12 ms after them.
    fn is_over(&self, b: usize) -> bool {
        if self.is_free(b) {
            return true;
        }
        let list = self.batches[b].list.as_ptr();
        let over = (0..BATCH).all(|p| {
            // SAFETY: inside the list; the kernel writes to it, hence
            // volatile.
            let frame = unsafe { list.add(p).read_volatile() };
            frame.status != NOT_YET && frame.stamp != 0
        });
        fence(Ordering::Acquire);
        over
    }

    fn packet(&self, b: usize, p: usize) -> Packet<'_> {
        let batch = &self.batches[b];
        let p = p.min(BATCH - 1);
        // SAFETY: inside the list and the data of the batch, where the
        // kernel is through with this packet.
        let (frame, bytes) = unsafe {
            let frame = batch.list.as_ptr().add(p).read_volatile();
            let bytes = usize::from(frame.actual).min(PACKET_BYTES);
            // Every packet of an input is asked for at its full length.
            let data = batch.data.as_ptr().add(p * PACKET_BYTES);
            (frame, std::slice::from_raw_parts(data, bytes))
        };
        Packet {
            bytes,
            frame: batch.first_frame + p as u64,
            ok: matches!(frame.status, code::SUCCESS | code::UNDERRUN),
            over_at: (frame.stamp != 0).then(|| ns_from_ticks(frame.stamp)),
        }
    }

    fn batch_mut(&mut self, b: usize, bytes: usize) -> Option<&mut [u8]> {
        if !self.is_free(b) || bytes > PACKET_BYTES * BATCH {
            return None;
        }
        // SAFETY: inside the batch's data, which the kernel does not have,
        // and borrowed from `self` for as long as it is written to.
        Some(unsafe { std::slice::from_raw_parts_mut(self.batches[b].data.as_ptr(), bytes) })
    }

    fn submit(&mut self, b: usize, first_frame: u64, bytes: [usize; BATCH]) -> Result<(), Refusal> {
        if !self.is_free(b) {
            return Err(Refusal::WrongTime);
        }
        let table = self.table();
        let batch = &mut self.batches[b];
        batch.first_frame = first_frame;
        for (p, bytes) in bytes.into_iter().enumerate() {
            #[allow(clippy::cast_possible_truncation)] // 184 at most
            let asked = bytes.min(PACKET_BYTES) as u16;
            // SAFETY: inside the list, which the kernel does not have.
            unsafe {
                batch.list.as_ptr().add(p).write_volatile(LowLatencyFrame {
                    status: NOT_YET,
                    asked,
                    actual: 0,
                    stamp: 0,
                });
            }
        }
        let hand_over = match self.way {
            Way::In => table.read_isoch,
            Way::Out => table.write_isoch,
        };
        batch.with_the_kernel.store(true, Ordering::Release);
        // SAFETY: both buffers came from this interface and have room for
        // `BATCH` packets; the kernel has them until it calls `batch_done`,
        // and neither they nor the flag go before that (`drop`).
        #[allow(clippy::cast_possible_truncation)] // a handful of packets
        let status = unsafe {
            hand_over(
                self.this.as_ptr(),
                Self::PIPE,
                batch.data.as_ptr().cast(),
                first_frame,
                BATCH as u32,
                1,
                batch.list.as_ptr(),
                batch_done,
                ptr::from_ref(&*batch.with_the_kernel).cast_mut().cast(),
            )
        };
        if status == code::SUCCESS {
            return Ok(());
        }
        batch.with_the_kernel.store(false, Ordering::Release);
        Err(match status {
            code::ISO_TOO_OLD | code::ISO_TOO_NEW => Refusal::WrongTime,
            _ => Refusal::Gone,
        })
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let (this, table) = (self.this.as_ptr(), self.table());
        // SAFETY: a live interface. An abort without a pipe is refused, which
        // is as good.
        unsafe { (table.abort_pipe)(this, Self::PIPE) };
        let asked = Instant::now();
        while (0..self.batches.len()).any(|b| !self.is_free(b)) {
            if asked.elapsed() > Duration::from_millis(500) {
                // The kernel may still write to them: better lost than freed.
                for batch in self.batches.drain(..) {
                    Box::leak(batch.with_the_kernel);
                }
                return;
            }
            take_reports(0.01);
        }
        // SAFETY: nothing is under way any more; each buffer goes once, then
        // the interface.
        unsafe {
            for batch in &self.batches {
                (table.destroy_buffer)(this, batch.data.as_ptr().cast());
                (table.destroy_buffer)(this, batch.list.as_ptr().cast());
            }
            (table.set_alternate)(this, 0);
            (table.close)(this);
            (table.release)(this);
        }
    }
}

fn interface_table(this: NonNull<c_void>) -> &'static InterfaceTable {
    // SAFETY: as `Device::table`. The table itself is the library's own and
    // outlives every object that points to it.
    unsafe { &**this.as_ptr().cast::<*const InterfaceTable>() }
}

/// Have this thread's run loop bring the kernel's reports.
fn listen(this: NonNull<c_void>) -> Result<(), IoReturn> {
    let mut source: *const CFRunLoopSource = ptr::null();
    // SAFETY: a live interface and a result on our stack.
    check(unsafe { (interface_table(this).create_event_source)(this.as_ptr(), &raw mut source) })?;
    // SAFETY: the interface keeps the source as long as it lives, and the
    // run loop goes with this thread.
    let source = unsafe { source.as_ref() };
    if let Some(run_loop) = CFRunLoop::current() {
        // SAFETY: a constant of the system's.
        run_loop.add_source(source, unsafe { kCFRunLoopDefaultMode });
    }
    Ok(())
}

/// The box's answers, and our words to it.
const WORDS: usize = 64;

/// What one exchange needs until the kernel is through with it.
struct Exchange {
    told: [u8; WORDS],
    answer: [u8; WORDS],
    /// By pipe, what it said at the end. `None` while the kernel has it.
    over: [Option<IoReturn>; 2],
}

unsafe extern "C" fn first_over(refcon: *mut c_void, result: IoReturn, _: *mut c_void) {
    // SAFETY: the exchange, which `ask` keeps until both have been called.
    unsafe { (*refcon.cast::<Exchange>()).over[0] = Some(result) };
}

unsafe extern "C" fn second_over(refcon: *mut c_void, result: IoReturn, _: *mut c_void) {
    // SAFETY: as above.
    unsafe { (*refcon.cast::<Exchange>()).over[1] = Some(result) };
}

/// Say `words` to the box on its control interface and return its answer.
/// Called on a thread of its own: the run loop keeps the interface's source.
pub(super) fn ask(found: &Found, interface: u8, words: &[u8]) -> Result<[u8; WORDS], IoReturn> {
    /// It answers within a few milliseconds or not at all.
    const PATIENCE: Duration = Duration::from_millis(300);
    const OUT: u8 = 0;
    let (_, service) = found
        .interfaces(&[interface])?
        .into_iter()
        .find(|(n, _)| *n == i64::from(interface))
        .ok_or(code::NO_DEVICE)?;
    let this = service
        .plug_in(INTERFACE_CLIENT, INTERFACE)
        .ok_or(code::NO_DEVICE)?;
    let (raw, table) = (this.as_ptr(), interface_table(this));
    let mut exchange = Box::new(Exchange {
        told: [0; WORDS],
        answer: [0; WORDS],
        over: [Some(code::NO_DEVICE); 2],
    });
    let length = words.len().min(WORDS);
    exchange.told[..length].copy_from_slice(&words[..length]);
    let exchange = Box::into_raw(exchange);
    let is_out = |pipe: u8| {
        let (mut way, mut number, mut kind, mut largest, mut interval) = (0, 0, 0, 0, 0);
        // SAFETY: a live interface and results on our stack.
        let status = unsafe {
            (table.get_pipe_properties)(
                raw,
                pipe,
                &raw mut way,
                &raw mut number,
                &raw mut kind,
                &raw mut largest,
                &raw mut interval,
            )
        };
        check(status).map(|()| way == OUT)
    };
    let talk = || {
        // SAFETY: a live interface.
        check(unsafe { (table.open)(raw) })?;
        listen(this)?;
        let (hear, say) = if is_out(1)? { (2, 1) } else { (1, 2) };
        // SAFETY: both transfers use the exchange only, which outlives them:
        // see the end of `ask`. It is not touched from here while they run,
        // except through the run loop on this thread.
        #[allow(clippy::cast_possible_truncation)] // 64 at most
        unsafe {
            (*exchange).over[0] = None;
            let heard = (&raw mut (*exchange).answer).cast();
            let status =
                (table.read_pipe)(raw, hear, heard, WORDS as u32, first_over, exchange.cast());
            if status != code::SUCCESS {
                (*exchange).over[0] = Some(status);
                return Err(status);
            }
            (*exchange).over[1] = None;
            let told = (&raw mut (*exchange).told).cast();
            let status =
                (table.write_pipe)(raw, say, told, length as u32, second_over, exchange.cast());
            if status != code::SUCCESS {
                (*exchange).over[1] = Some(status);
                return Err(status);
            }
        }
        Ok(())
    };
    let started = talk();
    // SAFETY: a plain copy, on the one thread that writes it.
    let over = || unsafe { (*exchange).over };
    let wait = |patience: Duration| {
        let asked = Instant::now();
        while over().iter().any(Option::is_none) && asked.elapsed() < patience {
            take_reports(0.01);
        }
    };
    if started.is_ok() {
        wait(PATIENCE);
    }
    let answered = started.and_then(|()| {
        over()
            .into_iter()
            .try_for_each(|end| check(end.unwrap_or(NOT_YET)))
    });
    // SAFETY: a live interface; an abort with nothing under way is harmless.
    unsafe {
        for pipe in [1, 2] {
            (table.abort_pipe)(raw, pipe);
        }
    }
    wait(PATIENCE);
    // SAFETY: closed once and released once. The exchange goes only if the
    // kernel has let go of it: better lost than freed under it.
    unsafe {
        let kept = over().iter().any(Option::is_none);
        (table.close)(raw);
        (table.release)(raw);
        if kept {
            return Err(NOT_YET);
        }
        let exchange = Box::from_raw(exchange);
        answered.map(|()| exchange.answer)
    }
}

fn check(status: IoReturn) -> Result<(), IoReturn> {
    if status == code::SUCCESS {
        Ok(())
    } else {
        Err(status)
    }
}

/// Let this thread's run loop hand out the reports that have come; wait for
/// one up to `secs`.
pub(super) fn take_reports(secs: f64) {
    // SAFETY: a constant of the system's.
    let mode = unsafe { kCFRunLoopDefaultMode };
    let mut wait = secs;
    while CFRunLoop::run_in_mode(mode, wait, true) == CFRunLoopRunResult::HandledSource {
        wait = 0.0;
    }
}

/// Open these streams of the box at `rate`, each with its number of batches
/// to go round.
pub(super) fn open(
    found: &Found,
    streams: &[StreamId],
    rate: u32,
) -> Result<Vec<Stream>, IoReturn> {
    let wanted: Vec<u8> = streams.iter().map(|id| id.interface).collect();
    let interfaces = found.interfaces(&wanted)?;
    streams
        .iter()
        .filter_map(|id| {
            let (_, service) = interfaces
                .iter()
                .find(|(n, _)| *n == i64::from(id.interface))?;
            Some(Stream::open(service, *id, rate))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// What clang says about the header (macOS 15.2 SDK, 2027-01-01), in
    /// entries of the table. A slip here calls another function.
    #[test]
    fn the_tables_are_laid_out_as_in_the_header() {
        let entry = size_of::<Hidden>();
        for (place, want) in [
            (offset_of!(PlugInTable, query_interface), 1),
            (offset_of!(PlugInTable, release), 3),
            (offset_of!(DeviceTable, release), 3),
            (offset_of!(DeviceTable, open), 8),
            (offset_of!(DeviceTable, close), 9),
            (offset_of!(DeviceTable, get_configuration), 22),
            (offset_of!(DeviceTable, set_configuration), 23),
            (offset_of!(DeviceTable, create_interface_iterator), 28),
            (offset_of!(InterfaceTable, release), 3),
            (offset_of!(InterfaceTable, create_event_source), 4),
            (offset_of!(InterfaceTable, open), 8),
            (offset_of!(InterfaceTable, close), 9),
            (offset_of!(InterfaceTable, set_alternate), 22),
            (offset_of!(InterfaceTable, get_bus_frame), 23),
            (offset_of!(InterfaceTable, get_pipe_properties), 26),
            (offset_of!(InterfaceTable, abort_pipe), 28),
            (offset_of!(InterfaceTable, read_pipe), 33),
            (offset_of!(InterfaceTable, write_pipe), 34),
            (offset_of!(InterfaceTable, control_request), 37),
            (offset_of!(InterfaceTable, read_isoch), 49),
            (offset_of!(InterfaceTable, write_isoch), 50),
            (offset_of!(InterfaceTable, create_buffer), 51),
            (offset_of!(InterfaceTable, destroy_buffer), 52),
        ] {
            assert_eq!(place, want * entry);
        }
        assert_eq!(size_of::<LowLatencyFrame>(), 16);
        assert_eq!(offset_of!(LowLatencyFrame, stamp), 8);
        assert_eq!(size_of::<ControlRequest>(), 32);
        assert_eq!(offset_of!(ControlRequest, done), 16);
        assert_eq!(offset_of!(ControlRequest, completion_timeout_ms), 24);
        assert_eq!(size_of::<FindInterface>(), 8);
    }

    #[test]
    fn a_box_that_is_not_there_is_not_found() {
        assert!(find(0x13E5, 0x7FFE).is_none());
    }
}
