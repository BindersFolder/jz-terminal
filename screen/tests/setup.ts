import { afterAll } from "vitest";

/** A page's timers would outlive its test file, and find its document gone: they stop when the file ends. */
const started = new Set<ReturnType<typeof setTimeout>>();
const real = { setInterval: globalThis.setInterval, setTimeout: globalThis.setTimeout };
for (const name of ["setInterval", "setTimeout"] as const) {
  const start = (...args: Parameters<typeof setTimeout>) => {
    const timer = real[name](...args);
    started.add(timer);
    return timer;
  };
  Object.assign(globalThis, { [name]: Object.assign(start, real[name]) });
}
afterAll(() => started.forEach((timer) => clearTimeout(timer)));
