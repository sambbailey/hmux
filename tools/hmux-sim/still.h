// One JPEG of the screen once it has settled, for an agent to look at.
#import <Foundation/Foundation.h>
#import <CoreImage/CoreImage.h>
#import <IOSurface/IOSurfaceObjC.h>
@interface Still : NSObject
/// The device's, set again when it changes; a picture is turned by what it says
/// when the picture is made.
@property(nonatomic) NSDictionary *about;
/// The screen now shows `s`.
- (void)changed:(IOSurface *)s;
/// The device was given input: it may take a while to show it.
- (void)input;
/// Answers with WireStill once no new picture came for 300 ms and 800 ms have
/// passed since the last input, after 2 s at the latest; not at all if there was none to take by then.
/// A blank screen is an app that is starting: that gets longer, until 3 s after
/// the last change or input, and what fills it must settle too; 4 s at most.
- (void)look:(int)n;
@end
/// Whether the screen is one plain colour, but for the status bar and the Home bar.
BOOL still_blank(IOSurface *s, CIContext *ci);
