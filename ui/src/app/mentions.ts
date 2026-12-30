/**
 * A mention in a message's text is a Markdown link: `[@Name](agent:<id>/<name>)`
 * until the message is sent, `[@name](file:///abs/path)` for a file and for the
 * copy of an agent's chat. A `ref` is `agent:<id>/<name>` or an absolute path (a
 * folder ends in `/`).
 */
import { chipAgent } from './at-agents';
import { baseName, chipNames } from './at-mention';

export interface Mention {
  start: number;
  end: number;
  ref: string;
}

export type MentionPart = { text: string } | { ref: string; name: string; tail: string };

const LINK = /\[@[^\]\n]*\]\((agent:|file:\/\/)([^\s()]*)\)/g;
/** Punctuation that stays on a chip's line. */
export const TAIL = /^[.,;:!?…)\]}'"’”]*/;
const IMAGE = /\.(png|jpe?g|gif|webp)$/i;

/** As the runtime's `file_uri` encodes a path. */
const encode = (part: string) =>
  encodeURIComponent(part).replace(/[!'()*]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase());
const fileUri = (path: string) => 'file://' + path.split('/').map(encode).join('/');

export function mentionLink(ref: string): string {
  const label = baseName(ref).replace(/[[\]@\r\n]/g, '-');
  const agent = chipAgent(ref);
  return `[@${label}](${agent ? `agent:${agent.id}/${encode(agent.name)}` : fileUri(ref)})`;
}

/** The ref a link's target names; null when it names none. */
function refOf(scheme: string, target: string): string | null {
  try {
    if (scheme === 'file://') return target.startsWith('/') ? target.split('/').map(decodeURIComponent).join('/') : null;
    const cut = target.indexOf('/');
    return cut < 0 ? null : `agent:${target.slice(0, cut)}/${decodeURIComponent(target.slice(cut + 1))}`;
  } catch {
    return null;
  }
}

export function mentionsIn(text: string): Mention[] {
  return [...text.matchAll(LINK)].flatMap((m) => {
    const ref = refOf(m[1], m[2]);
    return ref === null ? [] : [{ start: m.index, end: m.index + m[0].length, ref }];
  });
}

/** `text` with each link replaced by what `as` makes of it. */
function replaceLinks(text: string, as: (ref: string, link: string) => string): string {
  let out = '';
  let from = 0;
  for (const m of mentionsIn(text)) {
    out += text.slice(from, m.start) + as(m.ref, text.slice(m.start, m.end));
    from = m.end;
  }
  return out + text.slice(from);
}

export function mentionParts(text: string): MentionPart[] {
  const mentions = mentionsIn(text);
  const names = chipNames([...new Set(mentions.map((m) => m.ref))]);
  const parts: MentionPart[] = [];
  let from = 0;
  for (const m of mentions) {
    if (m.start > from) parts.push({ text: text.slice(from, m.start) });
    const tail = TAIL.exec(text.slice(m.end))![0];
    parts.push({ ref: m.ref, name: names[m.ref], tail });
    from = m.end + tail.length;
  }
  if (from < text.length) parts.push({ text: text.slice(from) });
  return parts;
}

/** Exactly the text the chips render. */
export const shownText = (text: string) =>
  mentionParts(text)
    .map((p) => ('ref' in p ? p.name + p.tail : p.text))
    .join('');

export const plainMentions = (text: string) => replaceLinks(text, (ref) => `@${baseName(ref)}`);

export const withoutAgents = (text: string) => replaceLinks(text, (ref, link) => (chipAgent(ref) ? '' : link)).trim();

export const agentLinks = (text: string) =>
  mentionsIn(text)
    .filter((m) => chipAgent(m.ref))
    .map((m) => text.slice(m.start, m.end))
    .join(' ');

/** The pictures a text mentions, once each: sent along, so the model sees them. */
export const mentionedImages = (text: string) => [...new Set(mentionsIn(text).map((m) => m.ref).filter((r) => !chipAgent(r) && IMAGE.test(r)))];

/** A message as a ticket's words, where no chip can show. */
export function forTicket(text: string): { text: string; images: string[] } {
  return {
    text: replaceLinks(text, (ref) => (chipAgent(ref) ? `@${baseName(ref)}` : ref)),
    images: mentionedImages(text),
  };
}

/** The message as it is sent: each agent's chat copied once and linked at its places. */
export async function sendable(
  text: string,
  copy: (id: string, name: string) => Promise<string>,
): Promise<{ text: string; images: string[]; mentions: string[] }> {
  const agents = new Map<string, string>();
  for (const m of mentionsIn(text)) {
    const agent = chipAgent(m.ref);
    if (agent && !agents.has(agent.id)) agents.set(agent.id, agent.name);
  }
  const paths = new Map(await Promise.all([...agents].map(async ([id, name]) => [id, await copy(id, name)] as const)));
  const sent = replaceLinks(text, (ref, link) => {
    const agent = chipAgent(ref);
    return agent ? mentionLink(paths.get(agent.id)!) : link;
  });
  return { text: sent, images: mentionedImages(text), mentions: [...agents.keys()] };
}

/** The files a text doesn't already link at their place: the runtime names these after it. */
export const unlinked = (text: string, files: string[]) => files.filter((f) => !text.includes(`](${fileUri(f)})`));

/** How the transcript will show a prompt: the runtime's `shown_prompt`. */
export function shownPrompt(text: string, files: string[]): string {
  const names = unlinked(text, files).map((f) => `@${baseName(f)}`);
  return [plainMentions(text), names.join(' ')].filter(Boolean).join('\n\n');
}

/** A message as an edit field shows it: each link as `@` and its chip's name, so two of one name read apart; with where each one went. */
function editable(text: string): { shown: string; spans: { start: number; end: number; link: string }[] } {
  const mentions = mentionsIn(text);
  const names = chipNames([...new Set(mentions.map((m) => m.ref))]);
  const spans: { start: number; end: number; link: string }[] = [];
  let shown = '';
  let from = 0;
  for (const m of mentions) {
    shown += text.slice(from, m.start);
    const name = `@${names[m.ref]}`;
    spans.push({ start: shown.length, end: shown.length + name.length, link: text.slice(m.start, m.end) });
    shown += name;
    from = m.end;
  }
  return { shown: shown + text.slice(from), spans };
}

export const editableMentions = (text: string) => editable(text).shown;

/**
 * `edited`, a message shown by `editableMentions(original)`, with original's
 * links back: those outside the changed part stay where they were, those in it
 * go over their `@name` if it is still there, and a name no longer there is dropped.
 */
export function restoreMentions(edited: string, original: string): string {
  const { shown, spans } = editable(original);
  if (edited === shown) return original;
  let head = 0;
  while (head < shown.length && head < edited.length && shown[head] === edited[head]) head++;
  let tail = 0;
  while (tail < shown.length - head && tail < edited.length - head && shown[shown.length - 1 - tail] === edited[edited.length - 1 - tail]) tail++;
  const shift = edited.length - shown.length;
  let out = '';
  let from = 0;
  for (const span of spans) {
    const name = shown.slice(span.start, span.end);
    let at: number;
    if (span.end <= head) at = span.start;
    else if (span.start >= shown.length - tail) at = span.start + shift;
    else {
      // In the changed part: the next whole `@name` there (`@a.ts` is not in `@a.tsx`).
      at = edited.indexOf(name, Math.max(from, head));
      while (at >= 0 && at < edited.length - tail && !name.endsWith('/') && /^(?:[\p{L}\p{N}_-]|\.[\p{L}\p{N}])/u.test(edited.slice(at + name.length))) {
        at = edited.indexOf(name, at + 1);
      }
      if (at >= edited.length - tail) at = -1;
    }
    if (at < from || edited.slice(at, at + name.length) !== name) continue;
    out += edited.slice(from, at) + span.link;
    from = at + name.length;
  }
  return out + edited.slice(from);
}

/** A copy of an agent's chat, saved for a message that mentioned it. */
export const isChatCopy = (path: string) => /\/chats\/\d{15,}\/[^/]+$/.test(path);
