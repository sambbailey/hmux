import { FileChangeDto } from '../api.service';
import { DiffRow, lineDiff } from '../diff';

/** A changed file as the board's diff views show it. */
export interface FileView {
  path: string;
  status: string;
  rows: DiffRow[] | null;
}

/** Rows to show for a changed file; null when the backend sent no text (binary or too large). */
export function fileRows(f: FileChangeDto): DiffRow[] | null {
  if (f.status === 'D') {
    return f.old === null ? null : trimEol(f.old).split('\n').map((text, i) => ({ kind: 'del', no: i + 1, text }));
  }
  return f.new === null ? null : lineDiff(f.old === null ? null : trimEol(f.old), trimEol(f.new));
}

/** Drop the file's final newline so it is not shown (or counted) as an empty last line, like git. */
function trimEol(text: string): string {
  return text.endsWith('\n') ? text.slice(0, -1) : text;
}

/** `+12 −3` for a file's rows. */
export function rowStat(rows: DiffRow[] | null): [number, number] {
  let add = 0, del = 0;
  for (const r of rows ?? []) {
    if (r.kind === 'add') add++;
    else if (r.kind === 'del') del++;
  }
  return [add, del];
}
