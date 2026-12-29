import { SimTouchDto, SimUser } from '../api.service';
import { SimHandle } from '../transport';
import { SimMsg } from './sim-wire';

/** Both holders, to look at: an agent on the phone, and the iPad taken over from another. */
export const MOCK_SIM_USERS: Record<string, SimUser> = {
  'MOCK-17': { by: 'agent', agentId: 'c1', name: 'Fix login' },
  'MOCK-PAD': { by: 'owner', agentId: 'c2', name: 'Write tests' },
};

/** The agent's taps and, every third time, a swipe, for as long as `held`. */
export function mockTouches(held: () => boolean, cb: (t: SimTouchDto) => void): () => void {
  let n = 0;
  const timer = setInterval(() => {
    if (!held()) return;
    const swipe = ++n % 3 === 0;
    cb({ udid: 'MOCK-17', from: { x: 0.5, y: swipe ? 0.7 : 0.42 }, to: swipe ? { x: 0.5, y: 0.3 } : null });
  }, 1500);
  return () => clearInterval(timer);
}

/** A made-up app on a made-up phone, for the browser mock: it scrolls, turns and shows where it is touched. */
export function mockSim(tablet: boolean, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle {
  const [w, h] = tablet ? [820, 1180] : [402, 874];
  const canvas = document.createElement('canvas');
  const g = canvas.getContext('2d')!;
  let orientation = 0;
  let scrolled = 0;
  let typed = '';
  let finger: { x: number; y: number } | null = null;
  let encoder: VideoEncoder | null = null;
  let queued = false;

  const draw = () => {
    const across = orientation % 180 !== 0;
    const [sw, sh] = across ? [h, w] : [w, h];
    g.setTransform(canvas.width / w, 0, 0, canvas.height / h, 0, 0);
    g.fillStyle = '#f2f2f7'; // theme-ok: the app on the phone, not hmux
    g.fillRect(0, 0, w, h);
    g.save();
    // The device draws its app so that it is upright once the picture is turned.
    g.translate(w / 2, h / 2);
    g.rotate((-orientation * Math.PI) / 180);
    g.translate(-sw / 2, -sh / 2);
    for (let i = 0; i < 30; i++) {
      g.fillStyle = '#ffffff'; // theme-ok
      g.fillRect(16, 130 + i * 74 + scrolled, sw - 32, 62);
      g.fillStyle = '#111111'; // theme-ok
      g.font = '600 17px sans-serif';
      g.fillText(`Task ${i + 1}`, 32, 166 + i * 74 + scrolled);
    }
    g.fillStyle = '#f2f2f7'; // theme-ok
    g.fillRect(0, 0, sw, 118);
    g.fillStyle = '#111111'; // theme-ok
    g.font = '700 32px sans-serif';
    g.fillText(typed || 'Today', 20, 104);
    g.font = '600 16px sans-serif';
    g.fillText('9:41', 48, 38);
    g.restore();
    if (finger) {
      g.fillStyle = 'rgba(0, 0, 0, 0.3)'; // theme-ok
      g.beginPath();
      g.arc(finger.x * w, finger.y * h, 22, 0, 7);
      g.fill();
    }
  };
  const picture = (keyFrame: boolean) => {
    if (!encoder) return;
    draw();
    const f = new VideoFrame(canvas, { timestamp: performance.now() * 1000 });
    encoder.encode(f, { keyFrame });
    f.close();
  };
  const soon = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      picture(false);
    });
  };
  const start = (height: number) => {
    encoder?.close();
    canvas.height = Math.round(height / 2) * 2;
    canvas.width = Math.round((height * w) / h / 2) * 2;
    onMsg({ kind: 'info', name: '', os: '26.5', width: canvas.width, height: canvas.height, codec: 'vp8', description: new Uint8Array(), orientation, input: true });
    encoder = new VideoEncoder({
      output: (c) => {
        const data = new Uint8Array(c.byteLength);
        c.copyTo(data);
        onMsg({ kind: 'frame', key: c.type === 'key', timeUs: c.timestamp, data });
      },
      error: (e) => onMsg({ kind: 'error', code: 'ended', message: e.message }),
    });
    encoder.configure({ codec: 'vp8', width: canvas.width, height: canvas.height, latencyMode: 'realtime' });
    picture(true);
  };
  const first = setTimeout(() => start(maxHeight), 200);
  return {
    input: (e) => {
      if (e.t === 'touch') {
        if (e.phase === 'move' && finger) {
          const turn = (orientation * Math.PI) / 180;
          scrolled = Math.min(0, scrolled + (e.x - finger.x) * w * Math.sin(turn) + (e.y - finger.y) * h * Math.cos(turn));
        }
        finger = e.phase === 'up' ? null : { x: e.x, y: e.y };
      } else if (e.t === 'letgo') finger = null;
      else if (e.t === 'text' || e.t === 'paste') typed += e.s;
      else if (e.t === 'key' && e.down && e.usage === 42) typed = typed.slice(0, -1);
      else if (e.t === 'home') [typed, scrolled] = ['', 0];
      else if (e.t === 'rotate') {
        orientation = (orientation + 270) % 360;
        return start(canvas.height);
      } else if (e.t === 'keyframe') return picture(true);
      soon();
    },
    size: (height) => start(height),
    close: () => {
      clearTimeout(first);
      encoder?.close();
      encoder = null;
    },
  };
}
