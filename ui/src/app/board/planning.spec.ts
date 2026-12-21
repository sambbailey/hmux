import { AgentDto, TicketDto } from '../api.service';
import { isPlanning, plannerOf } from './planning';

const agent = (id: string, planOf?: string): AgentDto => ({ id, name: id, status: 'idle', kind: 'acp', planOf }) as AgentDto;
const ticket = (p: Partial<TicketDto>): TicketDto => ({ id: 4, state: 'backlog', planApprovedMs: null, ...p }) as TicketDto;

describe('planning helpers', () => {
  const agents = [agent('a'), agent('p4', 'T-4')];

  it('plannerOf finds the agent planning that ticket', () => {
    expect(plannerOf(agents, 4)?.id).toBe('p4');
    expect(plannerOf(agents, 5)).toBeNull();
  });

  it('isPlanning only for an unapproved backlog ticket with a planner', () => {
    const p = agents[1];
    expect(isPlanning(ticket({}), p)).toBe(true);
    expect(isPlanning(ticket({ planApprovedMs: 1 }), p)).toBe(false);
    expect(isPlanning(ticket({ state: 'in_progress' }), p)).toBe(false);
    expect(isPlanning(ticket({}), null)).toBe(false);
  });
});
