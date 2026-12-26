import type { IDisposable, Terminal } from '@xterm/xterm';

/** History a native terminal keeps: as much as the backend's snapshot holds. */
export const NATIVE_SCROLLBACK = 10_000;

/** xterm only yields between writes, so a large one would hold up the window. */
const PIECE = 32 * 1024;

/**
 * On a native stream the terminal sees a program's questions (what are you,
 * where is the cursor, which colours) after tmux has already answered them. A
 * second answer would be typed into the program, so these get none. Everything
 * tmux does not answer, such as mode questions, is left to xterm.
 */
export function swallowQueries(term: Terminal): IDisposable {
  const p = term.parser;
  const yes = () => true;
  const ask = (d: string) => d.startsWith('?');
  const all = [
    p.registerCsiHandler({ final: 'c' }, yes),
    p.registerCsiHandler({ prefix: '>', final: 'c' }, yes),
    p.registerCsiHandler({ prefix: '=', final: 'c' }, yes),
    p.registerCsiHandler({ final: 'n' }, yes),
    p.registerCsiHandler({ prefix: '?', final: 'n' }, yes),
    p.registerCsiHandler({ prefix: '>', final: 'q' }, yes),
    p.registerOscHandler(10, ask),
    p.registerOscHandler(11, ask),
  ];
  return { dispose: () => all.forEach((d) => d.dispose()) };
}

/** Write in pieces, so the window can draw and take keys in between. */
export function writeChunked(term: Pick<Terminal, 'write'>, bytes: Uint8Array): void {
  for (let i = 0; i < bytes.length; i += PIECE) term.write(bytes.subarray(i, i + PIECE));
}
