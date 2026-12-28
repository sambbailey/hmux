#import "wire.h"
#include <errno.h>
#include <unistd.h>
void wire_send(int fd, uint8_t kind, NSData *payload) {
  uint32_t n = OSSwapHostToBigInt32((uint32_t)payload.length + 1);
  NSMutableData *d = [NSMutableData dataWithCapacity:payload.length + 5];
  [d appendBytes:&n length:4];
  [d appendBytes:&kind length:1];
  [d appendData:payload];
  static NSLock *lock;
  static dispatch_once_t once;
  dispatch_once(&once, ^{ lock = [NSLock new]; });
  [lock lock];
  const uint8_t *p = d.bytes;
  size_t left = d.length;
  while (left) {
    ssize_t w = write(fd, p, left);
    if (w < 0 && errno == EINTR) continue;
    if (w <= 0) break;  // nobody reads any more
    p += w;
    left -= (size_t)w;
  }
  [lock unlock];
}
void wire_json(int fd, uint8_t kind, NSDictionary *o) {
  wire_send(fd, kind, [NSJSONSerialization dataWithJSONObject:o options:0 error:nil]);
}
NSData *wire_picture(uint64_t time_us, NSData *picture) {
  uint64_t t = OSSwapHostToBigInt64(time_us);
  NSMutableData *d = [NSMutableData dataWithBytes:&t length:8];
  [d appendData:picture];
  return d;
}
