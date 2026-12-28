import { SimEvent } from './sim-wire';

export interface Point {
  x: number;
  y: number;
}

const MOVE_MS = 16;
/** The wheel has stopped. */
const WHEEL_MS = 80;
/** Less than this, in px, is no scroll yet: a finger that hardly moves is a tap. */
const WHEEL_MIN = 4;
/** Of the screen's height: how far iOS lets a finger go before it scrolls. */
const SLOP = 0.014;

/** Where a point of the shown picture (0 to 1), turned clockwise by `orientation`, is on the upright device. */
export function unturned(p: Point, orientation: number): Point {
  switch (orientation) {
    case 90: return { x: p.y, y: 1 - p.x };
    case 180: return { x: 1 - p.x, y: 1 - p.y };
    case 270: return { x: 1 - p.y, y: p.x };
    default: return p;
  }
}

/** One finger, moved by the mouse or by the wheel. Points are 0 to 1 of the picture as shown. */
export class SimTouch {
  /** Where the finger is; null while it is lifted. */
  private at: Point | null = null;
  private sentAt = 0;
  private late: ReturnType<typeof setTimeout> | null = null;
  private wheel: { timer: ReturnType<typeof setTimeout> | null; dx: number; dy: number; dragging: boolean } = { timer: null, dx: 0, dy: 0, dragging: false };

  constructor(private readonly send: (phase: 'down' | 'move' | 'up', p: Point) => void, private readonly letgo: (e: SimEvent) => void) {}

  get held(): boolean {
    return this.at !== null && !this.wheel.dragging;
  }

  down(p: Point): void {
    this.endWheel();
    this.at = p;
    this.sentAt = performance.now();
    this.send('down', p);
  }

  /** At most one is sent every 16 ms, and always the last. */
  move(p: Point): void {
    if (!this.at) return;
    this.at = p;
    if (this.late) return;
    const wait = this.sentAt + MOVE_MS - performance.now();
    if (wait <= 0) this.sendMove();
    else this.late = setTimeout(() => this.sendMove(), wait);
  }

  up(p: Point): void {
    if (!this.at) return;
    this.at = p;
    if (this.late) this.sendMove();
    this.at = null;
    this.send('up', p);
  }

  /** The mouse or the keyboard went elsewhere: lift the finger and every key. */
  letGo(): void {
    if (this.late) this.sendMove();
    this.at = null;
    if (this.wheel.timer) clearTimeout(this.wheel.timer);
    this.wheel = { timer: null, dx: 0, dy: 0, dragging: false };
    this.letgo({ t: 'letgo' });
  }

  /** `dx`, `dy` in px of a picture `w` by `h`. */
  scroll(p: Point, dx: number, dy: number, w: number, h: number): void {
    if (this.held || !w || !h) return;
    const s = this.wheel;
    if (s.timer) clearTimeout(s.timer);
    s.timer = setTimeout(() => this.endWheel(), WHEEL_MS);
    s.dx += dx;
    s.dy += dy;
    if (!s.dragging) {
      if (Math.hypot(s.dx, s.dy) < WHEEL_MIN) return;
      // Clear of the edges, where iOS has gestures of its own.
      const inner = (n: number) => Math.min(0.95, Math.max(0.05, n));
      this.down({ x: inner(p.x), y: inner(p.y) });
      this.wheel = { ...s, dragging: true, timer: setTimeout(() => this.endWheel(), WHEEL_MS) };
      clearTimeout(s.timer);
    }
    const n = this.wheel;
    const first = n === s ? 0 : SLOP * h;
    const far = Math.hypot(n.dx, n.dy) || 1;
    const to = { x: this.at!.x - (n.dx + (n.dx / far) * first) / w, y: this.at!.y - (n.dy + (n.dy / far) * first) / h };
    n.dx = n.dy = 0;
    this.move(to);
    // The finger reached the edge: the next turn of the wheel starts anew.
    if (to.x <= 0.02 || to.x >= 0.98 || to.y <= 0.02 || to.y >= 0.98) this.endWheel();
  }

  private endWheel(): void {
    const { timer, dragging } = this.wheel;
    if (timer) clearTimeout(timer);
    this.wheel = { timer: null, dx: 0, dy: 0, dragging: false };
    if (dragging && this.at) this.up(this.at);
  }

  private sendMove(): void {
    if (this.late) clearTimeout(this.late);
    this.late = null;
    if (!this.at) return;
    this.sentAt = performance.now();
    this.send('move', this.at);
  }
}
