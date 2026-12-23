// A clock for long runs: a computer that sleeps, or stands still for another reason, is no
// fault of the app.

export interface Pause {
  /** Seconds that the clock had counted before. */
  at: number;
  seconds: number;
}

const TICK = 1000;
/** Shorter ones happen when a computer is busy. */
const PAUSE = 15_000;

export class AwakeClock {
  readonly pauses: Pause[] = [];
  private last: number;
  private counted = 0;
  private timer: NodeJS.Timeout;
  private time: () => number;
  private onPause: (pause: Pause) => void;

  constructor(onPause: (pause: Pause) => void = () => {}, time = Date.now) {
    this.time = time;
    this.onPause = onPause;
    this.last = time();
    this.timer = setInterval(() => this.tick(), TICK);
    // Never the reason that a process goes on.
    this.timer.unref();
  }

  /** Public for the test. */
  tick() {
    const now = this.time();
    // A clock that was set back stands still for this moment.
    const step = Math.max(0, now - this.last);
    this.last = now;
    if (step < PAUSE) {
      this.counted += step;
      return;
    }
    const pause = { at: this.counted / 1000, seconds: step / 1000 };
    this.pauses.push(pause);
    this.onPause(pause);
  }

  /** Seconds since the start, without the pauses. */
  now(): number {
    const step = Math.max(0, this.time() - this.last);
    return (this.counted + (step < PAUSE ? step : 0)) / 1000;
  }

  end() {
    clearInterval(this.timer);
  }
}
