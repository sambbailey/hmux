/** Grow a textarea with its text where the browser can't do it itself (`field-sizing`, missing before macOS 26). */
export function growTextarea(el: HTMLTextAreaElement): void {
  if (typeof CSS !== 'undefined' && CSS.supports?.('field-sizing', 'content')) return;
  el.style.height = 'auto';
  if (el.scrollHeight) el.style.height = `${el.scrollHeight}px`;
}
