const TITLE_MAX = 60;

/** A ticket title from the owner's first thought: its first line, cut at 60 characters on a word boundary. */
export function ticketTitle(thought: string): string {
  const line = thought.split('\n').map((l) => l.trim()).find((l) => l) ?? '';
  if (line.length <= TITLE_MAX) return line;
  const cut = line.slice(0, TITLE_MAX);
  if (line[TITLE_MAX] === ' ') return cut;
  const at = cut.lastIndexOf(' ');
  return (at > 0 ? cut.slice(0, at) : cut).trimEnd();
}
