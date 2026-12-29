#import "still.h"
#import "wire.h"
#import <CoreImage/CoreImage.h>
#import <ImageIO/ImageIO.h>
static const uint64_t Quiet = 300 * NSEC_PER_MSEC, React = 800 * NSEC_PER_MSEC, Longest = 2 * NSEC_PER_SEC;
static uint64_t now_ns(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
@implementation Still {
  // Its own, so that the video never waits for a picture.
  dispatch_queue_t _q;
  IOSurface *_last;
  uint64_t _changed, _input;
  CIContext *_ci;
}
- (instancetype)init {
  self = [super init];
  _q = dispatch_queue_create("still", DISPATCH_QUEUE_SERIAL);
  return self;
}
- (void)setAbout:(NSDictionary *)about {
  dispatch_async(_q, ^{ self->_about = about; });
}
- (void)changed:(IOSurface *)s {
  uint64_t at = now_ns();
  dispatch_async(_q, ^{ self->_last = s; self->_changed = at; });
}
- (void)input {
  uint64_t at = now_ns();
  dispatch_async(_q, ^{ self->_input = at; });
}
- (void)look:(int)n {
  uint64_t asked = now_ns();
  dispatch_async(_q, ^{ [self answer:n asked:asked]; });
}
- (void)answer:(int)n asked:(uint64_t)asked {
  uint64_t now = now_ns(), end = asked + Longest, settled = MAX(MAX(asked, _changed) + Quiet, _input + React);
  if (_last && now >= MIN(settled, end)) return [self send:n];
  if (now >= end) return;
  // Settled and still here: there is no picture yet.
  uint64_t next = MIN(settled > now ? settled : now + Quiet, end);
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(next - now)), _q, ^{ [self answer:n asked:asked]; });
}
- (void)send:(int)n {
  // At the first look: most helpers only ever show a pane. Only _q comes here.
  if (!_ci) _ci = [CIContext context];
  int turned = [_about[@"orientation"] intValue];
  CIImage *img = [[CIImage imageWithIOSurface:(__bridge IOSurfaceRef)_last] imageByApplyingCGOrientation:
      turned == 90 ? kCGImagePropertyOrientationRight : turned == 180 ? kCGImagePropertyOrientationDown : turned == 270 ? kCGImagePropertyOrientationLeft : kCGImagePropertyOrientationUp];
  CGSize from = img.extent.size;
  double k = MIN(1, 1000 / MAX(from.width, from.height));
  double w = round(from.width * k), h = round(from.height * k);
  // Clamped and cut to whole pixels, or the edges come out half transparent.
  img = [[[img imageByClampingToExtent] imageByApplyingTransform:CGAffineTransformMakeScale(w / from.width, h / from.height) highQualityDownsample:YES] imageByCroppingToRect:CGRectMake(0, 0, w, h)];
  CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  NSData *jpeg = [_ci JPEGRepresentationOfImage:img colorSpace:rgb options:@{(__bridge NSString *)kCGImageDestinationLossyCompressionQuality : @0.8}];
  CGColorSpaceRelease(rgb);
  if (!jpeg) return;
  NSData *json = [NSJSONSerialization dataWithJSONObject:@{@"n" : @(n), @"width" : @((int)w), @"height" : @((int)h), @"orientation" : @(turned), @"input" : _about[@"input"]} options:0 error:nil];
  uint32_t len = OSSwapHostToBigInt32((uint32_t)json.length);
  NSMutableData *d = [NSMutableData dataWithBytes:&len length:4];
  [d appendData:json];
  [d appendData:jpeg];
  wire_send(1, WireStill, d);
}
@end
