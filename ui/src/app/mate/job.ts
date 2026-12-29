/** A teammate's job and the pixel character that stands for it. */
export type Job = 'frontend' | 'backend' | 'tests' | 'docs' | 'security' | 'devops' | 'design' | 'data' | 'plain';

export type MateDot = 'running' | 'idle' | 'needs_you' | 'stopped';

export const JOBS: readonly { job: Job; label: string }[] = [
  { job: 'frontend', label: 'Frontend' },
  { job: 'backend', label: 'Backend' },
  { job: 'tests', label: 'Tests' },
  { job: 'docs', label: 'Docs' },
  { job: 'security', label: 'Security' },
  { job: 'devops', label: 'DevOps' },
  { job: 'design', label: 'Design' },
  { job: 'data', label: 'Data' },
  { job: 'plain', label: 'Plain' },
];

/** Whole words of a name that give its job away. */
const WORDS: Partial<Record<Job, string>> = {
  frontend: 'frontend front ui web css angular react',
  backend: 'backend back api server daemon rust',
  tests: 'tests test testing tester qa e2e',
  docs: 'docs doc documentation writer readme',
  security: 'security auth audit',
  devops: 'devops ops ci deploy release infra build',
  design: 'design designer ux',
  data: 'data db database sql analytics',
};
const BY_WORD = new Map(Object.entries(WORDS).flatMap(([job, words]) => words.split(' ').map((w) => [w, job as Job] as const)));

/** A tests word anywhere wins; otherwise the first word that matches. */
export function jobFromName(name: string): Job {
  const jobs = name
    .replace(/([a-z])([A-Z])/g, '$1 $2')
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .map((w) => BY_WORD.get(w) ?? BY_WORD.get(w.replace(/\d+$/, '')));
  return jobs.includes('tests') ? 'tests' : (jobs.find((j) => j) ?? 'plain');
}

export function jobOf(a: { name: string; job?: Job | null }): Job {
  return a.job ?? jobFromName(a.name);
}

/** The corner dot of a teammate whose agent has this status. */
export function mateDot(status: string): MateDot {
  return status === 'needs_you' || status === 'running' || status === 'stopped' ? status : 'idle';
}

const HEAD = ['..........', '.########.', '.##.##.##.', '.##.##.##.', '.########.', '..######..'];
const hat = (...rows: string[]): readonly string[] => [...rows, ...HEAD];

/** Ten rows of ten, `#` filled: a head, two eyes and one piece of headgear. */
export const GRIDS: Record<Job, readonly string[]> = {
  frontend: hat('.....#....', '..######..', '.########.', '#########.'),
  backend: hat('#........#', '#..####..#', '##########', '..######..'),
  tests: ['..........', '..######..', '.########.', '..........', '####..####', '#..####..#', '#..####..#', '####..####', '..........', '..######..'],
  docs: hat('.....##...', '....###...', '...#####..', '##########'),
  security: ['...####...', '.########.', '###....###', '##......##', '##.#..#.##', '##.#..#.##', '##......##', '###....###', '.########.', '..######..'],
  devops: hat('...####...', '..#.##.#..', '.##.##.##.', '##########'),
  design: hat('..........', '.#..##..#.', '.########.', '.########.'),
  data: ['....##....', '....##....', '..........', '..######..', '.########.', '.########.', '.##.##.##.', '.##.##.##.', '.########.', '..######..'],
  plain: hat('..........', '..........', '..........', '..........'),
};
