// The only file that talks to Apple's private simulator code.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurfaceObjC.h>
/// {ok, xcode, missing}. ok: it can at least be shown.
NSDictionary *sim_check(void);
@interface Sim : NSObject
/// {name, os, input, orientation}, for the pane.
@property(readonly) NSDictionary *about;
/// How far the picture is to be turned clockwise to look as the device is held: 0, 90, 180 or 270.
@property int orientation;
/// nil when it can't be shown; `error` is then {code, message}.
+ (instancetype)open:(NSString *)udid error:(NSDictionary *__strong *)error;
/// `on` gets the screen's surface: at once, and at every new picture.
- (void)watch:(void (^)(IOSurface *))on;
/// Looks twice a second. `gone` runs once, when the simulator is not running
/// any more; until then `here` runs each time.
- (void)whenHere:(void (^)(void))here gone:(void (^)(void))gone;
/// `phase`: down, move or up; x and y from 0 to 1.
- (void)touch:(NSString *)phase x:(double)x y:(double)y;
- (void)key:(uint32_t)usage down:(BOOL)down;
/// Types what a US keyboard can; skips other characters.
- (void)text:(NSString *)s;
- (void)home;
/// A quarter turn left. NO if the simulator doesn't take it.
- (BOOL)rotate;
/// To `orientation`.
- (BOOL)turnTo:(int)orientation;
/// Lifts the finger and every key that is down. NO if none was.
- (BOOL)letGo;
@end
