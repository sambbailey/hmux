// What counts as a blank screen, and how long a look waits for one to fill.
#import "still.h"
#include <poll.h>
#include <unistd.h>
static int fails;
static void ok(const char *name, BOOL good, double took) {
  fprintf(stderr, "%s %s %.2f\n", good ? "ok  " : "FAIL", name, took);
  if (!good) fails++;
}
/// 400 by 800, of `paper`, with a black status bar and `lines` lines of text-like dots.
static IOSurface *screen(uint8_t paper, int lines) {
  IOSurface *s = [[IOSurface alloc] initWithProperties:@{IOSurfacePropertyKeyWidth : @400, IOSurfacePropertyKeyHeight : @800, IOSurfacePropertyKeyBytesPerElement : @4, IOSurfacePropertyKeyPixelFormat : @((uint32_t)'BGRA')}];
  [s lockWithOptions:0 seed:nil];
  uint8_t *base = s.baseAddress;
  for (int y = 0; y < 800; y++) for (int x = 0; x < 400; x++) {
    BOOL bar = y > 15 && y < 45 && x > 140 && x < 260;
    BOOL text = y >= 200 && (y - 200) / 40 < lines && (y - 200) % 40 < 14 && x > 30 && x < 130 && x % 4 < 2;
    uint8_t v = bar || text ? 255 - paper : paper, *p = base + y * s.bytesPerRow + x * 4;
    p[0] = p[1] = p[2] = v; p[3] = 255;
  }
  [s unlockWithOptions:0 seed:nil];
  return s;
}
static double clock_s(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e9; }
/// Seconds until the answer to a look comes out of `fd`, or 9.
static double answered(int fd, double from) {
  struct pollfd p = {fd, POLLIN, 0};
  if (poll(&p, 1, 6000) < 1) return 9;
  double took = clock_s() - from;
  static uint8_t junk[1 << 20];
  do read(fd, junk, sizeof junk); while (poll(&p, 1, 100) > 0);
  return took;
}
int main(void) { @autoreleasepool {
  CIContext *ci = [CIContext context];
  ok("white is blank", still_blank(screen(255, 0), ci), 0);
  ok("black is blank", still_blank(screen(0, 0), ci), 0);
  ok("one short line is not", !still_blank(screen(255, 1), ci), 0);
  ok("nor in the dark", !still_blank(screen(0, 1), ci), 0);

  int out[2]; pipe(out); dup2(out[1], 1);
  Still *still = [Still new];
  still.about = @{@"orientation" : @0, @"input" : @YES};
  double t = clock_s();
  [still input]; [still changed:screen(255, 0)]; [still look:1];
  usleep(1500000);
  [still changed:screen(255, 9)];
  double took = answered(out[0], t);
  ok("a look waits for a blank screen to fill", took > 1.7 && took < 2.6, took);
  t = clock_s();
  [still input]; [still changed:screen(255, 0)]; [still look:5];
  usleep(1900000);
  for (int i = 1; i <= 8; i++) { [still changed:screen(255, i)]; usleep(100000); }
  took = answered(out[0], t);
  ok("and until what fills it stands still", took > 2.85 && took < 3.6, took);
  t = clock_s(); [still look:2]; took = answered(out[0], t);
  ok("a full one is quick", took < 1, took);
  t = clock_s(); [still changed:screen(0, 0)]; [still look:3]; took = answered(out[0], t);
  ok("one that stays blank is shown after 3 s", took > 2.8 && took < 3.6, took);
  t = clock_s(); [still look:4]; took = answered(out[0], t);
  ok("and is quick from then on", took < 1, took);
  return fails != 0;
} }
