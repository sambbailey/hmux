import { matchShortcut } from './shortcuts';

const k = (
  code: string,
  o: Partial<Record<'metaKey' | 'altKey' | 'ctrlKey' | 'shiftKey', boolean>> = {},
) => ({ code, metaKey: false, altKey: false, ctrlKey: false, shiftKey: false, ...o });

describe('matchShortcut', () => {
  it.each([
    [k('Digit1', { metaKey: true }), { kind: 'agent', index: 0 }],
    [k('Digit9', { metaKey: true }), { kind: 'agent', index: 8 }],
    [k('Digit3', { metaKey: true, altKey: true }), { kind: 'workspace', index: 2 }],
    [k('Digit1', { metaKey: true, shiftKey: true }), null],
    [k('Digit1', { metaKey: true, altKey: true, shiftKey: true }), null],
    [k('Digit1'), null],
    [k('Digit1', { altKey: true }), null],
    [k('Digit1', { metaKey: true, ctrlKey: true }), null],
    [k('Digit0', { metaKey: true }), null],
    [k('Digit0', { metaKey: true, altKey: true }), { kind: 'overview' }],
    [k('KeyA', { metaKey: true }), null],
    [k('Comma', { metaKey: true }), { kind: 'settings' }],
    [k('KeyS', { metaKey: true }), null],
    [k('KeyS'), null],
    [k('KeyS', { metaKey: true, shiftKey: true }), null],
    [k('KeyS', { metaKey: true, altKey: true }), null],
    [k('Comma'), null],
    [k('Comma', { metaKey: true, shiftKey: true }), null],
    [k('Comma', { metaKey: true, altKey: true }), null],
    [k('Comma', { metaKey: true, ctrlKey: true }), null],
    [k('ArrowRight', { metaKey: true, altKey: true }), { kind: 'teammate', dir: 1 }],
    [k('ArrowLeft', { metaKey: true, altKey: true }), { kind: 'teammate', dir: -1 }],
    [k('ArrowLeft', { metaKey: true }), null],
    [k('ArrowRight', { altKey: true }), null],
    [k('ArrowRight', { metaKey: true, altKey: true, shiftKey: true }), null],
    [k('KeyR', { metaKey: true }), { kind: 'restart' }],
    [k('KeyR'), null],
    [k('KeyR', { metaKey: true, shiftKey: true }), null],
    [k('KeyR', { metaKey: true, altKey: true }), null],
    [k('KeyB', { metaKey: true }), { kind: 'board' }],
    [k('KeyO', { metaKey: true }), { kind: 'openInWorkspace' }],
    [k('KeyO', { metaKey: true, altKey: true }), null],
    [k('KeyJ', { metaKey: true }), { kind: 'jump' }],
    [k('KeyJ'), null],
    [k('KeyJ', { metaKey: true, shiftKey: true }), null],
    [k('KeyJ', { metaKey: true, altKey: true }), null],
    [k('KeyE', { metaKey: true }), { kind: 'files' }],
    [k('Backslash', { metaKey: true }), { kind: 'sidebar' }],
    [k('KeyE', { metaKey: true, altKey: true }), null],
    [k('KeyB'), null],
    [k('KeyB', { metaKey: true, shiftKey: true }), null],
    [k('KeyB', { metaKey: true, altKey: true }), null],
    [k('KeyK', { metaKey: true }), { kind: 'palette' }],
    [k('KeyF', { metaKey: true }), { kind: 'find' }],
    [k('KeyF', { metaKey: true, ctrlKey: true }), null],
    [k('KeyK'), null],
    [k('KeyK', { metaKey: true, shiftKey: true }), null],
    [k('KeyK', { metaKey: true, altKey: true }), null],
    [k('KeyT', { metaKey: true }), { kind: 'new', agent: 'acp' }],
    [k('KeyT', { metaKey: true, shiftKey: true }), { kind: 'new', agent: 'shell' }],
    [k('KeyT'), null],
    [k('KeyT', { shiftKey: true }), null],
    [k('KeyT', { metaKey: true, ctrlKey: true }), null],
  ])('%j', (e, want) => {
    expect(matchShortcut(e)).toEqual(want);
  });
});

describe('matchShortcut: new Claude tab and close', () => {
  it.each([
    [k('KeyT', { metaKey: true, altKey: true }), null],
    [k('KeyT', { metaKey: true, altKey: true, shiftKey: true }), null],
    [k('KeyT', { altKey: true }), null],
    [k('KeyG', { metaKey: true, shiftKey: true }), { kind: 'gitPane' }],
    [k('KeyG', { metaKey: true, altKey: true }), { kind: 'new', agent: 'grok' }],
    [k('KeyG', { metaKey: true, altKey: true, shiftKey: true }), null],
    [k('KeyC', { metaKey: true, altKey: true }), { kind: 'new', agent: 'codex' }],
    [k('KeyC', { metaKey: true }), null],
    [k('KeyC', { metaKey: true, altKey: true, shiftKey: true }), null],
    [k('KeyT', { metaKey: true }), { kind: 'new', agent: 'acp' }],
    [k('KeyW', { metaKey: true }), { kind: 'close' }],
    [k('KeyW'), null],
    [k('KeyW', { metaKey: true, shiftKey: true }), null],
    [k('KeyW', { metaKey: true, altKey: true }), null],
    [k('KeyW', { metaKey: true, ctrlKey: true }), null],
  ])('%j -> %j', (e, want) => {
    expect(matchShortcut(e)).toEqual(want);
  });
});
