// What hmux-sim writes: u32 big-endian length of the rest, u8 kind, payload.
#import <Foundation/Foundation.h>
enum { WireInfo = 1, WireKey = 2, WireDelta = 3, WireError = 4, WireAlive = 5, WireStill = 6 };
/// Blocks until everything is written. Safe from any thread.
void wire_send(int fd, uint8_t kind, NSData *payload);
void wire_json(int fd, uint8_t kind, NSDictionary *o);
/// A picture's payload: its capture time in µs, then the picture.
NSData *wire_picture(uint64_t time_us, NSData *picture);
