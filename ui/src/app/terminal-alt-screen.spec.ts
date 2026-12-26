import { Terminal } from '@xterm/xterm';
import { keepAltScreenTrimmed } from './terminal-alt-screen';

const write = (term: Terminal, data: string) => new Promise<void>((done) => term.write(data, done));

/** Shrink before the alternate screen opens, then scroll at its last row. */
async function shrinkThenScroll(term: Terminal): Promise<void> {
  term.resize(80, 49);
  await write(term, '\x1b[?1049h\x1b[49;1H\n\n\n\n\n');
}

describe('keepAltScreenTrimmed', () => {
  let term: Terminal;
  beforeEach(() => {
    term = new Terminal({ cols: 80, rows: 51, scrollback: 0 });
  });
  afterEach(() => term.dispose());

  it('xterm_still_needs_it', async () => {
    // Fails once xterm fixes the bug: delete keepAltScreenTrimmed then.
    await shrinkThenScroll(term);
    expect(term.buffer.active.length).toBe(51);
  });

  it('shrink_before_the_alternate_screen_leaves_no_spare_rows', async () => {
    keepAltScreenTrimmed(term);
    await shrinkThenScroll(term);
    expect(term.buffer.active.type).toBe('alternate');
    expect(term.buffer.active.length).toBe(49);
    expect(term.buffer.active.baseY).toBe(0);
    expect(term.options.scrollback).toBe(0);
  });

  it('holds_when_the_alternate_screen_is_reopened', async () => {
    keepAltScreenTrimmed(term);
    await write(term, '\x1b[?1049h\x1b[?1049l');
    await shrinkThenScroll(term);
    expect(term.buffer.active.length).toBe(49);
  });

  it('keeps_what_is_drawn', async () => {
    keepAltScreenTrimmed(term);
    term.resize(80, 49);
    await write(term, '\x1b[?1049h\x1b[Hprompt');
    expect(term.buffer.active.getLine(0)?.translateToString(true)).toBe('prompt');
  });

  it('keeps_a_full_history', async () => {
    const native = new Terminal({ cols: 80, rows: 10, scrollback: 20 });
    keepAltScreenTrimmed(native);
    await write(native, Array.from({ length: 60 }, (_, i) => `line ${i}`).join('\r\n'));
    const first = native.buffer.active.getLine(0)?.translateToString(true);
    await write(native, '\x1b[?1049h\x1b[?1049l');
    expect(native.buffer.active.length).toBe(30);
    expect(native.buffer.active.getLine(0)?.translateToString(true)).toBe(first);
    native.dispose();
  });
});
