// @ts-nocheck — loads a plain JS file shipped with the QA build only.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

const SRC = readFileSync(resolve(process.cwd(), '../src-tauri/assets/qa-driver.js'), 'utf8');

function load(): any {
  delete (window as any).__hmuxQa;
  new Function(SRC)();
  return (window as any).__hmuxQa;
}

describe('qa driver helper', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('click_clicks_the_indexed_match', () => {
    document.body.innerHTML = '<button class="b">one</button><button class="b">two</button>';
    const hits: string[] = [];
    document.querySelectorAll('.b').forEach((b) => b.addEventListener('click', () => hits.push(b.textContent!)));
    const qa = load();
    expect(qa.click('.b')).toEqual({ clicked: true });
    expect(qa.click('.b', 1)).toEqual({ clicked: true });
    expect(hits).toEqual(['one', 'two']);
  });

  it('click_not_found_and_bad_selector_are_errors_not_throws', () => {
    const qa = load();
    expect(qa.click('.nope')).toEqual({ error: 'not_found' });
    document.body.innerHTML = '<i class="x"></i>';
    expect(qa.click('.x', 3)).toEqual({ error: 'not_found' });
    expect(qa.click('##')).toEqual({ error: 'bad_selector' });
    expect(qa.text('##')).toEqual({ error: 'bad_selector' });
    expect(qa.key({ key: 'a', selector: '##' })).toEqual({ error: 'bad_selector' });
  });

  it('text_returns_text_and_the_aria_attributes_in_order', () => {
    document.body.innerHTML =
      '<button class="r" title="T1" aria-label="L1" aria-selected="true" aria-expanded="false"> one </button>' +
      '<button class="r"><b>two</b> x</button>';
    const rows = load().text('.r');
    expect(rows).toHaveLength(2);
    expect(rows[0]).toEqual({
      text: 'one', title: 'T1', ariaLabel: 'L1', ariaSelected: 'true', ariaExpanded: 'false',
      className: 'r', disabled: false,
    });
    expect(rows[1]).toEqual({
      text: 'two x', title: null, ariaLabel: null, ariaSelected: null, ariaExpanded: null,
      className: 'r', disabled: false,
    });
    expect(load().text('.none')).toEqual([]);
  });

  it('text_reports_disabled_buttons', () => {
    document.body.innerHTML = '<button class="d" disabled>x</button><button class="d">y</button>';
    expect(load().text('.d').map((r: any) => r.disabled)).toEqual([true, false]);
  });

  it('key_dispatches_keydown_then_keyup_with_modifiers_on_the_target', () => {
    document.body.innerHTML = '<input id="i"><div id="o"></div>';
    const seen: string[] = [];
    const rec = (e: any) => seen.push(`${e.type}:${e.key}:${+e.ctrlKey}${+e.altKey}${+e.shiftKey}${+e.metaKey}:${e.target.id}`);
    for (const t of ['keydown', 'keyup']) document.getElementById('i')!.addEventListener(t, rec);
    document.addEventListener('keydown', (e) => seen.push(`doc:${e.type}:${e.defaultPrevented}`));
    const r = load().key({ key: 'k', meta: true, alt: true, selector: '#i' });
    expect(r).toEqual({ dispatched: true });
    expect(seen).toEqual(['keydown:k:0101:i', 'doc:keydown:false', 'keyup:k:0101:i']);
  });

  it('key_events_carry_the_code_the_apps_shortcuts_match_on', () => {
    const codes: string[] = [];
    document.addEventListener('keydown', (e) => codes.push(e.code));
    const qa = load();
    for (const key of ['k', 'B', ',', '3', 'Escape', 'ArrowLeft', ' ']) qa.key({ key });
    expect(codes).toEqual(['KeyK', 'KeyB', 'Comma', 'Digit3', 'Escape', 'ArrowLeft', 'Space']);
  });

  it('key_defaults_to_the_focused_element', () => {
    document.body.innerHTML = '<input id="a"><input id="b">';
    (document.getElementById('b') as HTMLElement).focus();
    const targets: string[] = [];
    document.addEventListener('keydown', (e: any) => targets.push(e.target.id));
    expect(load().key({ key: 'Enter' })).toEqual({ dispatched: true });
    expect(targets).toEqual(['b']);
  });

  it('key_not_found_selector', () => {
    expect(load().key({ key: 'x', selector: '.nope' })).toEqual({ error: 'not_found' });
  });

  it('is_idempotent', () => {
    const first = load();
    new Function(SRC)();
    expect((window as any).__hmuxQa).toBeDefined();
    expect(typeof first.click).toBe('function');
  });
});
