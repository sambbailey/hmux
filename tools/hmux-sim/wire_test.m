// The bytes `wire_send` writes, read back from a pipe.
#import "wire.h"
#include <unistd.h>
static int fails;
static void is(NSString *name, NSData *got, NSData *want) {
  BOOL ok = [got isEqual:want];
  printf("%s %s\n", ok ? "ok  " : "FAIL", name.UTF8String);
  if (!ok) { fails++; printf("  got %s\n", got.description.UTF8String); }
}
static NSData *sent(uint8_t kind, NSData *payload) {
  int p[2]; pipe(p); wire_send(p[1], kind, payload); close(p[1]);
  return [[[NSFileHandle alloc] initWithFileDescriptor:p[0] closeOnDealloc:YES] readDataToEndOfFile];
}
int main(void) { @autoreleasepool {
  const uint8_t w[] = {0, 0, 0, 4, 2, 7, 8, 9}, t[] = {0, 0, 0, 1, 0, 0, 0, 2, 5};
  is(@"wire", sent(2, [NSData dataWithBytes:w + 5 length:3]), [NSData dataWithBytes:w length:8]);
  is(@"picture has its time first", wire_picture(0x100000002, [NSData dataWithBytes:t + 8 length:1]), [NSData dataWithBytes:t length:9]);
  return fails != 0;
} }
