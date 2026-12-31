import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardConfigDto, BrowserStateDto, HmuxApi } from '../api.service';
import { BoardSettingsComponent } from './board-settings.component';
import { signal } from '@angular/core';
import type { WorkspaceDto } from '../api.service';
import { LinkService } from '../link/link.service';
import { MOCK_LINK } from '../link/mock-link';
import { SharedSettingsService } from '../link/shared-settings.service';
import { RemotesService } from '../remotes.service';
import { WorkspaceStore } from '../workspace-store';

const EFFECTIVE: Record<string, unknown> = {
  auto_start: true, max_concurrent: 2, base_branch: null, check_command: '', check_timeout_secs: 900,
  max_check_retries: 3, setup_command: '', model: null, effort: null, advisor_enabled: false, advisor_base_model: 'claude-sonnet-5-5', advisor_model: 'claude-opus-5-5', advisor_escalate_after_check_failures: 2, advisor_escalate_on_ask: false, advisor_planner_picks: true, advisor_escalate_on_send_back: true, permission_mode: 'default',
  blocked_after_secs: 120, allow_subagents: true, allow_teams: false, agent_ticket_mode: 'auto',
  max_created_per_run: 5, max_nudges: 1, agents_decide_up_to: 6, ask_timeout_secs: 600, confirm_timeout_secs: 600, chats_message_ticket_agents: false, branch_template: 'hmux/t-{{id}}-{{slug}}',
  worktree_root: null, merge_style: 'no_ff', merge_message_template: '{{label}}: {{title}}',
  rerun_checks_before_merge: 'when_base_moved', auto_rebase_on_behind: true, delete_branch_on_merge: true,
  archive_tab_on_done: true, on_restart: 'block', require_commits_to_submit: true, notify_on: ['blocked', 'review'],
  columns: ['Backlog', 'In Progress', 'Review', 'Done'], prompt_template: 'Do {{title}}', nudge_prompt: 'n',
  checks_failed_prompt: 'c', rebase_prompt: 'r', send_back_prompt: 's',
  planner_model: 'claude-opus-5-5', planner_effort: null, reviewer_enabled: false, reviewer_model: null, reviewer_effort: null, reviewer_permission_mode: 'default', reviewer_auto_merge: false, reviewer_max_rounds: 3, reviewer_max_raised: 3, reviewer_max_concurrent: 1, reviewer_prompt: 'rv',
  proof_enabled: false, proof_build_command: '', proof_start_command: '', proof_stop_command: '', proof_sizes: [375, 768, 1280], proof_design_guide: null, proof_model: 'claude-sonnet-5-5', proof_effort: 'medium', proof_max_rounds: 2, proof_unproved: 'merge', proof_prompt: 'pp',
  unattended: false, combine_local_edits: true, merger_for: 'all', merger_model: null, merger_effort: null, merger_decides_up_to: null, merger_show_first: false, merger_quiet_mins: 2, merger_max_attempts: 2, merger_undo_days: 7, merger_prompt: 'mp',
  epic_max_concurrent: 1, epic_max_conflict_attempts: 3, epic_questions_to: 'lead', epic_prompt: 'ep', epic_ready_prompt: 'er', epic_conflict_prompt: 'ec', epic_question_prompt: 'eq', epic_integrate_prompt: 'ei',
};

async function setup(workspaceId: string | undefined, overridden: string[] = [], effective = EFFECTIVE, setImpl?: (...a: unknown[]) => Promise<BoardConfigDto>, mustAskNote?: string, browser: BrowserStateDto[] = [{ state: 'ready' }]) {
  const api = {
    boardConfigGet: vi.fn(async () => ({ effective, overridden, mustAskNote })),
    boardConfigSet: vi.fn(setImpl ?? (async (_w: unknown, partial: unknown) => ({
      effective: { ...effective, ...(partial as object) }, overridden,
    }))),
    // Answers in turn; the last one repeats.
    proofBrowserState: vi.fn(async () => (browser.length > 1 ? browser.shift()! : browser[0])),
    proofBrowserInstall: vi.fn(async () => {}),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(BoardSettingsComponent);
  if (workspaceId) f.componentRef.setInput('workspaceId', workspaceId);
  document.body.appendChild(f.nativeElement);
  f.detectChanges();
  await settle(f);
  return { f, el: f.nativeElement as HTMLElement, api };
}

async function settle(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await f.whenStable();
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
}

const row = (el: HTMLElement, key: string) => el.querySelector<HTMLElement>(`[data-key="${key}"]`)!;

describe('BoardSettingsComponent', () => {
  afterEach(() => vi.useRealTimers());

  it('every config key has a control', async () => {
    const { el } = await setup(undefined);
    const keys = [...el.querySelectorAll('[data-key]')].map((n) => n.getAttribute('data-key')).sort();
    expect(keys).toEqual(Object.keys(EFFECTIVE).sort());
  });

  it('the unattended switch says when conflicts can still wait, and shows a refusal', async () => {
    const off = await setup(undefined, [], { ...EFFECTIVE, unattended: true, merger_for: 'off' });
    expect(row(off.el, 'unattended').textContent).toContain('Conflicts can still wait for you: the merger is off.');
    TestBed.resetTestingModule();
    const shown = await setup(undefined, [], { ...EFFECTIVE, unattended: true, merger_show_first: true });
    expect(row(shown.el, 'unattended').textContent).toContain('Conflicts can still wait for you: you see merger results first.');
    TestBed.resetTestingModule();
    const quiet = await setup(undefined, [], { ...EFFECTIVE, unattended: false, merger_for: 'off' });
    expect(row(quiet.el, 'unattended').textContent).not.toContain('can still wait');
    TestBed.resetTestingModule();
    const { el, f } = await setup(undefined, [], EFFECTIVE, async () => {
      throw { errors: [{ key: 'unattended', message: 'must be true or false' }] };
    });
    row(el, 'unattended').querySelector<HTMLButtonElement>('[role="switch"]')!.click();
    await settle(f);
    expect(row(el, 'unattended').textContent).toContain('must be true or false');
  });

  it('the unattended switch says when it is not in effect', async () => {
    const here = 'Not in effect here: this workspace needs a check command. Without one, nothing would test a merge.';
    const each = 'Takes effect in each workspace that has a check command.';
    const on = { ...EFFECTIVE, unattended: true, check_command: ' ', merger_for: 'off' };
    const ws = await setup('w', [], on);
    const text = row(ws.el, 'unattended').textContent;
    expect(text).toContain(here);
    expect(text).not.toContain(each);
    expect(text).not.toContain('can still wait');
    expect(text).not.toContain('Proof is off');
    TestBed.resetTestingModule();
    const defaults = await setup(undefined, [], on);
    const shared = row(defaults.el, 'unattended').textContent;
    expect(shared).toContain(each);
    expect(shared).toContain('can still wait');
    expect(shared).toContain('Proof is off');
    TestBed.resetTestingModule();
    const set = await setup('w', [], { ...on, check_command: 'make test' });
    expect(row(set.el, 'unattended').textContent).not.toContain('check command');
  });

  it('has a Merger section after Reviewer and Proof', async () => {
    const { el, api, f } = await setup(undefined);
    const titles = [...el.querySelectorAll('h3.sub')].map((h) => h.textContent!.trim());
    expect(titles.slice(titles.indexOf('Reviewer'), titles.indexOf('Reviewer') + 3)).toEqual(['Reviewer', 'Proof', 'Merger']);
    const group = row(el, 'merger_for').closest('.group')!;
    expect([...group.querySelectorAll('[data-key]')].map((n) => n.getAttribute('data-key'))).toEqual([
      'combine_local_edits', 'merger_for', 'merger_model', 'merger_effort', 'merger_decides_up_to', 'merger_show_first',
      'merger_quiet_mins', 'merger_max_attempts', 'merger_undo_days', 'merger_prompt',
    ]);
    expect(row(el, 'auto_rebase_on_behind').textContent).toContain('No effect while the merger handles committed work');
    expect(row(el, 'merger_decides_up_to').textContent).toContain('Same as agents');
    const cmp = f.componentInstance as unknown as { pick(key: string, v: string): void };
    cmp.pick('merger_decides_up_to', '8');
    cmp.pick('merger_decides_up_to', '');
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { merger_decides_up_to: 8 });
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { merger_decides_up_to: null });
  });

  it('global mode shows no inherited labels or resets', async () => {
    const { el } = await setup(undefined);
    expect(el.textContent).not.toContain('Inherited');
    expect(el.querySelector('.reset')).toBeNull();
  });

  it('the level shows while dragged and saves once let go', async () => {
    const { el, api, f } = await setup(undefined);
    const r = row(el, 'agents_decide_up_to');
    expect(r.textContent).toContain('How to build it. Harder ones come to you.');
    const track = r.querySelector<HTMLElement>('.hmx-level')!;
    track.getBoundingClientRect = () => ({ left: 0, width: 312 }) as DOMRect;
    const at = (type: string, x: number) => track.dispatchEvent(new MouseEvent(type, { clientX: x, bubbles: true, cancelable: true }));
    at('pointerdown', 180);
    at('pointermove', 230);
    f.detectChanges();
    expect(r.textContent).toContain('Small visible changes.');
    await new Promise((d) => setTimeout(d, 450));
    expect(api.boardConfigSet).not.toHaveBeenCalled();
    at('pointerup', 230);
    await new Promise((d) => setTimeout(d, 450));
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { agents_decide_up_to: 8 });
  });

  it('says what 9 and 10 hand over', async () => {
    const nine = await setup(undefined, [], { ...EFFECTIVE, agents_decide_up_to: 9 });
    expect(row(nine.el, 'agents_decide_up_to').textContent).toContain('Almost everything in the ticket. Harder ones come to you.');
    TestBed.resetTestingModule();
    const ten = await setup(undefined, [], { ...EFFECTIVE, agents_decide_up_to: 10 });
    const text = row(ten.el, 'agents_decide_up_to').textContent!;
    expect(text).toContain('Also things on this Mac you won’t notice, like a free download.');
    expect(text).not.toContain('Harder ones');
  });

  it('shows the server’s must-ask line at every level, and none without one', async () => {
    const line = 'Must-ask questions always come to you: a sample.';
    for (const level of [0, 10]) {
      for (const workspace of [undefined, 'w1']) {
        const { el } = await setup(workspace, [], { ...EFFECTIVE, agents_decide_up_to: level }, undefined, line);
        expect(row(el, 'agents_decide_up_to').textContent).toContain(line);
        TestBed.resetTestingModule();
      }
    }
    const { el } = await setup(undefined);
    expect(el.textContent).not.toContain('Must-ask questions always');
  });

  it('the Unattended note says what still comes to you', async () => {
    const { el } = await setup(undefined);
    expect(row(el, 'unattended').textContent).toContain(
      'Agents decide up to at least level 9, the reviewer checks and merges, and a restart carries on. Must-ask questions still come to you.',
    );
  });

  it('inherited label for non-overridden keys', async () => {
    const { el } = await setup('w1', ['max_concurrent']);
    expect(row(el, 'auto_start').textContent).toContain('Inherited');
    expect(row(el, 'max_concurrent').textContent).not.toContain('Inherited');
    expect(row(el, 'max_concurrent').querySelector('.reset')).toBeTruthy();
    expect(row(el, 'auto_start').querySelector('.reset')).toBeNull();
  });

  it('reset sends null', async () => {
    const { el, api, f } = await setup('w1', ['max_concurrent']);
    row(el, 'max_concurrent').querySelector<HTMLElement>('.reset')!.click();
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith('w1', { max_concurrent: null });
  });

  it('a toggle saves that key alone and says Saved', async () => {
    const { el, api, f } = await setup(undefined);
    row(el, 'auto_start').querySelector<HTMLElement>('[role=switch]')!.click();
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { auto_start: false });
    expect(row(el, 'auto_start').textContent).toContain('Saved');
  });

  it('a number saves on blur as a number', async () => {
    const { el, api, f } = await setup('w1');
    const input = row(el, 'max_concurrent').querySelector<HTMLInputElement>('input')!;
    input.value = '4';
    input.dispatchEvent(new Event('input'));
    input.dispatchEvent(new Event('blur'));
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith('w1', { max_concurrent: 4 });
  });

  it('text saves after a pause, empty optional text sends null', async () => {
    const { el, api } = await setup(undefined, [], { ...EFFECTIVE, base_branch: 'main' });
    vi.useFakeTimers();
    const input = row(el, 'base_branch').querySelector<HTMLInputElement>('input')!;
    input.value = '';
    input.dispatchEvent(new Event('input'));
    expect(api.boardConfigSet).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(500);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { base_branch: null });
  });

  it('typing during save keeps newer text', async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const { el, f } = await setup(undefined, [], EFFECTIVE, async (_w, partial) => {
      await gate;
      return { effective: { ...EFFECTIVE, ...(partial as object) }, overridden: [] };
    });
    const input = row(el, 'check_command').querySelector<HTMLInputElement>('input')!;
    input.value = 'abc';
    input.dispatchEvent(new Event('input'));
    input.dispatchEvent(new Event('blur'));
    input.value = 'abcd';
    input.dispatchEvent(new Event('input'));
    release();
    await settle(f);
    expect(row(el, 'check_command').querySelector<HTMLInputElement>('input')!.value).toBe('abcd');
  });

  it('validation error under field', async () => {
    const { el, f } = await setup('w1', [], EFFECTIVE, async () => {
      throw { errors: [{ key: 'max_concurrent', message: 'must be at least 1' }] };
    });
    const input = row(el, 'max_concurrent').querySelector<HTMLInputElement>('input')!;
    input.value = '0';
    input.dispatchEvent(new Event('input'));
    input.dispatchEvent(new Event('blur'));
    await settle(f);
    const err = row(el, 'max_concurrent').querySelector('.field-error')!;
    expect(err.textContent).toContain('must be at least 1');
    expect(row(el, 'auto_start').querySelector('.field-error')).toBeNull();
  });

  it('bypass shows warning', async () => {
    const off = await setup(undefined);
    expect(off.el.textContent).not.toContain('Agents can run any command as you');
    TestBed.resetTestingModule();
    const on = await setup(undefined, [], { ...EFFECTIVE, permission_mode: 'bypass_permissions' });
    expect(on.el.textContent).toContain('Agents can run any command as you, including outside their worktree.');
  });

  it('notify_on toggles a state and sends the list', async () => {
    const { el, api, f } = await setup(undefined);
    const boxes = row(el, 'notify_on').querySelectorAll<HTMLInputElement>('input[type=checkbox]');
    expect(boxes.length).toBe(5);
    const done = [...boxes].find((b) => b.value === 'done')!;
    done.click();
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { notify_on: ['blocked', 'review', 'done'] });
  });

  it('advisor switch is off by default, saves, and shows on after the save round-trips', async () => {
    const { el, api, f } = await setup(undefined);
    const sw = () => row(el, 'advisor_enabled').querySelector<HTMLButtonElement>('button.switch')!;
    expect(sw().getAttribute('aria-checked')).toBe('false');
    sw().click();
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { advisor_enabled: true });
    expect(sw().getAttribute('aria-checked')).toBe('true');
  });

  it('Reviewer group renders, off by default, and the switch saves', async () => {
    const { el, api, f } = await setup(undefined);
    expect(el.textContent).toContain('Reviewer');
    const sw = (k: string) => row(el, k).querySelector<HTMLButtonElement>('button.switch')!;
    expect(sw('reviewer_enabled').getAttribute('aria-checked')).toBe('false');
    expect(sw('reviewer_auto_merge').getAttribute('aria-checked')).toBe('false');
    expect(row(el, 'reviewer_max_rounds').querySelector<HTMLInputElement>('input')!.value).toBe('3');
    expect(row(el, 'reviewer_max_concurrent').querySelector<HTMLInputElement>('input')!.value).toBe('1');
    expect(row(el, 'reviewer_prompt').querySelector('textarea')).toBeTruthy();
    sw('reviewer_enabled').click();
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { reviewer_enabled: true });
  });

  it('the chats can message ticket agents switch is off, says whose account, and saves', async () => {
    const key = 'chats_message_ticket_agents';
    for (const workspace of [undefined, 'w1']) {
      TestBed.resetTestingModule();
      const { el, api, f } = await setup(workspace);
      const sw = row(el, key).querySelector<HTMLButtonElement>('button.switch')!;
      expect(sw.getAttribute('aria-checked')).toBe('false');
      expect(row(el, key).textContent).toContain('use the other agent’s account');
      expect(row(el, key).textContent!.includes('Inherited')).toBe(workspace === 'w1');
      sw.click();
      await settle(f);
      expect(api.boardConfigSet).toHaveBeenCalledWith(workspace, { [key]: true });
    }
    TestBed.resetTestingModule();
    const { el } = await setup('w1', [key]);
    expect(row(el, key).querySelector('.reset')).toBeTruthy();
  });

  it('saves_planner_model', async () => {
    const { el, api, f } = await setup(undefined);
    const r = row(el, 'planner_model');
    expect(r.textContent).toContain('Planner: model');
    expect(row(el, 'planner_effort').textContent).toContain('Planner: effort');
    r.querySelector<HTMLButtonElement>('button.trigger')!.click();
    f.detectChanges();
    const opt = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]'))
      .find((o) => /Sonnet/.test(o.textContent ?? ''))!;
    opt.click();
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { planner_model: 'claude-sonnet-5-5' });
  });

  it('saves_planner_effort', async () => {
    const { el, api, f } = await setup(undefined);
    row(el, 'planner_effort').querySelector<HTMLButtonElement>('button.trigger')!.click();
    f.detectChanges();
    const opt = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]'))
      .find((o) => /High/.test(o.textContent ?? ''))!;
    opt.click();
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { planner_effort: 'high' });
  });

  it('Model select is disabled while the advisor is on', async () => {
    const trigger = (el: HTMLElement) => row(el, 'model').querySelector<HTMLButtonElement>('button.trigger')!;
    const off = await setup(undefined);
    expect(trigger(off.el).disabled).toBe(false);
    TestBed.resetTestingModule();
    const on = await setup(undefined, [], { ...EFFECTIVE, advisor_enabled: true });
    expect(trigger(on.el).disabled).toBe(true);
  });

  it.each(['advisor_planner_picks', 'advisor_escalate_on_send_back'])('%s is on by default and saves off', async (key) => {
    const { el, f, api } = await setup(undefined);
    const sw = () => row(el, key).querySelector<HTMLButtonElement>('button.switch')!;
    expect(sw().getAttribute('aria-checked')).toBe('true');
    sw().click();
    await f.whenStable();
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { [key]: false });
  });

  it('escalate when the agent asks is off by default', async () => {
    const { el } = await setup(undefined);
    expect(row(el, 'advisor_escalate_on_ask').querySelector('button.switch')!.getAttribute('aria-checked')).toBe('false');
  });

  it('advisor trigger threshold saves as a number', async () => {
    const { el, api, f } = await setup(undefined);
    const input = row(el, 'advisor_escalate_after_check_failures').querySelector<HTMLInputElement>('input')!;
    input.value = '3';
    input.dispatchEvent(new Event('input'));
    input.dispatchEvent(new Event('blur'));
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { advisor_escalate_after_check_failures: 3 });
  });

  it('prompts list their variables', async () => {
    const { el } = await setup(undefined);
    expect(el.textContent).toContain('{{allow_teams}}');
    expect(row(el, 'prompt_template').querySelector('textarea')).toBeTruthy();
  });

  it('columns edit sends all four names', async () => {
    const { el, api, f } = await setup(undefined);
    const inputs = row(el, 'columns').querySelectorAll<HTMLInputElement>('input');
    expect(inputs.length).toBe(4);
    inputs[0].value = 'Todo';
    inputs[0].dispatchEvent(new Event('input'));
    inputs[0].dispatchEvent(new Event('blur'));
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { columns: ['Todo', 'In Progress', 'Review', 'Done'] });
  });

  it('edits epic keys', async () => {
    const { el, api, f } = await setup('w1');
    expect(el.textContent).toContain('Epics');
    const num = row(el, 'epic_max_concurrent').querySelector('input') as HTMLInputElement;
    num.value = '2';
    num.dispatchEvent(new Event('input'));
    num.dispatchEvent(new Event('blur'));
    await settle(f);
    expect(api.boardConfigSet).toHaveBeenCalledWith('w1', { epic_max_concurrent: 2 });
    expect(row(el, 'epic_questions_to').textContent).toContain('Lead');
    for (const k of ['epic_max_conflict_attempts', 'epic_prompt', 'epic_ready_prompt', 'epic_conflict_prompt', 'epic_question_prompt', 'epic_integrate_prompt']) {
      expect(row(el, k)).toBeTruthy();
    }
  });

  describe('Proof', () => {
    const toggle = (el: HTMLElement) => row(el, 'proof_enabled').querySelector<HTMLButtonElement>('[role="switch"]')!;
    const dialogButton = (el: HTMLElement, label: string) =>
      [...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent!.trim() === label)!;

    it('asks before downloading a browser; Not now keeps Proof off', async () => {
      const { el, f, api } = await setup('w1', [], EFFECTIVE, undefined, undefined, [{ state: 'missing' }]);
      toggle(el).click();
      await settle(f);
      expect(el.querySelector('hmx-confirm-dialog')!.textContent).toContain('Download a browser for Proof?');
      expect(el.querySelector('hmx-confirm-dialog')!.textContent).toContain('Your own browsers aren’t used.');
      dialogButton(el, 'Not now').click();
      await settle(f);
      expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
      expect(api.boardConfigSet).not.toHaveBeenCalled();
      expect(api.proofBrowserInstall).not.toHaveBeenCalled();
      expect(toggle(el).getAttribute('aria-checked')).toBe('false');
    });

    it('Download turns Proof on and follows the download to the end', async () => {
      const { el, f, api } = await setup('w1', [], EFFECTIVE, undefined, undefined, [{ state: 'missing' }, { state: 'installing' }, { state: 'ready' }]);
      toggle(el).click();
      await settle(f);
      vi.useFakeTimers();
      dialogButton(el, 'Download').click();
      await vi.advanceTimersByTimeAsync(0);
      f.detectChanges();
      expect(api.proofBrowserInstall).toHaveBeenCalledWith('w1');
      expect(api.boardConfigSet).toHaveBeenCalledWith('w1', { proof_enabled: true });
      expect(row(el, 'proof_enabled').textContent).toContain('Downloading the browser…');
      await vi.advanceTimersByTimeAsync(3000);
      f.detectChanges();
      expect(row(el, 'proof_enabled').textContent).toContain('Browser ready');
    });

    it('turns on at once when the browser is there, and off without asking', async () => {
      const { el, f, api } = await setup(undefined);
      toggle(el).click();
      await settle(f);
      expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
      expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { proof_enabled: true });
      toggle(el).click();
      await settle(f);
      expect(api.boardConfigSet).toHaveBeenLastCalledWith(undefined, { proof_enabled: false });
    });

    it('shows a failed download with the command to run', async () => {
      const failed: BrowserStateDto = { state: 'failed', detail: 'Missing libraries.', command: 'sudo npx playwright install-deps chromium' };
      const { el } = await setup(undefined, [], { ...EFFECTIVE, proof_enabled: true }, undefined, undefined, [failed]);
      expect(row(el, 'proof_enabled').textContent).toContain('Missing libraries.');
      expect(row(el, 'proof_enabled').querySelector('code')!.textContent).toBe('sudo npx playwright install-deps chromium');
      expect(row(el, 'proof_enabled').querySelector('.copy')).not.toBeNull();
    });

    it('sizes are typed as a list; anything but numbers is refused', async () => {
      const { el, f, api } = await setup(undefined);
      const box = row(el, 'proof_sizes').querySelector('input')!;
      expect(box.value).toBe('375, 768, 1280');
      const type = async (v: string) => {
        box.value = v;
        box.dispatchEvent(new Event('input'));
        box.dispatchEvent(new Event('blur'));
        await settle(f);
      };
      await type('375, wide');
      expect(row(el, 'proof_sizes').textContent).toContain('Enter widths as numbers, like 375, 768, 1280.');
      expect(api.boardConfigSet).not.toHaveBeenCalled();
      await type('700, 1000 1440');
      expect(api.boardConfigSet).toHaveBeenCalledWith(undefined, { proof_sizes: [700, 1000, 1440] });
    });

    it('the unattended switch says when nothing proves a merge', async () => {
      const note = 'Proof is off: nobody sees the result before it merges.';
      const off = await setup(undefined, [], { ...EFFECTIVE, unattended: true });
      expect(row(off.el, 'unattended').textContent).toContain(note);
      TestBed.resetTestingModule();
      const on = await setup(undefined, [], { ...EFFECTIVE, unattended: true, proof_enabled: true });
      expect(row(on.el, 'unattended').textContent).not.toContain(note);
    });
  });

  describe('check command and Run at once by machine', () => {
    const far = signal<Record<string, unknown> | null>(null);
    const online = signal(true);
    let setRemote: ReturnType<typeof vi.fn>;
    const local: WorkspaceDto = { id: 'w1', name: 'app', path: '/a', agents: [], groups: [], isRepo: true };

    async function open(w: Partial<WorkspaceDto>, effective = EFFECTIVE) {
      setRemote = vi.fn(async () => {});
      TestBed.configureTestingModule({
        providers: [
          { provide: WorkspaceStore, useValue: { workspaces: signal([{ ...local, ...w }]), workspace: () => null, workspaceOf: () => null } },
          { provide: RemotesService, useValue: { remotes: signal([]), status: signal({}) } },
          { provide: LinkService, useValue: { online: () => online, state: () => signal(null), candidates: async () => [] } },
          { provide: SharedSettingsService, useValue: { remote: () => far, left: () => signal([]), preview: async () => [], setRemote } },
        ],
      });
      return setup('w1', [], effective);
    }
    const warnings = (el: HTMLElement) => [...row(el, 'check_command').querySelectorAll('[role="note"]')].map((n) => n.textContent!.trim());
    const here = 'No check command: tickets here merge without hmux running any checks.';
    const there = 'No check command on devbox: tickets there merge without hmux running any checks.';

    beforeEach(() => {
      far.set(null);
      online.set(true);
    });

    it('warns while a repo has no check command, until one is saved', async () => {
      const { el, f, api } = await open({});
      expect(warnings(el)).toEqual([here]);
      const input = row(el, 'check_command').querySelector('input')!;
      input.value = 'npm test';
      input.dispatchEvent(new Event('input'));
      input.dispatchEvent(new Event('blur'));
      await settle(f);
      expect(api.boardConfigSet).toHaveBeenCalledWith('w1', { check_command: 'npm test' });
      expect(warnings(el)).toEqual([]);
      expect(el.querySelectorAll('[data-key="max_concurrent"] input').length).toBe(1);
    });

    it('not for a plain folder or the home workspace', async () => {
      expect(warnings((await open({ isRepo: false })).el)).toEqual([]);
      TestBed.resetTestingModule();
      expect(warnings((await open({ isHome: true })).el)).toEqual([]);
    });

    it('warns for a remote workspace that is not linked, until a command is saved', async () => {
      const { el, f } = await open({ connectionId: 'r1' });
      expect(warnings(el)).toEqual([here]);
      const input = row(el, 'check_command').querySelector('input')!;
      input.value = 'npm test';
      input.dispatchEvent(new Event('input'));
      input.dispatchEvent(new Event('blur'));
      await settle(f);
      expect(warnings(el)).toEqual([]);
    });

    it('warns for the remote too, and shows one Run at once per machine', async () => {
      far.set({ check_command: '  ', max_concurrent: 3 });
      const { el, f } = await open({ link: { ...MOCK_LINK, remoteName: 'devbox' } });
      expect(warnings(el)).toEqual([here, there]);
      const run = row(el, 'max_concurrent');
      expect(run.textContent).toContain('Tickets running in parallel, on each machine.');
      const [mac, remote] = [...run.querySelectorAll('input')];
      expect([mac.value, remote.value]).toEqual(['2', '3']);
      remote.value = '4';
      remote.dispatchEvent(new Event('input'));
      remote.dispatchEvent(new Event('blur'));
      await settle(f);
      expect(setRemote).toHaveBeenCalledWith('w1', 'max_concurrent', 4);
      far.set({ check_command: 'make', max_concurrent: 4 });
      online.set(false);
      await settle(f);
      expect(warnings(el)).toEqual([here]);
      expect(remote.disabled).toBe(true);
    });
  });

});
