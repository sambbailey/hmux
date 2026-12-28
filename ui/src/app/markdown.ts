import { Marked, Tokens } from 'marked';

const escapeHtml = (s: string): string =>
  s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

/** Links a click may open in the browser; anything else renders as its text. */
export const SAFE_HREF = /^(https?:|mailto:)/i;

const md = new Marked({ gfm: true, breaks: false });
md.use({
  renderer: {
    // Claude often writes `<Component>` or `<you>/<repo>` in prose: show it, don't drop it.
    html(t: Tokens.HTML | Tokens.Tag): string {
      return escapeHtml(t.text);
    },
    // No remote fetches from the transcript; an image reads as its alt text.
    image(t: Tokens.Image): string {
      return escapeHtml(t.text);
    },
    link(t: Tokens.Link): string | false {
      return SAFE_HREF.test(t.href) ? false : this.parser.parseInline(t.tokens);
    },
  },
});

/** Claude's markdown as HTML. Raw HTML in the source is shown as text. */
export function renderMarkdown(text: string): string {
  return (md.parse(text, { async: false }) as string).trim();
}

/** A click on a link in rendered markdown: the app's webview never navigates. Returns the address to open in the browser, if any. */
export function clickedLink(e: MouseEvent): string | null {
  const a = (e.target as Element | null)?.closest?.('.md a');
  if (!a) return null;
  e.preventDefault();
  const href = a.getAttribute('href') ?? '';
  return SAFE_HREF.test(href) ? href : null;
}
