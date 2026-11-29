import { Injectable } from '@angular/core';
import { CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu } from '@tauri-apps/api/menu';
import { ask } from '@tauri-apps/plugin-dialog';
import { AgentDto, AgentKind } from './api.service';
import { BUSY_HINT, MENU_MODEL_COUNT, MODELS, ModelChoice, canSwitchModel, chosenValue, showsModel } from './model';

export type AgentMenuAction = 'rename' | 'restart' | 'stop' | 'remove';

export interface AgentMenuEntry {
  action: AgentMenuAction;
  text: string;
  enabled: boolean;
}

/** Menu layout for an agent row; `null` is a separator. */
export function agentMenuEntries(agent: AgentDto): (AgentMenuEntry | null)[] {
  return [
    { action: 'rename', text: 'Rename…', enabled: true },
    { action: 'restart', text: 'Restart', enabled: true },
    { action: 'stop', text: 'Stop', enabled: agent.status !== 'stopped' },
    null,
    { action: 'remove', text: 'Remove Agent', enabled: true },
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
  return MODELS.slice(0, MENU_MODEL_COUNT).map((choice) => ({ choice, enabled, checked: choice.value === current }));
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

/** The + menu's entries (the accelerators are handled by the app's keydown). */
export const NEW_AGENT_ENTRIES: { kind: AgentKind; text: string; accelerator: string }[] = [
  { kind: 'claude', text: 'Claude Code', accelerator: 'CmdOrCtrl+T' },
  { kind: 'shell', text: 'Terminal', accelerator: 'CmdOrCtrl+Shift+T' },
];

export function removeAgentMessage(agent: AgentDto): string {
  return agent.kind === 'shell'
    ? `Remove ${agent.name}? Its shell will be closed.`
    : `Remove ${agent.name}? Its Claude session will be stopped.`;
}

/** Native context menu and confirm dialog for agent tabs. */
@Injectable({ providedIn: 'root' })
export class AgentMenuService {
  /**
   * Pop up the native menu for `agent` at the cursor; `onAction` gets the
   * choice. With `onModel`, a Claude tab also gets a Model ▸ submenu.
   */
  async show(
    agent: AgentDto,
    onAction: (a: AgentMenuAction) => void,
    onModel?: (c: ModelChoice) => void,
  ): Promise<void> {
    const items: AnyItem[] = await Promise.all(
      agentMenuEntries(agent).map((e) =>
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
    await popup(items, subItems);
  }

  /** The + menu: pick what kind of agent to start. */
  async showNew(onPick: (kind: AgentKind) => void): Promise<void> {
    const items = await Promise.all(
      NEW_AGENT_ENTRIES.map((e) =>
        MenuItem.new({ id: `new-${e.kind}`, text: e.text, accelerator: e.accelerator, action: () => onPick(e.kind) }),
      ),
    );
    await popup(items);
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
