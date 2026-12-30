import "./welcome.css";
import { h } from "../ui";

const SHOWN = "phone.welcome";

/** What tools/welcome-wasm gives. */
interface Slide {
  memory: WebAssembly.Memory;
  start(still: number): void;
  size(w: number, h: number, scale: number): number;
  pointer(x: number, y: number, on: number): void;
  press(): void;
  frame(dt: number): number;
}
const WAITING = 1;
const LEAVING = 2;
const DONE = 3;

const NO_FRAME_MS = 2000;
const LONGEST_MS = 12_000;
/** On its own it takes half as long again as it was drawn to; after a tap it is twice as fast. */
const PACE = 1 / 1.5;
const TAPPED_PACE = 2;
const STILL_MS = 1200;
const SLOW_MS = 30;
const SLOW_FRAMES = 5;
const MOST_PX = 4096;

function firstTime(): boolean {
  try {
    if (sessionStorage.getItem(SHOWN)) return false;
    sessionStorage.setItem(SHOWN, "1");
    return true;
  } catch {
    return false;
  }
}

/** The welcome slide over the page, once each time the app is opened. */
export function welcome(app: HTMLElement): void {
  if (!firstTime() || typeof WebAssembly === "undefined") return;
  const canvas = h("canvas", { class: "ph-welcome", "aria-hidden": "true" }) as HTMLCanvasElement;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const still = window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches ?? false;
  const over = new AbortController();
  let slide: Slide | null = null;
  let picture: ImageData | null = null;
  let at = 0;
  let wide = -1;
  let high = -1;
  let scale = Math.min(window.devicePixelRatio || 1, 2);
  let next = 0;
  let alarm = 0;
  let last = 0;
  let seen = 0;
  let slow = 0;
  let tapped = false;

  const end = () => {
    if (over.signal.aborted) return;
    over.abort();
    cancelAnimationFrame(next);
    clearTimeout(alarm);
    canvas.remove();
    app.removeAttribute("inert");
    slide = picture = null;
  };
  const orEnd = (f: () => void) => {
    try {
      f();
    } catch {
      end();
    }
  };

  const fit = (s: Slide) => {
    [wide, high] = [canvas.clientWidth, canvas.clientHeight];
    const k = Math.min(scale, MOST_PX / Math.max(wide, high, 1));
    canvas.width = Math.max(1, Math.round(wide * k));
    canvas.height = Math.max(1, Math.round(high * k));
    at = s.size(canvas.width, canvas.height, k);
    picture = null;
  };

  // The slide's memory is a new buffer each time it grows, and the old one is empty.
  const paint = (s: Slide) => {
    if (picture?.data.buffer !== s.memory.buffer)
      picture = new ImageData(new Uint8ClampedArray(s.memory.buffer, at, canvas.width * canvas.height * 4), canvas.width, canvas.height);
    ctx.putImageData(picture, 0, 0);
    canvas.dataset.drawn = "";
  };

  const draw = (s: Slide, now: number) => {
    const passed = last ? now - last : 0;
    last = now;
    seen += passed;
    if (seen > LONGEST_MS) return end();
    const began = performance.now();
    if (canvas.clientWidth !== wide || canvas.clientHeight !== high) fit(s);
    const dt = Math.min(passed, 100) / 1000;
    const phase = s.frame(dt * (tapped ? TAPPED_PACE : PACE));
    if (phase === DONE) return end();
    paint(s);
    quiet();
    slow = performance.now() - began > SLOW_MS ? slow + 1 : Math.max(0, slow - 1);
    if (slow >= SLOW_FRAMES && scale > 1) {
      scale = scale > 1.5 ? 1.5 : 1;
      slow = 0;
      wide = -1;
    }
    if (phase === WAITING && (!still || tapped || seen >= STILL_MS)) s.press();
    if (phase === LEAVING) app.removeAttribute("inert");
    run();
  };

  const quiet = () => {
    clearTimeout(alarm);
    alarm = 0;
  };

  // Nothing is drawn or timed while the app is out of sight.
  const run = () => {
    cancelAnimationFrame(next);
    if (over.signal.aborted) return;
    if (document.hidden) return quiet();
    alarm ||= window.setTimeout(end, NO_FRAME_MS);
    const s = slide;
    if (s) next = requestAnimationFrame((now) => orEnd(() => draw(s, now)));
  };

  const open = () => {
    if (!slide) return end();
    tapped = true;
    slide.press();
  };
  const point = (e: PointerEvent, on: number) => {
    const box = canvas.getBoundingClientRect();
    const k = canvas.width / (box.width || 1);
    slide?.pointer((e.clientX - box.left) * k, (e.clientY - box.top) * k, on);
  };

  const on = { signal: over.signal };
  for (const type of ["pointerdown", "pointermove"] as const) canvas.addEventListener(type, (e) => orEnd(() => point(e, 1)), on);
  // A finger leaves as it lifts: the slide then opens from where it was.
  canvas.addEventListener("pointerleave", (e) => e.pointerType === "mouse" && orEnd(() => point(e, 0)), on);
  canvas.addEventListener("pointerup", () => orEnd(open), on);
  // No click is made from a touch here, so none can land on the page as the slide goes.
  canvas.addEventListener("touchstart", (e) => e.preventDefault(), { ...on, passive: false });
  // The page's shortcuts listen on the window, which inert does not stop.
  window.addEventListener(
    "keydown",
    (e) => {
      e.stopImmediatePropagation();
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      e.preventDefault();
      if (!e.repeat) orEnd(open);
    },
    { ...on, capture: true },
  );
  document.addEventListener(
    "visibilitychange",
    () => {
      last = 0;
      run();
    },
    on,
  );

  app.setAttribute("inert", "");
  document.body.append(canvas);
  run();
  load(over.signal)
    .then((s) => {
      if (over.signal.aborted) return;
      s.start(still ? 1 : 0);
      slide = s;
      run();
    })
    .catch(end);
}

async function load(signal: AbortSignal): Promise<Slide> {
  const r = await fetch("/welcome.wasm", { signal });
  if (!r.ok) throw new Error(`welcome.wasm: ${r.status}`);
  const { instance } = await WebAssembly.instantiate(await r.arrayBuffer(), {});
  return instance.exports as unknown as Slide;
}
