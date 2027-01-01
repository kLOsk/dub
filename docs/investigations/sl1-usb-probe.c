// Both stereo inputs of an SL 1 read and both outputs fed silence for three
// seconds, from user space. See SL1-OVER-USB.md. Build:
// clang -O2 -Wno-deprecated-declarations sl1-usb-probe.c -framework CoreFoundation -framework IOKit
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <IOKit/IOCFPlugIn.h>
#include <IOKit/usb/IOUSBLib.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#define FR 16
#define RING 8
#define MAXP 184
typedef struct { IOUSBInterfaceInterface300 **i; UInt8 pipe; UInt64 next; int num; UInt8 *buf[RING]; IOUSBLowLatencyIsocFrame *fl[RING]; short *out; size_t n; long short_frames, errs; int sizes[200]; } In;
typedef struct { In *in; int k; } Job;
static int running = 1;
static void submit(Job *j);
static void done(void *ref, IOReturn r, void *arg0) {
  Job *j = ref; In *in = j->in; (void)arg0;
  if (r != kIOReturnSuccess && r != kIOReturnUnderrun) in->errs++;
  for (int f = 0; f < FR; f++) { int a = in->fl[j->k][f].frActCount; if (in->fl[j->k][f].frStatus) in->short_frames++; if (a < 200) in->sizes[a]++;
    memcpy(in->out + in->n, in->buf[j->k] + f * MAXP, a); in->n += a / 2; }
  if (running) submit(j);
}
static void submit(Job *j) { In *in = j->in; for (int f = 0; f < FR; f++) { in->fl[j->k][f].frReqCount = MAXP; in->fl[j->k][f].frActCount = 0; in->fl[j->k][f].frStatus = 0; }
  IOReturn r = (*in->i)->LowLatencyReadIsochPipeAsync(in->i, in->pipe, in->buf[j->k], in->next, FR, 1, in->fl[j->k], done, j); in->next += FR; if (r) { in->errs++; if (in->errs < 4) printf("submit %x\n", r); } }
typedef struct { IOUSBInterfaceInterface300 **i; UInt64 next; int num; UInt8 *buf[RING]; IOUSBLowLatencyIsocFrame *fl[RING]; long errs, sent, packets, bad; int tick; } Out;
typedef struct { Out *o; int k; } OJob;
static void osubmit(OJob *j);
static void odone(void *ref, IOReturn r, void *a) { OJob *j = ref; (void)a; if (r) j->o->errs++; for (int f = 0; f < FR; f++) { j->o->packets++; j->o->sent += j->o->fl[j->k][f].frActCount / 4; if (j->o->fl[j->k][f].frStatus) j->o->bad++; } if (running) osubmit(j); }
static void osubmit(OJob *j) { Out *o = j->o; for (int f = 0; f < FR; f++) { int n = (++o->tick % 10) ? 44 : 45; o->fl[j->k][f].frReqCount = n * 4; o->fl[j->k][f].frActCount = 0; o->fl[j->k][f].frStatus = 0; }
  /* silence: the buffers are zero */ IOReturn r = (*o->i)->LowLatencyWriteIsochPipeAsync(o->i, 1, o->buf[j->k], o->next, FR, 1, o->fl[j->k], odone, j); o->next += FR; if (r) { o->errs++; if (o->errs < 4) printf("write %x\n", r); } }
int main(void) {
  CFMutableDictionaryRef m = IOServiceMatching(kIOUSBDeviceClassName); int v = 0x13e5, p = 1;
  CFDictionarySetValue(m, CFSTR(kUSBVendorID), CFNumberCreate(0, kCFNumberIntType, &v)); CFDictionarySetValue(m, CFSTR(kUSBProductID), CFNumberCreate(0, kCFNumberIntType, &p));
  io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, m); if (!s) return puts("no SL1"), 1;
  IOCFPlugInInterface **pl; SInt32 sc; IOUSBDeviceInterface300 **d; IOReturn r;
  if ((r = IOCreatePlugInInterfaceForService(s, kIOUSBDeviceUserClientTypeID, kIOCFPlugInInterfaceID, &pl, &sc))) return printf("plug %x\n", r), 1;
  (*pl)->QueryInterface(pl, CFUUIDGetUUIDBytes(kIOUSBDeviceInterfaceID300), (void **)&d);
  if ((r = (*d)->USBDeviceOpen(d))) return printf("open %x\n", r), 1;
  r = (*d)->SetConfiguration(d, 1); printf("set configuration %x\n", r); (*d)->USBDeviceClose(d); usleep(300000);
  IOUSBFindInterfaceRequest q = {kIOUSBFindInterfaceDontCare, kIOUSBFindInterfaceDontCare, kIOUSBFindInterfaceDontCare, kIOUSBFindInterfaceDontCare};
  io_iterator_t it; (*d)->CreateInterfaceIterator(d, &q, &it); static In in[2]; static Out out[2]; int got = 0, outs = 0; io_service_t f;
  while ((f = IOIteratorNext(it))) { IOCFPlugInInterface **ip; IOUSBInterfaceInterface300 **i; if (IOCreatePlugInInterfaceForService(f, kIOUSBInterfaceUserClientTypeID, kIOCFPlugInInterfaceID, &ip, &sc)) continue;
    (*ip)->QueryInterface(ip, CFUUIDGetUUIDBytes(kIOUSBInterfaceInterfaceID300), (void **)&i); UInt8 n; (*i)->GetInterfaceNumber(i, &n);
    if (n != 2 && n != 5 && n != 1 && n != 4) continue; r = (*i)->USBInterfaceOpen(i); IOReturn a = (*i)->SetAlternateInterface(i, 1); printf("interface %d open %x alt %x\n", n, r, a);
    UInt8 ep = n == 2 ? 0x82 : n == 5 ? 0x84 : n, hz[3] = {0x44, 0xac, 0}; IOUSBDevRequest c = {0x22, 1, 0x0100, ep, 3, hz, 0}; r = (*i)->ControlRequest(i, 0, &c); printf("  44100 on ep %x: %x\n", ep, r);
    if (n == 1 || n == 4) { out[outs].i = i; out[outs++].num = n; continue; }
    In *x = &in[got++]; x->i = i; x->pipe = 1; x->num = n; x->out = calloc(44100 * 2 * 8, 2); }
  for (int g = 0; g < got; g++) { In *x = &in[g]; CFRunLoopSourceRef src; (*x->i)->CreateInterfaceAsyncEventSource(x->i, &src); CFRunLoopAddSource(CFRunLoopGetCurrent(), src, kCFRunLoopDefaultMode);
    UInt64 fr; AbsoluteTime t; (*x->i)->GetBusFrameNumber(x->i, &fr, &t); x->next = fr + 20;
    for (int k = 0; k < RING; k++) { (*x->i)->LowLatencyCreateBuffer(x->i, (void **)&x->buf[k], MAXP * FR, kUSBLowLatencyReadBuffer); (*x->i)->LowLatencyCreateBuffer(x->i, (void **)&x->fl[k], sizeof(IOUSBLowLatencyIsocFrame) * FR, kUSBLowLatencyFrameListBuffer); Job *j = malloc(sizeof *j); j->in = x; j->k = k; submit(j); } }
  for (int g = 0; g < outs; g++) { Out *o = &out[g]; CFRunLoopSourceRef src; (*o->i)->CreateInterfaceAsyncEventSource(o->i, &src); CFRunLoopAddSource(CFRunLoopGetCurrent(), src, kCFRunLoopDefaultMode);
    UInt64 fr; AbsoluteTime t; (*o->i)->GetBusFrameNumber(o->i, &fr, &t); o->next = fr + 20;
    for (int k = 0; k < RING; k++) { (*o->i)->LowLatencyCreateBuffer(o->i, (void **)&o->buf[k], MAXP * FR, kUSBLowLatencyWriteBuffer); memset(o->buf[k], 0, MAXP * FR); (*o->i)->LowLatencyCreateBuffer(o->i, (void **)&o->fl[k], sizeof(IOUSBLowLatencyIsocFrame) * FR, kUSBLowLatencyFrameListBuffer); OJob *j = malloc(sizeof *j); j->o = o; j->k = k; osubmit(j); } }
  CFRunLoopRunInMode(kCFRunLoopDefaultMode, 3.0, false); running = 0; CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.3, false);
  for (int g = 0; g < got; g++) { In *x = &in[g]; double e[2] = {0, 0}; int pk[2] = {0, 0}; for (size_t k = 0; k < x->n; k++) { int a = x->out[k]; e[k & 1] += (double)a * a; if (abs(a) > pk[k & 1]) pk[k & 1] = abs(a); }
    printf("interface %d: %zu frames (%.1f a second), bad %ld, errors %ld; left rms %.1f peak %d, right rms %.1f peak %d; packet sizes", x->num, x->n / 2, x->n / 2 / 3.0, x->short_frames, x->errs, sqrt(e[0] / (x->n / 2 + 1)), pk[0], sqrt(e[1] / (x->n / 2 + 1)), pk[1]);
    for (int z = 0; z < 200; z++) if (x->sizes[z]) printf(" %dx%d", z, x->sizes[z]); puts("");
    char nm[300]; snprintf(nm, 300, "in%d.raw", x->num); FILE *o = fopen(nm, "wb"); fwrite(x->out, 2, x->n, o); fclose(o);
    (*x->i)->SetAlternateInterface(x->i, 0); (*x->i)->USBInterfaceClose(x->i); }
  for (int g = 0; g < outs; g++) { Out *o = &out[g]; printf("output %d: %ld packets, %ld frames sent, bad %ld, errors %ld\n", o->num, o->packets, o->sent, o->bad, o->errs); (*o->i)->SetAlternateInterface(o->i, 0); (*o->i)->USBInterfaceClose(o->i); }
  return 0; }
