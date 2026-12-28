// Which key of a US keyboard types a character.
#import <Foundation/Foundation.h>
typedef struct { uint32_t usage; BOOL shift; } KeyPress;
/// NO for characters that keyboard doesn't have.
BOOL key_for(unichar c, KeyPress *out);
