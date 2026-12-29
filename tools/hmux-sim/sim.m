#import "sim.h"
#import "keys.h"
#include <dlfcn.h>
#include <mach/mach.h>
#include <math.h>
@protocol Private
+ (id)sharedServiceContextForDeveloperDir:(NSString *)d error:(NSError **)e;
- (id)defaultDeviceSetWithError:(NSError **)e;
- (NSArray *)devices;
- (NSUUID *)UDID;
- (unsigned long long)state;
- (NSString *)name;
- (id)runtime;
- (NSString *)versionString;
- (mach_port_t)lookup:(NSString *)n error:(NSError **)e;
- (id)io;
- (NSArray *)ioPorts;
- (id)descriptor;
- (void)enumerateScreensWithCompletionQueue:(dispatch_queue_t)q completionHandler:(void (^)(id, id))h;
- (void)registerScreenCallbacksWithUUID:(NSUUID *)u callbackQueue:(dispatch_queue_t)q frameCallback:(void (^)(void))f surfacesChangedCallback:(void (^)(IOSurface *, IOSurface *))s propertiesChangedCallback:(void (^)(id))p;
- (id)screenProperties;
- (unsigned)screenID;
- (id)initWithDevice:(id)d error:(NSError **)e;
- (void)sendWithMessage:(void *)m freeWhenDone:(BOOL)f completionQueue:(dispatch_queue_t)q completion:(void (^)(NSError *))c;
@end
enum { Down = 1, Up = 2, Dragged = 6, Booted = 3, MainScreen = 1, InputTarget = 0x32, Shift = 225 };
static void *(*mouseMsg)(CGPoint *, CGPoint *, uint32_t, NSUInteger, NSUInteger, CGSize);
static void *(*hidMsg)(uint32_t target, uint32_t page, uint32_t usage, uint32_t op);
static void *(*buttonMsg)(uint32_t button, uint32_t op, uint32_t target);
static Class<Private> Context;
static Class Hid;
static BOOL canInput;
static NSString *developerDir(void) {
  NSTask *t = [NSTask new];
  t.executableURL = [NSURL fileURLWithPath:@"/usr/bin/xcode-select"];
  t.arguments = @[ @"-p" ];
  NSPipe *p = t.standardOutput = [NSPipe pipe];
  if (![t launchAndReturnError:nil]) return @"";
  NSData *d = [p.fileHandleForReading readDataToEndOfFile];
  [t waitUntilExit];
  return [[[NSString alloc] initWithData:d encoding:NSUTF8StringEncoding] stringByTrimmingCharactersInSet:NSCharacterSet.newlineCharacterSet];
}
NSDictionary *sim_check(void) {
  // Without what is in `missing` nothing can be shown; without `input` it can.
  NSMutableArray *missing = [NSMutableArray new], *input = [NSMutableArray new];
  NSString *contents = [developerDir() stringByDeletingLastPathComponent];
  NSString *kit = [contents stringByAppendingPathComponent:@"SharedFrameworks/SimulatorKit.framework/SimulatorKit"];
  void *(^load)(NSString *, NSMutableArray *) = ^void *(NSString *path, NSMutableArray *to) {
    void *h = dlopen(path.fileSystemRepresentation, RTLD_NOW);
    if (!h) [to addObject:[NSString stringWithFormat:@"%@: %s", path.lastPathComponent, dlerror()]];
    return h;
  };
  load(@"/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator", missing);
  void *k = load(kit, input);
  void *(^fn)(const char *) = ^void *(const char *n) {
    void *f = k ? dlsym(k, n) : NULL;
    if (!f) [input addObject:@(n)];
    return f;
  };
  mouseMsg = fn("IndigoHIDMessageForMouseNSEvent");
  hidMsg = fn("IndigoHIDMessageForHIDArbitrary");
  buttonMsg = fn("IndigoHIDMessageForButton");
  Context = NSClassFromString(@"SimServiceContext");
  Hid = NSClassFromString(@"_TtC12SimulatorKit24SimDeviceLegacyHIDClient");
  if (![(id)Context respondsToSelector:@selector(sharedServiceContextForDeveloperDir:error:)]) [missing addObject:@"SimServiceContext"];
  if (![Hid instancesRespondToSelector:@selector(initWithDevice:error:)] || ![Hid instancesRespondToSelector:@selector(sendWithMessage:freeWhenDone:completionQueue:completion:)]) [input addObject:@"SimDeviceLegacyHIDClient"];
  canInput = !input.count;
  NSString *v = [NSDictionary dictionaryWithContentsOfFile:[contents stringByAppendingPathComponent:@"Info.plist"]][@"CFBundleShortVersionString"];
  return @{@"ok" : missing.count ? @NO : @YES, @"xcode" : v ?: @"", @"missing" : [missing arrayByAddingObjectsFromArray:input]};
}
@implementation Sim {
  id<Private> _dev, _screen, _hid;
  IOSurface *_surface;
  dispatch_queue_t _q;
  NSString *_name, *_os;
  dispatch_source_t _watch;
  NSMutableIndexSet *_keys;
  BOOL _down;
  double _x, _y, _moved;
}
+ (instancetype)open:(NSString *)udid error:(NSDictionary *__strong *)error {
  Sim *(^fail)(NSString *, NSString *) = ^Sim *(NSString *code, NSString *m) { *error = @{@"code" : code, @"message" : m}; return nil; };
  NSDictionary *c = sim_check();
  if (![c[@"ok"] boolValue]) return fail(@"unsupported", [@"missing: " stringByAppendingString:[c[@"missing"] componentsJoinedByString:@", "]]);
  NSError *e = nil;
  id<Private> set = [[(id)Context sharedServiceContextForDeveloperDir:developerDir() error:&e] defaultDeviceSetWithError:&e], dev = nil;
  if (!set) return fail(@"unsupported", e.localizedDescription ?: @"no device set");
  for (id<Private> d in set.devices) if ([d.UDID.UUIDString caseInsensitiveCompare:udid] == NSOrderedSame) dev = d;
  if (!dev) return fail(@"not_found", @"no simulator with this ID");
  if (dev.state != Booted) return fail(@"shutdown", @"the simulator is not running");
  Sim *s = [Sim new];
  s->_dev = dev;
  s->_keys = [NSMutableIndexSet new];
  s->_q = dispatch_queue_create("screen", DISPATCH_QUEUE_SERIAL);
  NSString *name = [(id)dev respondsToSelector:@selector(name)] ? dev.name : nil, *os = nil;
  if ([(id)dev respondsToSelector:@selector(runtime)] && [[dev runtime] respondsToSelector:@selector(versionString)]) os = [[dev runtime] versionString];
  s->_name = name ?: @"Simulator";
  s->_os = os ?: @"";
  for (id<Private> port in [[dev io] ioPorts]) {
    id<Private> d = port.descriptor;
    if (![(id)d respondsToSelector:@selector(enumerateScreensWithCompletionQueue:completionHandler:)]) continue;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [d enumerateScreensWithCompletionQueue:s->_q completionHandler:^(id a, id b) {
      for (id l in @[ a ?: @0, b ?: @0 ])
        if ([l isKindOfClass:NSArray.class])
          for (id<Private> x in l) if ([[x screenProperties] screenID] == MainScreen) s->_screen = x;
      dispatch_semaphore_signal(done);
    }];
    dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC));
  }
  if (!s->_screen) return fail(@"unsupported", @"the simulator has no screen to show");
  // Without it the picture still works; `about` says so.
  if (canInput) s->_hid = [(id<Private>)[Hid alloc] initWithDevice:dev error:&e];
  return s;
}
- (NSDictionary *)about { return @{@"name" : _name, @"os" : _os, @"input" : _hid ? @YES : @NO, @"orientation" : @(_orientation)}; }
- (void)whenHere:(void (^)(void))here gone:(void (^)(void))gone {
  _watch = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_queue_create("state", DISPATCH_QUEUE_SERIAL));
  dispatch_source_set_timer(_watch, DISPATCH_TIME_NOW, 500 * NSEC_PER_MSEC, 50 * NSEC_PER_MSEC);
  dispatch_source_set_event_handler(_watch, ^{
    if (self->_dev.state == Booted) return here();
    dispatch_source_cancel(self->_watch);
    gone();
  });
  dispatch_resume(_watch);
}
- (void)watch:(void (^)(IOSurface *))on {
  [_screen registerScreenCallbacksWithUUID:NSUUID.UUID callbackQueue:_q
      frameCallback:^{ if (self->_surface) on(self->_surface); }
      surfacesChangedCallback:^(IOSurface *a, IOSurface *b) { self->_surface = a ?: b; if (self->_surface) on(self->_surface); }
      propertiesChangedCallback:^(id p) {}];
}
- (void)post:(void *)m {
  if (m) [_hid sendWithMessage:m freeWhenDone:YES completionQueue:_q completion:^(NSError *e) { if (e) fprintf(stderr, "input: %s\n", e.localizedDescription.UTF8String); }];
}
- (void)touch:(NSString *)phase x:(double)x y:(double)y {
  double now = NSProcessInfo.processInfo.systemUptime;
  NSUInteger type = [phase isEqual:@"down"] ? Down : [phase isEqual:@"up"] ? Up : Dragged;
  if (!_hid || (type != Down && !_down)) return;
  _x = fmin(fmax(x, 0), 1);
  _y = fmin(fmax(y, 0), 1);
  // Apple's own function refuses drags closer together than this.
  if (type == Dragged && now - _moved < 0.016) return;
  _moved = now;
  _down = type != Up;
  CGPoint p = {_x, _y};
  [self post:mouseMsg(&p, NULL, InputTarget, type, 0, (CGSize){1, 1})];
}
- (BOOL)letGo {
  BOOL lifted = _down || _keys.count;
  [self touch:@"up" x:_x y:_y];
  [_keys.copy enumerateIndexesUsingBlock:^(NSUInteger u, BOOL *stop) { [self key:(uint32_t)u down:NO]; }];
  return lifted;
}
- (void)key:(uint32_t)usage down:(BOOL)down {
  if (!_hid) return;
  if (down) [_keys addIndex:usage]; else [_keys removeIndex:usage];
  [self post:hidMsg(InputTarget, 7, usage, down ? Down : Up)];
}
- (void)text:(NSString *)s {
  for (NSUInteger i = 0; i < s.length; i++) {
    KeyPress k;
    if (!key_for([s characterAtIndex:i], &k)) continue;
    if (k.shift) [self key:Shift down:YES];
    [self key:k.usage down:YES];
    [self key:k.usage down:NO];
    if (k.shift) [self key:Shift down:NO];
  }
}
- (BOOL)rotate { return [self turnTo:(_orientation + 270) % 360]; }
- (BOOL)turnTo:(int)to {
  if (![(id)_dev respondsToSelector:@selector(lookup:error:)]) return NO;
  mach_port_t port = [_dev lookup:@"PurpleWorkspacePort" error:nil];
  if (!port) return NO;
  // A GSEvent, laid out as in idb's PrivateHeaders/SimulatorApp/GSEvent.h:
  // type at 0x18, size of what follows at 0x48, UIDeviceOrientation at 0x4C.
  uint32_t m[28] = {0};
  mach_msg_header_t *h = (mach_msg_header_t *)m;
  h->msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, 0);
  h->msgh_size = 108;
  h->msgh_remote_port = port;
  h->msgh_id = 0x7B;
  m[0x18 / 4] = 50 | 0x20000;
  m[0x48 / 4] = 4;
  m[0x4C / 4] = to == 0 ? 1 : to == 180 ? 2 : to == 270 ? 3 : 4;
  if (mach_msg(h, MACH_SEND_MSG | MACH_SEND_TIMEOUT, h->msgh_size, 0, MACH_PORT_NULL, 2000, MACH_PORT_NULL)) return NO;
  _orientation = to;
  return YES;
}
- (void)home {
  if (!_hid) return;
  [self post:buttonMsg(0, Down, InputTarget)];
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 80 * NSEC_PER_MSEC), _q, ^{ [self post:buttonMsg(0, Up, InputTarget)]; });
}
@end
