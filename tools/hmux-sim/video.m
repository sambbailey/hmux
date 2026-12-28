#import "video.h"
#import "wire.h"
#import <VideoToolbox/VideoToolbox.h>
static uint64_t now_us(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1000; }
@implementation Video {
  int _w, _h;
  dispatch_queue_t _q;
  IOSurface *_last;
  BOOL _busy, _dirty, _full, _on;
  int _maxHeight;
  NSDictionary *_about;
  VTCompressionSessionRef _enc;
  VTPixelTransferSessionRef _scale;
  NSData *_avcc;
}
@synthesize on = _on, maxHeight = _maxHeight, about = _about;
- (instancetype)initWithMaxHeight:(int)h {
  self = [super init];
  _maxHeight = h;
  _on = YES;
  _q = dispatch_queue_create("video", DISPATCH_QUEUE_SERIAL);
  VTPixelTransferSessionCreate(NULL, &_scale);
  return self;
}
- (void)show:(IOSurface *)s {
  dispatch_async(_q, ^{ self->_last = s; self->_dirty = YES; [self next]; });
}
- (void)fullPicture {
  dispatch_async(_q, ^{ [self again]; });
}
- (void)setOn:(BOOL)on {
  dispatch_async(_q, ^{ self->_on = on; if (on) { self->_avcc = nil; [self again]; } });
}
- (void)setMaxHeight:(int)h {
  dispatch_async(_q, ^{ self->_maxHeight = h; [self again]; });
}
- (void)setAbout:(NSDictionary *)about {
  dispatch_async(_q, ^{ self->_about = about; self->_avcc = nil; [self again]; });
}
- (void)again { _full = YES; _dirty = YES; [self next]; }
- (BOOL)sizeFor:(IOSurface *)s {
  int h = MIN(_maxHeight, (int)s.height) & ~1;
  int w = (int)lround((double)s.width * h / (double)s.height) & ~1;
  if (_enc && w == _w && h == _h) return YES;
  if (_enc) { VTCompressionSessionInvalidate(_enc); CFRelease(_enc); _enc = NULL; }
  _w = w; _h = h; _avcc = nil; _full = YES;
  NSDictionary *spec = @{(id)kVTVideoEncoderSpecification_EnableLowLatencyRateControl : @YES};
  NSDictionary *src = @{(id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange), (id)kCVPixelBufferIOSurfacePropertiesKey : @{}};
  if (VTCompressionSessionCreate(NULL, w, h, kCMVideoCodecType_H264, (__bridge CFDictionaryRef)spec, (__bridge CFDictionaryRef)src, NULL, NULL, NULL, &_enc)) { _enc = NULL; return NO; }
  VTSessionSetProperty(_enc, kVTCompressionPropertyKey_RealTime, kCFBooleanTrue);
  VTSessionSetProperty(_enc, kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse);
  VTSessionSetProperty(_enc, kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_H264_High_AutoLevel);
  VTSessionSetProperty(_enc, kVTCompressionPropertyKey_AverageBitRate, (__bridge CFNumberRef)@(10000000));
  VTSessionSetProperty(_enc, kVTCompressionPropertyKey_ExpectedFrameRate, (__bridge CFNumberRef)@60);
  VTSessionSetProperty(_enc, kVTCompressionPropertyKey_MaxKeyFrameInterval, (__bridge CFNumberRef)@100000);
  return YES;
}
- (void)next {
  if (!_on || _busy || !_dirty || !_last) return;
  _dirty = NO;
  if (![self sizeFor:_last]) { wire_json(1, WireError, @{@"code" : @"unsupported", @"message" : @"no video encoder"}); exit(1); }
  CVPixelBufferRef from = NULL, to = NULL;
  CVPixelBufferCreateWithIOSurface(NULL, (__bridge IOSurfaceRef)_last, NULL, &from);
  CVPixelBufferPoolCreatePixelBuffer(NULL, VTCompressionSessionGetPixelBufferPool(_enc), &to);
  uint64_t at = now_us();
  BOOL ok = from && to && VTPixelTransferSessionTransferImage(_scale, from, to) == 0;
  if (ok) {
    NSDictionary *o = _full ? @{(id)kVTEncodeFrameOptionKey_ForceKeyFrame : @YES} : nil;
    _full = NO;
    _busy = YES;
    OSStatus st = VTCompressionSessionEncodeFrameWithOutputHandler(_enc, to, CMTimeMake((int64_t)at, 1000000), kCMTimeInvalid, (__bridge CFDictionaryRef)o, NULL, ^(OSStatus s, VTEncodeInfoFlags f, CMSampleBufferRef b) {
      if (s == 0 && b) [self send:b at:at];
      dispatch_async(self->_q, ^{ self->_busy = NO; [self next]; });
    });
    if (st) _busy = NO;
  }
  if (from) CVPixelBufferRelease(from);
  if (to) CVPixelBufferRelease(to);
}
- (void)send:(CMSampleBufferRef)b at:(uint64_t)at {
  NSArray *att = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(b, NO);
  BOOL key = ![att.firstObject[(id)kCMSampleAttachmentKey_NotSync] boolValue];
  CMFormatDescriptionRef f = CMSampleBufferGetFormatDescription(b);
  if (key) {
    NSDictionary *ext = (__bridge NSDictionary *)CMFormatDescriptionGetExtension(f, kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms);
    NSData *avcc = ext[@"avcC"];
    if (avcc.length > 3 && ![avcc isEqual:_avcc]) {
      _avcc = avcc;
      const uint8_t *p = avcc.bytes;
      NSMutableDictionary *info = [NSMutableDictionary dictionaryWithDictionary:_about ?: @{}];
      [info addEntriesFromDictionary:@{@"width" : @(_w), @"height" : @(_h), @"codec" : [NSString stringWithFormat:@"avc1.%02X%02X%02X", p[1], p[2], p[3]], @"description" : [avcc base64EncodedStringWithOptions:0]}];
      wire_json(1, WireInfo, info);
    }
  }
  CMBlockBufferRef bb = CMSampleBufferGetDataBuffer(b);
  NSMutableData *d = [NSMutableData dataWithLength:CMBlockBufferGetDataLength(bb)];
  CMBlockBufferCopyDataBytes(bb, 0, d.length, d.mutableBytes);
  wire_send(1, key ? WireKey : WireDelta, wire_picture(at, d));
}
@end
