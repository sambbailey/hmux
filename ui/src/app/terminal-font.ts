/** Monospace from the system (`ui-monospace` finds SF Mono in WKWebView even where the name does not). */
export const TERMINAL_FALLBACK_FONT = 'ui-monospace, "SF Mono", Menlo, monospace';
/** JetBrains Mono, as in Ghostty; it is bundled, and symbols it lacks come from the system font. */
export const TERMINAL_FONT = `"JetBrains Mono", ${TERMINAL_FALLBACK_FONT}`;

const FACES = ['', 'bold ', 'italic ', 'italic bold '].map((f) => `${f}13px "JetBrains Mono"`);
const pageFonts = () => (document as Document & { fonts?: FontFaceSet }).fonts;

/** Every face can be drawn now. A terminal draws on a canvas, which does not wait for a font. */
export function terminalFontReady(fonts: FontFaceSet | undefined = pageFonts()): boolean {
  return !fonts || FACES.every((f) => fonts.check(f));
}

/** Load every face; one that fails leaves the fallback font in place. */
export async function loadTerminalFont(fonts: FontFaceSet | undefined = pageFonts()): Promise<void> {
  if (fonts) await Promise.allSettled(FACES.map((f) => fonts.load(f)));
}
