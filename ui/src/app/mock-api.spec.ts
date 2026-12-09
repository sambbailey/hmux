import { vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), Channel: class {} }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));

import { MockHmuxApi } from './mock-api';

describe('mock board', () => {
  it('mock_has_plan_stages', async () => {
    const { tickets } = await new MockHmuxApi().boardState('w');
    const backlog = (stage: string) => tickets.find((t) => t.state === 'backlog' && t.planStage === stage);
    expect(backlog('talk')).toBeTruthy();
    expect(backlog('design')?.design).not.toBe('');
    const plan = backlog('plan');
    expect(plan?.kind).toBe('epic');
    expect(plan?.subtaskIds?.length).toBe(2);
    expect(plan?.planApprovedMs).toBeNull();
    const steps = plan!.plan;
    expect(new Set(steps.map((s) => s.sub))).toEqual(new Set(plan!.subtaskIds));
    expect(steps.some((s) => s.newFiles.length > 0)).toBe(true);
    for (const s of steps) for (const f of s.newFiles) expect(s.files).toContain(f);

    const building = tickets.find((t) => t.state === 'in_progress' && t.planStage === 'approved')!;
    expect(building.plan.filter((s) => s.status === 'done').length).toBe(2);
    expect(building.plan.length).toBe(3);
    expect(building.planChange?.n).toBe(3);
    expect(building.planChange?.after.files).toContain('workspace.rs');
  });
});
