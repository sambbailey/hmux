import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, SimChoice, SimDeviceDto, SimListDto, WorkspaceDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { SimSettingsComponent } from './sim-settings.component';

@Component({
  imports: [SimSettingsComponent],
  template: `<hmx-sim-settings [show]="show()" (showChange)="changes.push($event)" [agents]="agents()" (agentsChange)="agentChanges.push($event)" />`,
})
class Host {
  show = signal(true);
  changes: boolean[] = [];
  agents = signal(true);
  agentChanges: boolean[] = [];
}

const device = (udid: string, name: string, os = 'iOS 26.5'): SimDeviceDto => ({ udid, name, os, tablet: false, state: 'off', touch: null, bootError: null });
const ws = (id: string, over: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id, name: id, path: `/${id}`, agents: [], groups: [], ...over });
const none: SimChoice = { allowed: [], first: null, lastUsed: null };

async function setup(o: { list?: Partial<SimListDto>; workspaces?: WorkspaceDto[]; selected?: string; save?: () => Promise<void> } = {}) {
  const api = {
    listSimulators: vi.fn(async () => ({ available: true, reason: null, devices: [device('A', 'iPhone 17'), device('B', 'iPhone SE'), device('C', 'iPad')], ...o.list })),
    setSimulatorChoice: vi.fn(o.save ?? (async () => {})),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const store = TestBed.inject(WorkspaceStore);
  store.workspaces.set(o.workspaces ?? [ws('home'), ws('app', { simChoice: none }), ws('far', { connectionId: 'r1' })]);
  store.selectedWorkspaceId.set(o.selected ?? 'app');
  const f = TestBed.createComponent(Host);
  const settle = async () => {
    f.detectChanges();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  await settle();
  const el: HTMLElement = f.nativeElement;
  const choose = (label: string) => el.querySelector<HTMLElement>(`hmx-select button[aria-label="${label}"]`)!;
  const options = async (label: string) => {
    choose(label).click();
    await settle();
    return Array.from(el.querySelectorAll<HTMLElement>('hmx-select [role=option]'));
  };
  const words = (els: HTMLElement[]) => els.map((e) => e.textContent!.replace('✓', '').trim());
  const boxes = () => Array.from(el.querySelectorAll<HTMLInputElement>('input[type=checkbox]'));
  const text = () => el.textContent!.replace(/\s+/g, ' ');
  return { f, el, api, store, settle, choose, options, words, boxes, text, host: f.componentInstance };
}

describe('SimSettingsComponent', () => {
  it('the_switch_says_so_and_off_hides_the_rest', async () => {
    const { host, el, settle, text } = await setup();
    const sw = el.querySelector<HTMLElement>('[role=switch]')!;
    expect(sw.getAttribute('aria-checked')).toBe('true');
    sw.click();
    expect(host.changes).toEqual([false]);
    host.show.set(false);
    await settle();
    expect(sw.getAttribute('aria-checked')).toBe('false');
    expect(text()).not.toContain('By workspace');
    expect(el.querySelector('hmx-select')).toBeNull();
  });

  it('agents_have_a_switch_of_their_own', async () => {
    const { host, el, settle } = await setup();
    const sw = () => el.querySelector<HTMLElement>('[aria-label="Agents can use simulators"]');
    expect(sw()!.getAttribute('aria-checked')).toBe('true');
    sw()!.click();
    expect(host.agentChanges).toEqual([false]);
    expect(host.changes).toEqual([]);
    host.agents.set(false);
    await settle();
    expect(sw()!.getAttribute('aria-checked')).toBe('false');
    host.show.set(false);
    await settle();
    expect(sw()).toBeNull();
  });

  it('opens_on_the_current_workspace_and_lists_local_ones_only', async () => {
    const { choose, options, words, settle, boxes } = await setup({ workspaces: [ws('home', { simChoice: { ...none, allowed: [{ udid: 'B', name: 'iPhone SE' }] } }), ws('app'), ws('far', { connectionId: 'r1' })] });
    expect(choose('Settings for').textContent).toContain('app');
    expect(boxes().some((b) => b.checked)).toBe(false);
    const rows = await options('Settings for');
    expect(words(rows)).toEqual(['home', 'app']);
    rows[0].click();
    await settle();
    expect(boxes().map((b) => b.checked)).toEqual([false, true, false]);
  });

  it('ticking_saves_the_id_and_name_and_quick_ticks_add_up', async () => {
    const { api, boxes, settle } = await setup();
    boxes()[0].click();
    boxes()[2].click();
    await settle();
    expect(api.setSimulatorChoice.mock.calls).toEqual([
      ['app', { allowed: [{ udid: 'A', name: 'iPhone 17' }], first: null, lastUsed: null }],
      ['app', { allowed: [{ udid: 'A', name: 'iPhone 17' }, { udid: 'C', name: 'iPad' }], first: null, lastUsed: null }],
    ]);
    expect(boxes().map((b) => b.checked)).toEqual([true, false, true]);
  });

  it('opens_first_offers_the_ticked_ones_or_all_when_none_is', async () => {
    const { api, options, words, boxes, settle } = await setup();
    let rows = await options('Opens first');
    expect(words(rows)).toEqual(['Last used', 'iPhone 17', 'iPhone SE', 'iPad']);
    rows[2].click();
    await settle();
    expect(api.setSimulatorChoice).toHaveBeenLastCalledWith('app', { allowed: [], first: 'B', lastUsed: null });
    // Another one ticked alone: B may not open any more.
    boxes()[0].click();
    await settle();
    expect(api.setSimulatorChoice).toHaveBeenLastCalledWith('app', { allowed: [{ udid: 'A', name: 'iPhone 17' }], first: null, lastUsed: null });
    rows = await options('Opens first');
    expect(words(rows)).toEqual(['Last used', 'iPhone 17']);
  });

  it('unticking_the_one_that_opens_first_clears_it', async () => {
    const simChoice = { allowed: [{ udid: 'A', name: 'iPhone 17' }, { udid: 'B', name: 'iPhone SE' }], first: 'A', lastUsed: 'B' };
    const { api, boxes, choose, settle } = await setup({ workspaces: [ws('app', { simChoice })] });
    expect(choose('Opens first').textContent).toContain('iPhone 17');
    boxes()[0].click();
    await settle();
    expect(api.setSimulatorChoice).toHaveBeenCalledWith('app', { allowed: [{ udid: 'B', name: 'iPhone SE' }], first: null, lastUsed: 'B' });
    expect(choose('Opens first').textContent).toContain('Last used');
  });

  it('a_deleted_one_says_so_and_can_be_removed', async () => {
    const simChoice = { allowed: [{ udid: 'A', name: 'iPhone 17' }, { udid: 'gone', name: 'iPhone 11' }], first: 'gone', lastUsed: null };
    const { api, el, text, settle, choose } = await setup({ workspaces: [ws('app', { simChoice })] });
    expect(text()).toContain('iPhone 11 not installed');
    expect(choose('Opens first').textContent).toContain('Last used');
    el.querySelector<HTMLElement>('button[aria-label="Remove iPhone 11"]')!.click();
    await settle();
    expect(api.setSimulatorChoice).toHaveBeenCalledWith('app', { allowed: [{ udid: 'A', name: 'iPhone 17' }], first: null, lastUsed: null });
    expect(text()).not.toContain('iPhone 11');
  });

  it('same_named_ones_tell_their_versions', async () => {
    const { options, words } = await setup({ list: { devices: [device('A', 'iPhone 17'), device('B', 'iPhone 17', 'iOS 18.6'), device('C', 'iPad')] } });
    expect(words(await options('Opens first'))).toEqual(['Last used', 'iPhone 17 (iOS 26.5)', 'iPhone 17 (iOS 18.6)', 'iPad']);
  });

  it('a_change_that_could_not_be_saved_goes_back_and_says_why', async () => {
    const { boxes, settle, el } = await setup({ save: async () => Promise.reject('disk full') });
    boxes()[0].click();
    await settle();
    expect(boxes()[0].checked).toBe(false);
    expect(el.querySelector('[role=alert]')!.textContent).toContain('disk full');
  });

  it('without_xcode_it_says_why', async () => {
    const { text, el } = await setup({ list: { available: false, reason: 'Xcode is not installed', devices: [] } });
    expect(text()).toContain('Xcode is not installed');
    expect(el.querySelector('hmx-select')).toBeNull();
  });

  it('in_a_remote_workspace_it_says_they_are_for_this_mac', async () => {
    const { text, choose } = await setup({ selected: 'far' });
    expect(text()).toContain("Simulators run on this Mac, so they can't be used in a workspace on a remote");
    expect(choose('Settings for').textContent).toContain('home');
  });
});
