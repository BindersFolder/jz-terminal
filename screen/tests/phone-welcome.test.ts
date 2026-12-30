import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { phoneHead, phoneHeadOff } from "../src/phone/install";
import { welcome } from "../src/phone/welcome";

const root = (globalThis as any).process.cwd();
const fs = await import(/* @vite-ignore */ "node:" + "fs");
const realInstantiate = WebAssembly.instantiate;

/** A slide of the same shape as the real one: an intro of `intro` seconds, then a leave of one. */
class Fake {
  memory = { buffer: new ArrayBuffer(8) };
  calls: string[] = [];
  dts: number[] = [];
  still = 0;
  t = 0;
  left = -1;
  intro = 4;
  slow = 0;
  boom = "";
  start = (still: number) => {
    this.still = still;
    this.calls.push(`start ${still}`);
  };
  size = (w: number, h: number, k: number) => {
    this.calls.push(`size ${w}x${h}@${k}`);
    this.grow(w * h * 4);
    return 16;
  };
  grow(n: number) {
    const old = this.memory.buffer;
    this.memory.buffer = new ArrayBuffer(16 + n);
    structuredClone(old, { transfer: [old] });
  }
  pointer = (x: number, y: number, on: number) => void this.calls.push(`pointer ${x},${y},${on}`);
  press = () => {
    if (this.boom === "press") throw new Error("trap");
    this.calls.push("press");
    if (this.left >= 0) return;
    if (this.still || this.t >= this.intro) this.left = 0;
    else this.t = this.intro;
  };
  frame = (dt: number) => {
    if (this.boom === "frame") throw new Error("trap");
    this.dts.push(dt);
    clock += this.slow;
    if (this.left >= 0) this.left += dt;
    else this.t += dt;
    if (this.left >= 1) return 3;
    if (this.left >= 0) return 2;
    return this.still || this.t >= this.intro ? 1 : 0;
  };
}

let slide: Fake;
let clock = 0;
let frames = new Map<number, FrameRequestCallback>();
let ids = 0;
let box = { w: 393, h: 852 };
let hidden = false;
let less = false;
let app: HTMLElement;
let painted: { w: number; h: number; data: Uint8ClampedArray }[] = [];
let context: unknown;

const cover = () => document.querySelector("canvas.ph-welcome") as HTMLCanvasElement | null;
const settle = async () => {
  for (let i = 0; i < 8; i++) await Promise.resolve();
};
/** One turn of the screen, `ms` after the last. */
const turn = (ms = 16) => {
  clock += ms;
  if (vi.isFakeTimers()) vi.advanceTimersByTime(ms);
  const now = [...frames.values()];
  frames.clear();
  now.forEach((f) => f(clock));
};
const turns = (seconds: number) => {
  for (let i = 0; i < seconds * 50; i++) turn(20);
};
const show = (v: boolean) => {
  hidden = !v;
  document.dispatchEvent(new Event("visibilitychange"));
};
const touch = (type: string, x = 10, y = 20, pointerType = "touch") =>
  cover()!.dispatchEvent(Object.assign(new MouseEvent(type, { clientX: x, clientY: y, bubbles: true, cancelable: true }), { pointerType }));
/** Timers still set, but for jsdom's own at no delay for each thing stored. */
const timers = () => {
  vi.advanceTimersByTime(0);
  return vi.getTimerCount();
};
const gone = () => {
  expect(cover()).toBeNull();
  expect(app.hasAttribute("inert")).toBe(false);
  expect(frames.size).toBe(0);
  expect(timers()).toBe(0);
};

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  slide = new Fake();
  clock = 1000;
  frames = new Map();
  painted = [];
  box = { w: 393, h: 852 };
  hidden = less = false;
  sessionStorage.clear();
  document.body.innerHTML = '<div id="app"><button>Buy</button></div>';
  document.documentElement.className = "phone";
  app = document.getElementById("app")!;
  context = {
    putImageData: (p: any) => {
      expect(p.data.length).toBe(p.width * p.height * 4);
      painted.push({ w: p.width, h: p.height, data: p.data });
    },
  };
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(() => context as any);
  vi.spyOn(HTMLCanvasElement.prototype, "clientWidth", "get").mockImplementation(() => box.w);
  vi.spyOn(HTMLCanvasElement.prototype, "clientHeight", "get").mockImplementation(() => box.h);
  vi.spyOn(HTMLCanvasElement.prototype, "getBoundingClientRect").mockImplementation(() => ({ left: 0, top: 0, width: box.w, height: box.h }) as DOMRect);
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  vi.spyOn(performance, "now").mockImplementation(() => clock);
  vi.stubGlobal("devicePixelRatio", 3);
  vi.stubGlobal("matchMedia", () => ({ matches: less }));
  vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => (frames.set(++ids, f), ids));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  vi.stubGlobal(
    "ImageData",
    class {
      constructor(
        public data: Uint8ClampedArray,
        public width: number,
        public height: number,
      ) {
        if (data.length !== width * height * 4) throw new Error("the wrong size");
      }
    },
  );
  vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, status: 200, arrayBuffer: async () => new ArrayBuffer(4) })));
  vi.spyOn(WebAssembly, "instantiate").mockImplementation((async () => ({ instance: { exports: slide } })) as any);
});

afterEach(() => {
  if (cover()) vi.advanceTimersByTime(2100);
  expect(cover()).toBeNull();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("the welcome slide", () => {
  it("covers the page at once, plays, opens by itself and leaves nothing behind", async () => {
    welcome(app);
    expect(cover()!.parentElement).toBe(document.body);
    expect(app.hasAttribute("inert")).toBe(true);
    expect(cover()!.dataset.drawn).toBeUndefined();
    await settle();
    turn();
    expect(slide.calls).toEqual(["start 0", "size 786x1704@2"]);
    expect(cover()!.dataset.drawn).toBe("");
    // Four seconds as drawn, and one to leave: half as long again on the phone.
    turns(5.9);
    expect(app.hasAttribute("inert")).toBe(true);
    expect(slide.calls).not.toContain("press");
    turns(0.2);
    expect(slide.calls.filter((c) => c === "press")).toHaveLength(1);
    expect(app.hasAttribute("inert")).toBe(false);
    turns(1.2);
    expect(cover()).not.toBeNull();
    turns(0.4);
    gone();
    const drawn = painted.length;
    turns(1);
    show(false);
    show(true);
    vi.advanceTimersByTime(20_000);
    expect(painted).toHaveLength(drawn);
    gone();
  });

  it("shows once: not on the next page, nor after a reload", async () => {
    welcome(app);
    await settle();
    turns(7.8);
    gone();
    welcome(app);
    expect(cover()).toBeNull();
    expect(fetch).toHaveBeenCalledTimes(1);
    sessionStorage.clear();
    welcome(app);
    expect(cover()).not.toBeNull();
  });

  it("stays away when the window keeps nothing, or cannot draw", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    welcome(app);
    gone();
    vi.mocked(Storage.prototype.getItem).mockRestore();
    context = null;
    welcome(app);
    gone();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("a tap opens it at once, at three times its pace, from where the finger is", async () => {
    welcome(app);
    await settle();
    turn();
    turn(20);
    expect(slide.dts.at(-1)).toBeCloseTo(0.02 / 1.5, 5);
    touch("pointerdown", 100, 200);
    touch("pointermove", 110, 210);
    expect(slide.calls.slice(-2)).toEqual(["pointer 200,400,1", "pointer 220,420,1"]);
    expect(slide.calls).not.toContain("press");
    touch("pointerup", 110, 210);
    touch("pointerleave", 110, 210);
    expect(slide.calls.at(-1)).toBe("press");
    turn(20);
    expect(slide.dts.at(-1)).toBeCloseTo(0.04, 5);
    turn(20);
    expect(app.hasAttribute("inert")).toBe(false);
    expect(cover()).not.toBeNull();
    turns(0.6);
    gone();
  });

  it("a mouse that leaves takes its light with it", async () => {
    welcome(app);
    await settle();
    turn();
    touch("pointermove", 5, 5, "mouse");
    touch("pointerleave", 5, 5, "mouse");
    expect(slide.calls.at(-1)).toBe("pointer 10,10,0");
  });

  it("a tap before the slide has come opens the page", async () => {
    welcome(app);
    touch("pointerup");
    gone();
    await settle();
    gone();
    expect(slide.calls).toEqual([]);
  });

  it("no click is made from a touch on it", () => {
    welcome(app);
    const e = new Event("touchstart", { cancelable: true, bubbles: true });
    cover()!.dispatchEvent(e);
    expect(e.defaultPrevented).toBe(true);
  });

  it("a key opens it and does not reach the page's shortcuts, until it is gone", async () => {
    const page = vi.fn();
    window.addEventListener("keydown", page);
    const key = (o: KeyboardEventInit) => document.body.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...o }));
    welcome(app);
    await settle();
    turn();
    key({ key: "b", ctrlKey: true });
    key({ key: "Enter", repeat: true });
    expect(slide.calls).not.toContain("press");
    key({ key: "b" });
    expect(slide.calls).toContain("press");
    expect(page).not.toHaveBeenCalled();
    turns(2);
    gone();
    key({ key: "b" });
    expect(page).toHaveBeenCalledTimes(1);
    window.removeEventListener("keydown", page);
  });

  it("with Reduce Motion it stands still, and opens after a little over a second", async () => {
    less = true;
    welcome(app);
    await settle();
    turn();
    expect(slide.calls[0]).toBe("start 1");
    turns(1.1);
    expect(slide.calls).not.toContain("press");
    turns(0.2);
    expect(slide.calls).toContain("press");
    turns(1.6);
    gone();
  });

  it.each([
    ["is not there", () => vi.mocked(fetch).mockResolvedValue({ ok: false, status: 404 } as Response)],
    ["cannot be fetched", () => vi.mocked(fetch).mockRejectedValue(new TypeError("offline"))],
    ["may not be compiled", () => vi.mocked(WebAssembly.instantiate).mockRejectedValue(new WebAssembly.CompileError("refused"))],
  ])("goes away at once when the slide %s", async (_, fail) => {
    fail();
    welcome(app);
    expect(app.hasAttribute("inert")).toBe(true);
    await settle();
    gone();
  });

  it.each(["frame", "press"])("goes away at once when its %s throws", async (boom) => {
    welcome(app);
    await settle();
    turn();
    slide.boom = boom;
    if (boom === "press") touch("pointerup");
    else turn();
    gone();
  });

  it("goes away when no frame has come in two seconds, however far it got", async () => {
    vi.mocked(fetch).mockReturnValue(new Promise(() => {}));
    welcome(app);
    vi.advanceTimersByTime(1990);
    expect(cover()).not.toBeNull();
    vi.advanceTimersByTime(20);
    gone();
    expect((vi.mocked(fetch).mock.calls[0][1] as RequestInit).signal!.aborted).toBe(true);

    sessionStorage.clear();
    let give: (v: unknown) => void = () => {};
    vi.mocked(fetch).mockReturnValue(new Promise((r) => (give = r as any)));
    welcome(app);
    vi.advanceTimersByTime(1500);
    give({ ok: true, arrayBuffer: async () => new ArrayBuffer(4) });
    await settle();
    vi.advanceTimersByTime(510);
    gone();
  });

  it("never stays longer than twelve seconds, however slow the phone", async () => {
    slide.intro = 1000;
    welcome(app);
    await settle();
    turns(11.9);
    expect(cover()).not.toBeNull();
    turns(0.3);
    gone();
  });

  it("stops out of sight, and goes on from where it was", async () => {
    welcome(app);
    await settle();
    turns(1);
    show(false);
    expect(frames.size).toBe(0);
    expect(timers()).toBe(0);
    const [t, drawn] = [slide.t, painted.length];
    clock += 60_000;
    vi.advanceTimersByTime(60_000);
    expect(cover()).not.toBeNull();
    show(true);
    turn();
    expect(painted).toHaveLength(drawn + 1);
    expect(slide.t).toBe(t);
    turn(1500);
    expect(slide.dts.at(-1)).toBeCloseTo(0.1 / 1.5, 5);
  });

  it("a slow phone draws fewer pixels, in two steps and no further; one slow frame here and there does not", async () => {
    welcome(app);
    await settle();
    turn();
    for (let i = 0; i < 60; i++) {
      slide.slow = i % 3 ? 5 : 60;
      turn();
    }
    expect(slide.calls.filter((c) => c.startsWith("size"))).toHaveLength(1);
    slide.slow = 29;
    for (let i = 0; i < 20; i++) turn();
    expect(slide.calls.filter((c) => c.startsWith("size"))).toHaveLength(1);
    slide.slow = 31;
    for (let i = 0; i < 20; i++) turn();
    expect(slide.calls.filter((c) => c.startsWith("size"))).toEqual(["size 786x1704@2", "size 590x1278@1.5", "size 393x852@1"]);
    expect(cover()!.width).toBe(393);
    turns(8);
    gone();
  });

  it("follows the phone onto its side, and memory that moves", async () => {
    welcome(app);
    await settle();
    turn();
    box = { w: 852, h: 393 };
    turn();
    expect(painted.at(-1)).toMatchObject({ w: 1704, h: 786 });
    slide.grow(1704 * 786 * 4);
    turn();
    expect(painted.at(-1)!.data.buffer).toBe(slide.memory.buffer);
    box = { w: 5000, h: 100 };
    turn();
    expect(cover()!.width).toBe(4096);
  });
});

describe("the checked-in file", () => {
  it("plays through and goes, and asks the page for nothing", async () => {
    const bytes: Uint8Array = fs.readFileSync(`${root}/public/welcome.wasm`);
    expect(WebAssembly.Module.imports(new WebAssembly.Module(bytes as BufferSource))).toEqual([]);
    vi.mocked(WebAssembly.instantiate).mockImplementation(realInstantiate as any);
    vi.mocked(fetch).mockResolvedValue({ ok: true, arrayBuffer: async () => new Uint8Array(bytes).buffer } as Response);
    vi.stubGlobal("devicePixelRatio", 1);
    box = { w: 98, h: 213 };
    welcome(app);
    vi.useRealTimers();
    await vi.waitFor(() => expect(frames.size).toBe(1));
    turns(4.5);
    box = { w: 213, h: 98 };
    turns(2.4);
    expect(painted.at(-1)!.data.some((v) => v > 200)).toBe(true);
    expect(cover()).not.toBeNull();
    turns(1.1);
    expect(painted.at(-1)!.data[3]).toBeLessThan(255);
    turns(0.7);
    expect(cover()).toBeNull();
    expect(app.hasAttribute("inert")).toBe(false);
    expect(frames.size).toBe(0);
  });
});

describe("the Home Screen app", () => {
  it("is linked in the phone layout only, once", () => {
    phoneHead();
    phoneHead();
    expect(document.head.querySelectorAll('link[rel="manifest"][href="/phone.webmanifest"]')).toHaveLength(1);
    const meta = (n: string) => document.head.querySelector(`meta[name="${n}"]`)?.getAttribute("content");
    expect(meta("apple-mobile-web-app-capable")).toBe("yes");
    expect(meta("mobile-web-app-capable")).toBe("yes");
    expect(meta("apple-mobile-web-app-status-bar-style")).toBe("black-translucent");
    phoneHeadOff();
    expect(document.head.querySelectorAll("link, meta")).toHaveLength(0);
    expect(fs.readFileSync(`${root}/index.html`, "utf8")).not.toMatch(/manifest|web-app-capable/);
  });

  it("opens on the phone layout, with a picture that is there", () => {
    const m = JSON.parse(fs.readFileSync(`${root}/public/phone.webmanifest`, "utf8"));
    expect(m).toMatchObject({ name: "JZ Terminal", start_url: "/phone", scope: "/", display: "standalone" });
    for (const i of m.icons) expect(fs.existsSync(`${root}/public${i.src}`)).toBe(true);
  });
});
