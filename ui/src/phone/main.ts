import { computed, effect, inject, signal, untracked, provideBrowserGlobalErrorListeners, provideZonelessChangeDetection } from '@angular/core';
import { bootstrapApplication } from '@angular/platform-browser';
import { invoke } from '@tauri-apps/api/core';
import { ASK_PICTURE, AskSource } from '../app/board/ask-designs.component';
import { REMOTE_LINK, RemotesService } from '../app/remotes.service';
import { applyTheme, resolveTheme, systemPrefersDark, watchSystemDark } from '../app/theme';
import { RoutingTransport } from '../app/transport-routing';
import { WsTransport } from '../app/transport-ws';
import { Alerts, AlertsInfo, shown } from './alerts';
import { NoLocal } from './no-local';
import { PhoneComponent } from './phone.component';
import { QuestionsService } from './questions.service';
import { resume } from './resume';

/** The phone has no theme of its own: it follows iOS. */
const theme = (dark: boolean) => applyTheme(resolveTheme('system', dark));
theme(systemPrefersDark());
watchSystemDark(theme);

/** The text size picked in iOS Settings, against its usual 17 px. */
function textSize(): void {
  const probe = document.createElement('span');
  probe.style.font = '-apple-system-body';
  document.body.append(probe);
  const px = parseFloat(getComputedStyle(probe).fontSize);
  probe.remove();
  const scale = navigator.userAgent.includes('iPhone') ? px / 17 : 1;
  document.documentElement.style.setProperty('--text-scale', String(Math.min(Math.max(scale, 0.9), 2)));
}
textSize();

/** The page is what the keyboard leaves of the screen. */
function fit(): void {
  document.documentElement.style.height = `${window.visualViewport?.height ?? window.innerHeight}px`;
  window.scrollTo(0, 0);
  const at = document.activeElement;
  if (at?.matches('.ph-f')) at.scrollIntoView({ block: 'nearest' });
}
fit();
window.visualViewport?.addEventListener('resize', fit);
window.visualViewport?.addEventListener('scroll', fit);

bootstrapApplication(PhoneComponent, {
  providers: [
    provideBrowserGlobalErrorListeners(),
    provideZonelessChangeDetection(),
    { provide: RoutingTransport, useFactory: () => new RoutingTransport(new NoLocal()) },
    {
      provide: ASK_PICTURE,
      useFactory: () => {
        const router = inject(RoutingTransport);
        return (from: AskSource, file: string) => router.call<string>('ticket_ask_picture', { ...from, file });
      },
    },
    {
      provide: REMOTE_LINK,
      useValue: (port: number, token: string) => new WsTransport({ url: `ws://127.0.0.1:${port}`, token, client: 'hmux-phone' }),
    },
  ],
})
  .then((app) => {
    const remotes = app.injector.get(RemotesService);
    const router = app.injector.get(RoutingTransport);
    const questions = app.injector.get(QuestionsService);
    const alerts = new Alerts({
      visible: () => document.visibilityState === 'visible',
      info: () => invoke<AlertsInfo | null>('alerts_info'),
      register: (id, info) => router.call('phone_register', { connectionId: id, ...info }),
      seen: (count) => invoke('alerts_seen', { count }),
    });
    const up = () => questions.machines().filter((m) => m.up).map((m) => m.id);
    const since = signal(Date.now());
    const count = computed(() => shown(questions.machines(), questions.waiting().length, since()));
    const upKey = computed(() => up().join(' '));
    effect(() => void (upKey(), untracked(() => alerts.connected(up()))), { injector: app.injector });
    effect(() => alerts.list(count()), { injector: app.injector });
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState !== 'visible') return;
      textSize();
      void alerts.connected(up());
      since.set(Date.now());
      void questions.refresh();
      void resume({
        ids: () => remotes.remotes().map((r) => r.id),
        ask: (id) => router.call('open_questions', { connectionId: id }),
        renew: async (id) => {
          await invoke('remote_disconnect', { id });
          await remotes.connect(id);
        },
      });
    });
  })
  .catch((err) => console.error(err));
