/** Short, quiet cues for dictation start and stop (synthesized; no audio assets). */
export interface VoiceSounds {
  start(): void;
  stop(): void;
}

let ctx: AudioContext | null = null;

/** A soft sine blip that glides from `from` to `to` Hz. */
function blip(from: number, to: number, ms = 130, peak = 0.07): void {
  try {
    ctx ??= new AudioContext();
    if (ctx.state === 'suspended') void ctx.resume();
    const t = ctx.currentTime;
    const d = ms / 1000;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = 'sine';
    osc.frequency.setValueAtTime(from, t);
    osc.frequency.exponentialRampToValueAtTime(to, t + d * 0.7);
    gain.gain.setValueAtTime(0.0001, t);
    gain.gain.exponentialRampToValueAtTime(peak, t + 0.015);
    gain.gain.exponentialRampToValueAtTime(0.0001, t + d);
    osc.connect(gain).connect(ctx.destination);
    osc.start(t);
    osc.stop(t + d + 0.02);
  } catch {
    // No audio device or autoplay blocked: dictation works without the cue.
  }
}

export const voiceSounds: VoiceSounds = {
  start: () => blip(520, 880),
  stop: () => blip(780, 440),
};
