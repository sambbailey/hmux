import { GRIDS, JOBS, jobFromName, jobOf, mateDot } from './job';

describe('jobs', () => {
  it('matches whole words of a name, a tests word winning', () => {
    const got = Object.fromEntries(
      ['api-tests', 'ui tests', 'api docs', 'ui', 'QA', 'docs writer', 'CI', 'auth', 'UX', 'sql', 'guide', 'alpha', 'frontendDev', 'e2e', 'Tests 2'].map((n) => [n, jobFromName(n)]),
    );
    expect(got).toEqual({
      'api-tests': 'tests', 'ui tests': 'tests', 'api docs': 'backend', ui: 'frontend', QA: 'tests', 'docs writer': 'docs',
      CI: 'devops', auth: 'security', UX: 'design', sql: 'data', guide: 'plain', alpha: 'plain', frontendDev: 'frontend', e2e: 'tests', 'Tests 2': 'tests',
    });
  });

  it('a stored job wins over the name', () => {
    expect(jobOf({ name: 'ui', job: 'data' })).toBe('data');
    expect(jobOf({ name: 'ui', job: null })).toBe('frontend');
    expect(jobOf({ name: 'ui' })).toBe('frontend');
  });

  it('has a 10×10 grid for each of the nine', () => {
    expect(JOBS.map((j) => j.label)).toEqual(['Frontend', 'Backend', 'Tests', 'Docs', 'Security', 'DevOps', 'Design', 'Data', 'Plain']);
    for (const { job } of JOBS) {
      expect(GRIDS[job]).toHaveLength(10);
      for (const row of GRIDS[job]) expect(row).toMatch(/^[#.]{10}$/);
    }
  });

  it('maps a status to a dot', () => {
    expect(['needs_you', 'running', 'stopped', 'done', 'shell'].map(mateDot)).toEqual(['needs_you', 'running', 'stopped', 'idle', 'idle']);
  });
});
