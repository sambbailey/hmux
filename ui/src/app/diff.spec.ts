import { lineDiff } from './diff';

const view = (rows: ReturnType<typeof lineDiff>) =>
  rows.map((r) => (r.kind === 'gap' ? '⋯' : `${r.kind === 'add' ? '+' : r.kind === 'del' ? '-' : ' '}${r.no ?? ''} ${r.text}`));

describe('lineDiff', () => {
  it('a new file is all added lines, numbered', () => {
    expect(view(lineDiff(null, 'a\nb'))).toEqual(['+1 a', '+2 b']);
  });

  it('an edit shows removed then added lines with context', () => {
    expect(view(lineDiff('one\ntwo\nthree', 'one\nTWO\nthree'))).toEqual([' 1 one', '-2 two', '+2 TWO', ' 3 three']);
  });

  it('far-apart changes are separate hunks with a gap between', () => {
    const old = Array.from({ length: 20 }, (_, i) => `l${i + 1}`).join('\n');
    const neu = old.replace('l2\n', 'L2\n').replace('l18\n', 'L18\n');
    const v = view(lineDiff(old, neu));
    expect(v).toContain('⋯');
    expect(v[0]).toBe(' 1 l1');
    expect(v).toContain('+18 L18');
    expect(v).not.toContain(' 10 l10');
  });

  it('appending lines shows only the tail with context', () => {
    expect(view(lineDiff('a\nb\nc\nd\ne', 'a\nb\nc\nd\ne\nf'))).toEqual([' 3 c', ' 4 d', ' 5 e', '+6 f']);
  });

  it('identical text has no rows', () => {
    expect(lineDiff('same', 'same')).toEqual([]);
  });
});
