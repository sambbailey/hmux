import { Terminal } from '@xterm/xterm';
import { swallowQueries, writeChunked } from './terminal-native';

/** What the terminal answers to `data`, as it would be typed into the program. */
async function answers(term: Terminal, data: string): Promise<string> {
  let got = '';
  const sub = term.onData((d) => (got += d));
  await new Promise<void>((r) => term.write(data, r));
  sub.dispose();
  return got;
}

const ANSWERED_BY_TMUX = {
  'device attributes': '\x1b[c',
  'secondary attributes': '\x1b[>c',
  'cursor position': '\x1b[6n',
  'terminal version': '\x1b[>q',
  'text colour': '\x1b]10;?\x1b\\',
  'background colour': '\x1b]11;?\x1b\\',
};

describe('native terminal', () => {
  it('swallows_only_what_tmux_answers', async () => {
    const term = new Terminal({ allowProposedApi: true });
    expect(await answers(term, '\x1b[c')).not.toBe('');
    swallowQueries(term);
    for (const [name, q] of Object.entries(ANSWERED_BY_TMUX)) expect(await answers(term, q), name).toBe('');
    // tmux leaves mode questions to the terminal.
    expect(await answers(term, '\x1b[?2004$p')).toContain('\x1b[?2004;');
    // Ordinary output is untouched.
    await answers(term, 'a\x1b[2;5Hb');
    expect(term.buffer.active.getLine(1)?.translateToString(true)).toBe('    b');
    term.dispose();
  });

  it('queries_stay_swallowed_after_a_reset', async () => {
    const term = new Terminal({ allowProposedApi: true });
    swallowQueries(term);
    await answers(term, 'old\x1bc');
    expect(term.buffer.active.getLine(0)?.translateToString(true)).toBe('');
    for (const [name, q] of Object.entries(ANSWERED_BY_TMUX)) expect(await answers(term, q), name).toBe('');
    term.dispose();
  });

  it('answers_again_once_disposed', async () => {
    const term = new Terminal({ allowProposedApi: true });
    swallowQueries(term).dispose();
    expect(await answers(term, '\x1b[6n')).toBe('\x1b[1;1R');
    term.dispose();
  });

  it('writes_large_output_in_32k_pieces_in_order', () => {
    const got: Uint8Array[] = [];
    const bytes = Uint8Array.from({ length: 70_000 }, (_, i) => i % 251);
    writeChunked({ write: (d) => void got.push(d as Uint8Array) }, bytes);
    expect(got.map((g) => g.length)).toEqual([32_768, 32_768, 4_464]);
    expect(Uint8Array.from(got.flatMap((g) => [...g]))).toEqual(bytes);
  });
});
