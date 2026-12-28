#import "keys.h"
#include <string.h>
BOOL key_for(unichar c, KeyPress *out) {
  // USB usages 30 to 56 in order; 40 to 43 are Return, Escape, Delete and
  // Tab, and 50 is a key US keyboards don't have.
  static const char plain[] = "1234567890\n\x01\x01\t -=[]\\\x01;'`,./";
  static const char shifted[] = "!@#$%^&*()\x01\x01\x01\x01\x01_+{}|\x01:\"~<>?";
  if (c >= 'a' && c <= 'z') { *out = (KeyPress){4 + c - 'a', NO}; return YES; }
  if (c >= 'A' && c <= 'Z') { *out = (KeyPress){4 + c - 'A', YES}; return YES; }
  if (c < 2 || c > 0x7E) return NO;
  const char *p = strchr(plain, c), *s = strchr(shifted, c);
  if (!p && !s) return NO;
  *out = p ? (KeyPress){30 + (uint32_t)(p - plain), NO} : (KeyPress){30 + (uint32_t)(s - shifted), YES};
  return YES;
}
