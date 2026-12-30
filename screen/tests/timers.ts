import { afterAll, afterEach } from "vitest";

// Real timers the screen code starts are cleared after each test, so none fires once the file's jsdom is gone.
export function clearTimersAfterEach(): void {
  const g = globalThis as any;
  const real = {
    setTimeout: g.setTimeout,
    setInterval: g.setInterval,
    clearTimeout: g.clearTimeout,
    clearInterval: g.clearInterval,
    requestAnimationFrame: g.requestAnimationFrame,
    cancelAnimationFrame: g.cancelAnimationFrame,
  };
  const timeouts = new Set<unknown>();
  const intervals = new Set<unknown>();
  const frames = new Set<unknown>();

  g.setTimeout = function (fn: unknown, ms?: number, ...args: unknown[]) {
    const id = real.setTimeout.call(
      globalThis,
      (...a: unknown[]) => {
        timeouts.delete(id);
        if (typeof fn === "function") fn(...a);
      },
      ms,
      ...args,
    );
    timeouts.add(id);
    return id;
  };
  g.setInterval = function (fn: unknown, ms?: number, ...args: unknown[]) {
    const id = real.setInterval.call(globalThis, fn, ms, ...args);
    intervals.add(id);
    return id;
  };
  g.clearTimeout = function (id: unknown) {
    timeouts.delete(id);
    return real.clearTimeout.call(globalThis, id);
  };
  g.clearInterval = function (id: unknown) {
    intervals.delete(id);
    return real.clearInterval.call(globalThis, id);
  };
  if (typeof real.requestAnimationFrame === "function") {
    g.requestAnimationFrame = function (fn: (t: number) => void) {
      const id = real.requestAnimationFrame.call(globalThis, (t: number) => {
        frames.delete(id);
        fn(t);
      });
      frames.add(id);
      return id;
    };
    g.cancelAnimationFrame = function (id: unknown) {
      frames.delete(id);
      return real.cancelAnimationFrame?.call(globalThis, id);
    };
  }

  const clearAll = () => {
    timeouts.forEach((id) => real.clearTimeout.call(globalThis, id));
    intervals.forEach((id) => real.clearInterval.call(globalThis, id));
    if (typeof real.cancelAnimationFrame === "function") frames.forEach((id) => real.cancelAnimationFrame.call(globalThis, id));
    timeouts.clear();
    intervals.clear();
    frames.clear();
  };
  afterEach(clearAll);
  afterAll(() => {
    clearAll();
    Object.assign(g, real);
  });
}
