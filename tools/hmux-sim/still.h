// One JPEG of the screen once it has settled, for an agent to look at.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurfaceObjC.h>
@interface Still : NSObject
/// The screen now shows `s`.
- (void)changed:(IOSurface *)s;
/// The device was given input: it may take a while to show it.
- (void)input;
/// Answers with WireStill once no new picture came for 300 ms and 800 ms have
/// passed since the last input, after 2 s at the latest; not at all if there was none to take by then.
- (void)look:(int)n about:(NSDictionary *)about;
@end
