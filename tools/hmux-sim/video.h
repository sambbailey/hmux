// Scales a simulator's surface and encodes it as H.264.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurfaceObjC.h>
@interface Video : NSObject
/// Sent along with the picture's size, and again when it changes.
@property(nonatomic) NSDictionary *about;
/// Off: nothing is encoded. On again: starts with a full picture.
@property(nonatomic) BOOL on;
@property(nonatomic) int maxHeight;
- (instancetype)initWithMaxHeight:(int)h;
/// The screen now shows `s`: encode it, or once the picture before is out.
- (void)show:(IOSurface *)s;
/// The next picture is a full one, sent also if the screen stands still.
- (void)fullPicture;
/// Sends a sign of life, unless pictures are stuck.
- (void)alive;
@end
