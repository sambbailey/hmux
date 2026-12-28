import { Terminal } from '@xterm/xterm';
import { fold, nearest } from './find';
import { TerminalFind, findInBuffer, mix } from './terminal-find';
import { TERMINAL_THEMES } from './terminal-themes';

const write = (t: Terminal, s: string) => new Promise<void>((r) => t.write(s, r));
const settle = () => new Promise((r) => setTimeout(r, 250));

async function setup(text: string, opts: { cols?: number; rows?: number; screenOnly?: boolean } = {}) {
  const term = new Terminal({ allowProposedApi: true, cols: opts.cols ?? 40, rows: opts.rows ?? 5, scrollback: 100 });
  const deco = vi.spyOn(term, 'registerDecoration');
  const find = new TerminalFind(term, () => TERMINAL_THEMES.dark, () => opts.screenOnly ?? false);
  await write(term, text);
  /** The spans painted as the current match, last paint. */
  const current = () => deco.mock.calls.filter(([o]) => o.layer === 'top').map(([o]) => [o.x, o.width]);
  return { term, find, deco, current };
}

describe('find in a terminal', () => {
  it('ignores_case_and_starts_at_the_newest', async () => {
    const { find } = await setup('Timeout one\r\ntimeout two\r\nTIMEOUT three');
    find.find('timeout');
    expect(find.state()).toEqual({ index: 2, total: 3 });
    find.step(-1);
    expect(find.state().index).toBe(1);
    find.step(-1);
    find.step(-1);
    expect(find.state().index, 'wraps to the newest').toBe(2);
    find.step(1);
    expect(find.state().index, 'wraps to the oldest').toBe(0);
  });

  it('says_when_there_is_nothing_and_clears', async () => {
    const { find } = await setup('hello');
    find.find('zzz');
    expect(find.state()).toEqual({ index: -1, total: 0 });
    find.step(-1);
    expect(find.state().index).toBe(-1);
    find.find('hell');
    find.clear();
    expect(find.state()).toEqual({ index: -1, total: 0 });
  });

  it('finds_across_a_wrapped_line_and_paints_both_rows', async () => {
    const { term, find, current } = await setup('abcdefgtimeout', { cols: 10 });
    expect(findInBuffer(term.buffer.active, 10, 'timeout')).toEqual([[{ row: 0, col: 7, width: 3 }, { row: 1, col: 0, width: 4 }]]);
    find.find('timeout');
    expect(current()).toEqual([[7, 3], [0, 4]]);
  });

  it('wide_characters_do_not_shift_the_match', async () => {
    const { term } = await setup('漢字 timeout İ timeout');
    expect(findInBuffer(term.buffer.active, 40, 'timeout').map((m) => m[0])).toEqual([
      { row: 0, col: 5, width: 7 },
      { row: 0, col: 15, width: 7 },
    ]);
    expect(findInBuffer(term.buffer.active, 40, '字')[0]).toEqual([{ row: 0, col: 2, width: 2 }]);
  });

  it('scrolls_to_a_match_in_the_history', async () => {
    const { term, find } = await setup('needle\r\n' + 'x\r\n'.repeat(30));
    find.find('needle');
    expect(term.buffer.active.viewportY).toBe(0);
  });

  it('new_output_keeps_the_match_and_the_view', async () => {
    const { term, find } = await setup('needle a\r\nneedle b\r\n' + 'x\r\n'.repeat(30));
    find.find('needle');
    find.step(-1);
    const top = term.buffer.active.viewportY;
    await write(term, 'needle c\r\n');
    await settle();
    expect(find.state()).toEqual({ index: 0, total: 3 });
    expect(term.buffer.active.viewportY).toBe(top);
  });

  it('keeps_the_match_as_old_lines_fall_off', async () => {
    const { term, find } = await setup('needle old\r\n' + 'x\r\n'.repeat(50) + 'needle b\r\nneedle c\r\n');
    find.find('needle');
    find.step(-1);
    expect(find.state()).toEqual({ index: 1, total: 3 });
    await write(term, 'x\r\n'.repeat(90));
    await settle();
    expect(find.state()).toEqual({ index: 0, total: 2 });
  });

  it('a_full_screen_program_has_only_its_screen', async () => {
    const { term, find } = await setup('needle\r\n');
    find.find('needle');
    await write(term, '\x1b[?1049h\x1b[Hneedle needle');
    await settle();
    expect(find.state()).toEqual({ index: 1, total: 2, screenOnly: true });
    const classic = await setup('needle', { screenOnly: true });
    classic.find.find('needle');
    expect(classic.find.state().screenOnly).toBe(true);
  });

  it('paints_a_bounded_number', async () => {
    const { find, deco } = await setup('a'.repeat(3000), { cols: 40, rows: 5 });
    find.find('a');
    expect(find.state().total).toBe(3000);
    expect(deco.mock.calls.length).toBeLessThanOrEqual(2000);
    expect(nearest(10, 9, 4)).toEqual([6, 10]);
    expect(nearest(3, 1, 4)).toEqual([0, 3]);
  });

  it('every_theme_gives_colours_xterm_takes', () => {
    for (const [name, t] of Object.entries(TERMINAL_THEMES)) {
      expect(t.foreground, name).toMatch(/^#[0-9a-f]{6}$/i);
      expect(mix(t.background!, t.foreground!, 0.22), name).toMatch(/^#[0-9a-f]{6}$/);
    }
    expect(mix('#000000', '#ffffff', 0.5)).toBe('#808080');
    expect(fold('İA')).toBe('İa');
  });
});
