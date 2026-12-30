import { atQuery, baseName, chipNames, withoutAt } from './at-mention';

const at = (d: string, inside = '') => atQuery(d.replace('|', ''), d.indexOf('|'), inside);

describe('atQuery', () => {
  it('opens at the start of a word', () => {
    expect(at('@|')).toEqual({ start: 0, end: 1, query: '' });
    expect(at('look in @bo|')).toEqual({ start: 8, end: 11, query: 'bo' });
    expect(at('one\n@bo|')?.query).toBe('bo');
    expect(at('see @bo|ard now')).toEqual({ start: 4, end: 10, query: 'bo' });
  });
  it('is not an email address, a finished word or text before the @', () => {
    for (const d of ['sam@ex|', '@board |', 'a| @b', 'plain|']) expect(at(d)).toBeNull();
  });
  it('stops at a mention link and never opens in one', () => {
    expect(at('see [@a b](file:///a%20b) |')).toBeNull();
    expect(at('see @[@a](file:///a)|')).toBeNull();
    expect(at('@bo|[@a b](file:///a%20b)')).toEqual({ start: 0, end: 3, query: 'bo' });
  });
  it('allows spaces only in a folder the list put there', () => {
    expect(at('@My Files/a|', 'My Files/')?.query).toBe('My Files/a');
    expect(at('@My Files/a b|', 'My Files/')).toBeNull();
    expect(at('@My Files/a|')).toBeNull();
  });
});

describe('withoutAt', () => {
  const out = (d: string) => withoutAt(d.replace('|', ''), at(d)!);
  it('takes the @ out and leaves one space', () => {
    expect(out('tidy @bo| now')).toBe('tidy now');
    expect(out('@bo| now')).toBe('now');
    expect(out('tidy @bo|')).toBe('tidy ');
    expect(out('tidy @bo|\nnow')).toBe('tidy \nnow');
  });
});

describe('chip names', () => {
  it('keep a folder’s slash and show the parent when two are the same', () => {
    expect(baseName('/a/b/')).toBe('b/');
    expect(baseName('/a/b.ts')).toBe('b.ts');
    expect(chipNames(['/a/x/board/', '/a/y/board/', '/a/z.ts'])).toEqual({ '/a/x/board/': 'x/board/', '/a/y/board/': 'y/board/', '/a/z.ts': 'z.ts' });
  });
});
