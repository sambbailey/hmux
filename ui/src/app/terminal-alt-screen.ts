import type { IDisposable, Terminal } from '@xterm/xterm';

/**
 * xterm bug: a shrink while the alternate screen is still empty (before tmux
 * attaches) leaves that screen's row limit at the old height, because
 * `Buffer.resize` lowers it only for a filled buffer. The spare rows then fill
 * on the first scroll and a scrollbar appears over nothing.
 *
 * Changing `scrollback` makes xterm resize its buffers again; by the time the
 * switch is reported the alternate screen is filled, so its limit is corrected.
 */
export function keepAltScreenTrimmed(term: Terminal): IDisposable {
  return term.buffer.onBufferChange((buffer) => {
    if (buffer.type !== 'alternate') return;
    const scrollback = term.options.scrollback ?? 0;
    term.options.scrollback = scrollback + 1;
    term.options.scrollback = scrollback;
  });
}
