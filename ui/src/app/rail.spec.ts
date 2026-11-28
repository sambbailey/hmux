import { initials, railState, tileColour, TILE_COLOURS } from './rail';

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
