import { describe, expect, it } from 'vitest';
import { renderMarkdown } from './markdown';

describe('renderMarkdown', () => {
  it('renders bold, italic and inline code', () => {
    const html = renderMarkdown('1. **Check.** Every *hour* it asks `crates/auto_update`.');
    expect(html).toContain('<strong>Check.</strong>');
    expect(html).toContain('<em>hour</em>');
    expect(html).toContain('<code>crates/auto_update</code>');
  });

  it('renders headings, lists and nested lists', () => {
    const html = renderMarkdown('## Doing this\n\n- **App:**\n  - On launch\n  - On a timer');
    expect(html).toContain('<h2>Doing this</h2>');
    expect(html.match(/<ul>/g)?.length).toBe(2);
    expect(html).toContain('<li>On launch</li>');
  });

  it('renders fenced code blocks with their text escaped', () => {
    const html = renderMarkdown('```ts\nconst a = 1 < 2;\n```');
    expect(html).toContain('<pre><code class="language-ts">const a = 1 &lt; 2;');
  });

  it('renders GFM tables', () => {
    const html = renderMarkdown('| a | b |\n|---|---|\n| 1 | 2 |');
    expect(html).toContain('<table>');
    expect(html).toContain('<td>1</td>');
  });

  it('shows raw HTML as text instead of dropping it', () => {
    expect(renderMarkdown('See https://github.com/<you>/<repo>/releases')).toContain('&lt;you&gt;');
    expect(renderMarkdown('Wrap it in <Component> first')).toContain('&lt;Component&gt;');
    const block = renderMarkdown('<div onclick="x()">hi</div>');
    expect(block).not.toContain('<div');
    expect(block).toContain('&lt;div');
  });

  it('renders images as their alt text rather than loading them', () => {
    const html = renderMarkdown('![a chart](https://example.com/c.png)');
    expect(html).not.toContain('<img');
    expect(html).toContain('a chart');
  });

  it('keeps http links and drops unsafe ones to their text', () => {
    expect(renderMarkdown('[docs](https://tauri.app)')).toContain('<a href="https://tauri.app">docs</a>');
    const bad = renderMarkdown('[x](javascript:alert(1))');
    expect(bad).not.toContain('<a');
    expect(bad).toContain('x');
  });
});
