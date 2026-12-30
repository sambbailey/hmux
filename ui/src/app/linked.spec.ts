import type { AgentDto, WorkspaceDto } from './api.service';
import { homeOf, listed, twinsOf, withOffline } from './linked';

const agent = (id: string, status = 'running') => ({ id, name: id, kind: 'acp', status }) as AgentDto;
const link = { remoteId: 'r1', remoteName: 'devbox', remoteWorkspaceId: 'far', remotePath: '/code/a', autoBringIn: false, pushAfter: false };
const home: WorkspaceDto = { id: 'a', name: 'a', path: '/a', agents: [], groups: [], link };
const twin: WorkspaceDto = { id: 'far', name: 'a', path: '/code/a', agents: [agent('x')], groups: [], connectionId: 'r1' };
const other: WorkspaceDto = { id: 'o', name: 'o', path: '/o', agents: [], groups: [], connectionId: 'r1' };
const up = () => true;
const down = () => false;

describe('linked workspaces', () => {
  it('pairs only the named workspace on the named remote', () => {
    const elsewhere = { ...twin, connectionId: 'r2' };
    expect([...twinsOf([home, elsewhere, other, twin]).entries()]).toEqual([['a', twin]]);
    expect(listed([home, twin, other])).toEqual([home, other]);
    expect(homeOf([home, twin, other], 'far')).toBe('a');
    expect(homeOf([home, twin, other], 'o')).toBe('o');
  });

  it('leaves unlinked workspaces alone', () => {
    const list = [{ ...home, link: undefined }, twin];
    expect(listed(list)).toBe(list);
  });

  it('keeps the twin, idle, while its remote is away', () => {
    const seen = withOffline([home, twin], {}, up).saved;
    const { list } = withOffline([home], seen, down);
    expect(list.map((w) => w.id)).toEqual(['a', 'far']);
    expect(withOffline([home], seen, down).kept).toEqual(['far']);
    expect(withOffline([home, twin], seen, down).kept).toEqual([]);
    expect(list[1].agents.map((a) => [a.id, a.status])).toEqual([['x', 'idle']]);
    expect(withOffline([home], {}, down).list[1].agents).toEqual([]);
  });

  it('forgets a twin that is gone from a connected remote, or unlinked', () => {
    const seen = withOffline([home, twin], {}, up).saved;
    expect(withOffline([home], seen, up)).toEqual({ list: [home], saved: {}, kept: [] });
    expect(withOffline([{ ...home, link: undefined }], seen, down).saved).toEqual({});
  });
});
