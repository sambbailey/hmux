import { Injectable } from '@angular/core';
import { Menu, MenuItem, PredefinedMenuItem } from '@tauri-apps/api/menu';
import { ask } from '@tauri-apps/plugin-dialog';
import { AgentDto, AgentKind } from './api.service';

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

/**
 * Pop up `items` at the cursor. Each Menu/MenuItem is a Rust-side resource:
 * close them all once the popup is done, or they accumulate for the life of
 * the app. On macOS popup() resolves after the choice, so the action has
 * already run.
 */
async function popup(items: (MenuItem | PredefinedMenuItem)[]): Promise<void> {
  const resources: { close(): Promise<void> }[] = [...items];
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
  /** Pop up the native menu for `agent` at the cursor; `onAction` gets the choice. */
  async show(agent: AgentDto, onAction: (a: AgentMenuAction) => void): Promise<void> {
    const items = await Promise.all(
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
    await popup(items);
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
