import { Injectable } from '@angular/core';
import { CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu } from '@tauri-apps/api/menu';
import { ask } from '@tauri-apps/plugin-dialog';
import { AgentDto } from './api.service';
import { Job, JOBS, jobOf } from './mate/job';
import { BUSY_HINT, MENU_MODEL_COUNT, MODELS, ModelChoice, canSwitchModel, chosenValue, showsModel } from './model';

export type AgentMenuAction = 'rename' | 'restart' | 'stop' | 'remove' | 'close-left' | 'close-right' | 'close-others' | 'close-agents';

/** Which "close" entries have tabs to close; absent = the menu has none (a single-tab menu without a strip). */
export type CloseAvail = { left: boolean; right: boolean; others: boolean; agents?: boolean };

export interface AgentMenuEntry {
  action: AgentMenuAction;
  text: string;
  enabled: boolean;
}

/** Menu layout for an agent row; `null` is a separator. */
export function agentMenuEntries(agent: AgentDto, close?: CloseAvail): (AgentMenuEntry | null)[] {
  return [
    { action: 'rename', text: 'Rename…', enabled: true },
    { action: 'restart', text: 'Restart', enabled: true },
    { action: 'stop', text: 'Stop', enabled: agent.status !== 'stopped' },
    null,
    { action: 'remove', text: 'Remove Agent', enabled: true },
    ...(close
      ? [
          null,
          { action: 'close-left' as const, text: 'Remove Tabs to the Left', enabled: close.left },
          { action: 'close-right' as const, text: 'Remove Tabs to the Right', enabled: close.right },
          { action: 'close-others' as const, text: 'Remove Other Tabs', enabled: close.others },
          { action: 'close-agents' as const, text: 'Remove All Agents', enabled: close.agents ?? true },
        ]
      : []),
  ];
}

/** Menu for several marked tabs: remove them, or everything else. */
export function markedMenuEntries(count: number, othersAvail: boolean): AgentMenuEntry[] {
  return [
    { action: 'remove', text: `Remove ${count} Tabs`, enabled: true },
    { action: 'close-others', text: 'Remove Other Tabs', enabled: othersAvail },
  ];
}

export interface ModelMenuEntry {
  choice: ModelChoice;
  enabled: boolean;
  checked: boolean;
}

/**
 * The Model ▸ submenu for a Claude tab (null for a plain Terminal): the
 * first {@link MENU_MODEL_COUNT} of the picker's {@link MODELS}, disabled
 * unless the agent is idle or done. The check is on the agent's choice
 * (Default unless it picked a model).
 */
export function modelMenuEntries(agent: AgentDto): ModelMenuEntry[] | null {
  if (!showsModel(agent)) return null;
  const enabled = canSwitchModel(agent);
  const current = chosenValue(agent);
  return MODELS().slice(0, MENU_MODEL_COUNT).map((choice) => ({ choice, enabled, checked: choice.value === current }));
}

/** The Character ▸ submenu of a teammate (null for anyone else), its job checked. */
export function jobMenuEntries(agent: AgentDto): { job: Job; label: string; checked: boolean }[] | null {
  if (!agent.teammate) return null;
  const current = jobOf(agent);
  return JOBS.map((j) => ({ ...j, checked: j.job === current }));
}

type AnyItem = MenuItem | PredefinedMenuItem | CheckMenuItem | Submenu;

/**
 * Pop up `items` at the cursor. Each Menu/MenuItem is a Rust-side resource:
 * close them all once the popup is done, or they accumulate for the life of
 * the app. On macOS popup() resolves after the choice, so the action has
 * already run.
 */
async function popup(items: AnyItem[], extra: { close(): Promise<void> }[] = []): Promise<void> {
  const resources: { close(): Promise<void> }[] = [...items, ...extra];
  try {
    const menu = await Menu.new({ items });
    resources.push(menu);
    await menu.popup();
  } finally {
    await Promise.all(resources.map((r) => r.close().catch(() => {})));
  }
}

export function removeAgentMessage(agent: AgentDto): string {
  return agent.kind === 'shell'
    ? `Remove ${agent.name}? Its shell will be closed.`
    : `Remove ${agent.name}? Its Claude session will be stopped.`;
}

/** Native context menus and confirm dialogs for tabs. */
@Injectable({ providedIn: 'root' })
export class AgentMenuService {
  /**
   * Pop up the native menu for `agent` at the cursor; `onAction` gets the
   * choice. With `onModel`, a Claude tab also gets a Model ▸ submenu; with
   * `onJob`, a teammate gets Character ▸; with `onLook`, that also has New Character.
   */
  async show(
    agent: AgentDto,
    onAction: (a: AgentMenuAction) => void,
    onModel?: (c: ModelChoice) => void,
    close?: CloseAvail,
    onJob?: (j: Job) => void,
    onLook?: () => void,
  ): Promise<void> {
    const items: AnyItem[] = await Promise.all(
      agentMenuEntries(agent, close).map((e) =>
        e === null
          ? PredefinedMenuItem.new({ item: 'Separator' })
          : MenuItem.new({
              id: e.action,
              text: e.text,
              enabled: e.enabled,
              action: () => onAction(e.action),
            }),
      ),
    );
    const models = onModel ? modelMenuEntries(agent) : null;
    const subItems: AnyItem[] = [];
    if (models && onModel) {
      subItems.push(
        ...(await Promise.all(
          models.map((m) =>
            CheckMenuItem.new({
              id: `model-${m.choice.value}`,
              text: m.choice.note ? `${m.choice.label} (${m.choice.note})` : m.choice.label,
              enabled: m.enabled,
              checked: m.checked,
              action: () => onModel(m.choice),
            }),
          ),
        )),
      );
      if (!models[0]?.enabled) {
        subItems.push(await PredefinedMenuItem.new({ item: 'Separator' }));
        subItems.push(await MenuItem.new({ id: 'model-busy', text: BUSY_HINT, enabled: false }));
      }
      const sub = await Submenu.new({ id: 'model', text: 'Model', items: subItems });
      // After Rename… and Restart, before Stop.
      items.splice(2, 0, sub);
    }
    const jobs = onJob ? jobMenuEntries(agent) : null;
    const jobItems: AnyItem[] = [];
    if (jobs && onJob) {
      jobItems.push(
        ...(await Promise.all(
          jobs.map((j) => CheckMenuItem.new({ id: `job-${j.job}`, text: j.label, enabled: true, checked: j.checked, action: () => onJob(j.job) })),
        )),
      );
      if (onLook) {
        jobItems.push(await PredefinedMenuItem.new({ item: 'Separator' }));
        jobItems.push(await MenuItem.new({ id: 'new-look', text: 'New Character', enabled: true, action: () => onLook() }));
      }
      // Beside Model, after it.
      items.splice(models ? 3 : 2, 0, await Submenu.new({ id: 'character', text: 'Character', items: jobItems }));
    }
    await popup(items, [...subItems, ...jobItems]);
  }

  /** Pop up the menu for several marked tabs at the cursor. */
  async showMarked(count: number, othersAvail: boolean, onAction: (a: AgentMenuAction) => void): Promise<void> {
    const items = await Promise.all(
      markedMenuEntries(count, othersAvail).map((e) =>
        MenuItem.new({ id: e.action, text: e.text, enabled: e.enabled, action: () => onAction(e.action) }),
      ),
    );
    await popup(items);
  }

  /** A simulator tab's menu. Closing the tab leaves the device running. */
  async showSim(canShutDown: boolean, onAction: (a: 'close' | 'shutdown') => void): Promise<void> {
    const items = await Promise.all([
      MenuItem.new({ id: 'close', text: 'Close Tab', enabled: true, action: () => onAction('close') }),
      MenuItem.new({ id: 'shutdown', text: 'Shut Down', enabled: canShutDown, action: () => onAction('shutdown') }),
    ]);
    await popup(items);
  }

  /** One native warning for removing several tabs at once. */
  confirmRemoveMany(agents: AgentDto[]): Promise<boolean> {
    if (agents.length === 1) return this.confirmRemove(agents[0]);
    return ask(`Remove ${agents.length} tabs? Their shells and Claude sessions will be stopped.`, {
      title: 'Remove Agents',
      kind: 'warning',
      okLabel: 'Remove',
      cancelLabel: 'Cancel',
    });
  }

  /** Native warning dialog; true when the user confirms removal. */
  confirmRemove(agent: AgentDto): Promise<boolean> {
    return ask(removeAgentMessage(agent), {
      title: 'Remove Agent',
      kind: 'warning',
      okLabel: 'Remove',
      cancelLabel: 'Cancel',
    });
  }
}
