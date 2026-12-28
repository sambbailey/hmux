import type { AgentDto } from './api.service';
import { initials, isBusy, railState, tileColour, TILE_COLOURS } from './rail';

const a = (status: string) => ({ id: status, name: status, status });

describe('railState', () => {
  it('prioritises needs_you > done > working > quiet', () => {
    expect(railState([a('running'), a('done'), a('needs_you'), a('needs_you')])).toEqual({
      state: 'needs_you',
      needsCount: 2,
    });
    expect(railState([a('running'), a('done')]).state).toBe('done');
    expect(railState([a('idle'), a('running')]).state).toBe('working');
    expect(railState([a('idle'), a('stopped')]).state).toBe('quiet');
    expect(railState([])).toEqual({ state: 'quiet', needsCount: 0 });
  });
});

describe('initials', () => {
  it('derives tile text', () => {
    expect(initials('Remux')).toBe('Re');
    expect(initials('bailey wedding')).toBe('BW');
    expect(initials('  ')).toBe('?');
    expect(initials('')).toBe('?');
    expect(initials('x')).toBe('X');
  });
});

describe('tileColour', () => {
  it('is stable and within the palette', () => {
    expect(tileColour('w1')).toBe(tileColour('w1'));
    for (const id of ['w1', 'w2', 'abc', 'zzz-123', '']) {
      expect(TILE_COLOURS as readonly string[]).toContain(tileColour(id));
    }
    expect(TILE_COLOURS.length).toBe(8);
  });
});

describe('command tabs', () => {
  const cmd = (status: string) => ({ id: 'c', name: 'dev', kind: 'shell', runName: 'dev', status }) as unknown as AgentDto;

  it('a running command makes its workspace running', () => {
    expect(isBusy(cmd('idle'), 0)).toBe(true);
    expect(railState([cmd('idle')]).state).toBe('working');
  });

  it('an ended command and a plain terminal do not', () => {
    expect(isBusy(cmd('stopped'), 0)).toBe(false);
    expect(railState([{ ...cmd('idle'), runName: undefined }]).state).toBe('quiet');
  });
});
