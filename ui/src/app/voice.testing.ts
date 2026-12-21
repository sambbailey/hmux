import { VoiceEvent } from './voice';
import { VoiceApi, VoiceService } from './voice.service';

/** A scripted engine for specs: records calls, lets the test push events. */
export class FakeVoiceApi implements VoiceApi {
  calls: string[] = [];
  cb: ((e: VoiceEvent) => void) | null = null;
  constructor(public supported = true) {}
  async voiceStatus() {
    return { supported: this.supported };
  }
  async voiceStart() {
    this.calls.push('start');
  }
  async voiceStop() {
    this.calls.push('stop');
  }
  async voiceCancel() {
    this.calls.push('cancel');
  }
  async onVoiceEvent(cb: (e: VoiceEvent) => void) {
    this.cb = cb;
    return () => (this.cb = null);
  }
  writes: [string, string][] = [];
  async writePane(id: string, data: string) {
    this.writes.push([id, data]);
  }
  emit(e: VoiceEvent) {
    this.cb?.(e);
  }
}

export async function fakeVoice(supported = true): Promise<{ api: FakeVoiceApi; voice: VoiceService; win: EventTarget }> {
  const api = new FakeVoiceApi(supported);
  const win = new EventTarget();
  const voice = new VoiceService(api, win);
  await voice.ready;
  return { api, voice, win };
}
