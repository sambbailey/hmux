// Every character of the US layout has a key; others are the server's to paste.
#undef NDEBUG
#import "keys.h"
#include <assert.h>
#include <stdio.h>
int main(void) {
  KeyPress k;
  assert(key_for('a', &k) && k.usage == 4 && !k.shift);
  assert(key_for('A', &k) && k.usage == 4 && k.shift);
  assert(key_for('!', &k) && k.usage == 30 && k.shift);
  assert(key_for('0', &k) && k.usage == 39 && !k.shift);
  assert(key_for('\n', &k) && k.usage == 40);
  assert(key_for('\t', &k) && k.usage == 43);
  assert(key_for(' ', &k) && k.usage == 44);
  assert(key_for('~', &k) && k.usage == 53 && k.shift);
  assert(key_for('?', &k) && k.usage == 56 && k.shift);
  assert(!key_for(0xE9, &k));
  assert(!key_for(0, &k));
  for (unichar c = 0x20; c < 0x7F; c++) assert(key_for(c, &k));
  puts("ok   keys");
}
