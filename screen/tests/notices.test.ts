// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Mod = typeof import("../src/notices");
type Kind = { key: string; words: string; page: string; times: number; first: number; last: number; seen: boolean };

/** The program's side, by the same rules as notices.rs. */
class Program {
  kinds: Kind[] = [];
  opened = 0;
  asked: { method: string; body: any; keepalive?: boolean }[] = [];
  down = false;
  fetch = async (url: string, init: RequestInit = {}) => {
    if (!String(url).startsWith("/api/notices")) return new Response("{}", { status: 200 });
    const body = init.body ? JSON.parse(String(init.body)) : null;
    this.asked.push({ method: init.method ?? "GET", body, keepalive: init.keepalive });
    if (this.down) throw new Error("down");
    for (const h of body?.said ?? []) {
      const k = this.kinds.find((x) => x.key === h.key);
      if (!k) this.kinds.push({ ...h, times: 1, first: h.at, last: h.at, seen: false, at: undefined } as never);
      else {
        if (h.at - k.last >= 300_000) k.times++;
        Object.assign(k, { words: h.words, last: h.at });
      }
    }
    for (const [key, on] of Object.entries(body?.seen ?? {})) for (const k of this.kinds) if (k.key === key) k.seen = on as boolean;
    if (body?.opened) this.opened = body.opened;
    return new Response(JSON.stringify({ kinds: this.kinds, opened: this.opened }), { status: 200 });
  };
  posts = () => this.asked.filter((a) => a.method === "POST");
}

let program: Program;
let wires: Set<(m: any) => void>;
let hidden = false;
/** The width of the line, and the height of the words on it: 30 px of them are in view. */
let room = 600;
let tall = 0;

/** One window: its own copy of the module, and a page with the ticker's row. */
async function open(phone = false) {
  vi.resetModules();
  const w = await import("../src/windows");
  const mine = new Set<(m: any) => void>();
  wires.add((m) => mine.forEach((f) => f(m)));
  const own = [...wires].at(-1)!;
  w.setBusFactory(() => ({ post: (m) => wires.forEach((f) => f !== own && f(JSON.parse(JSON.stringify(m)))), on: (f) => (mine.add(f), () => mine.delete(f)) }));
  const m: Mod = await import("../src/notices");
  const app = document.createElement("div");
  app.id = "app";
  if (phone) app.append(...m.phoneNotices());
  else {
    const top = document.createElement("header");
    top.append(m.noticesMenu());
    app.append(top, m.noticeSpot());
  }
  document.body.append(app);
  const now = () => app.querySelector<HTMLElement>(".notice-now:not([hidden]) .notice-words")?.textContent ?? null;
  const lines = () => [...app.querySelectorAll(".notice-line")].map((l) => l.querySelector(".notice-said")!.textContent);
  return { m, app, now, lines, btn: app.querySelector<HTMLElement>(".notices-btn")!, n: () => app.querySelector(".notice-n")?.textContent, list: app.querySelector<HTMLElement>(".notices-list")! };
}
const wait = (s: number) => vi.advanceTimersByTimeAsync(s * 1000);

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-23T19:21:00Z")); // 2:21 pm New York
  localStorage.clear();
  document.body.replaceChildren();
  program = new Program();
  wires = new Set();
  hidden = false;
  room = 600;
  tall = 0;
  vi.spyOn(Element.prototype, "clientWidth", "get").mockImplementation(() => room);
  vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(() => 30);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(() => tall);
  vi.stubGlobal("fetch", program.fetch);
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
});
afterEach(() => {
  delete (document as any).elementFromPoint;
  delete (document as any).elementsFromPoint;
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("a remark", () => {
  it("shows once, leaves by itself, and does not come back with another symbol or number", async () => {
    const w = await open();
    w.m.say("chart.no-quote", "No quote for ABCD");
    await wait(3);
    expect(w.now()).toBe("No quote for ABCD");
    await wait(20);
    expect(w.now()).toBeNull();
    await wait(600);
    w.m.say("chart.no-quote", "No quote for WXYZ");
    await wait(5);
    expect(w.now()).toBeNull();
    expect(program.kinds).toHaveLength(1);
    await wait(15);
    expect(program.kinds[0]).toMatchObject({ words: "No quote for WXYZ", times: 2, seen: true });
  });

  it("said on every repaint costs no requests and counts as one happening", async () => {
    const w = await open();
    for (let i = 0; i < 2_000; i++) {
      w.m.say("a", `old ${i} s`);
      if (i % 10 === 0) await wait(1);
    }
    expect(program.kinds[0].times).toBe(1);
    expect(program.posts().length).toBeLessThanOrEqual(3);
  });

  it("a remark about an account hidden since is neither in the list nor counted", async () => {
    const w = await open();
    w.m.say("account.periods-lacks", "Alpaca …001: No Week's P&L: deposits not read.", { show: false });
    w.m.say("a", "first", { show: false });
    await wait(12);
    expect(w.n()).toBe("2");
    w.m.leaveOut((words) => words.startsWith("Alpaca …001: "));
    w.btn.click();
    await wait(1);
    expect(w.lines()).toHaveLength(1);
    expect(w.lines()[0]).toMatch(/^first/);
  });

  it("keeps breaking news in a part of its own: not counted, not to be shown again, and moving no button", async () => {
    const w = await open();
    w.m.say("a", "first", { show: false });
    await wait(12);
    for (let i = 0; i < 60; i++) w.m.logStory(i, `PLMF: story ${i}`);
    await wait(12);
    expect(w.n()).toBe("1");
    w.btn.click();
    await wait(1);
    expect(w.lines()[0]).toMatch(/^first/);
    expect(w.lines()).toHaveLength(61);
    expect(w.app.querySelectorAll(".notice-line .mini")).toHaveLength(1);
    expect(program.kinds.filter((k) => k.seen).map((k) => k.key)).toEqual(["a"]);
    expect(localStorage.getItem("notices.seen")).toBe('["a"]');
  });

  it("does not come where the breaking line stands, and comes when that has gone", async () => {
    const w = await open();
    const line = document.createElement("div");
    line.className = "brk";
    w.app.querySelector(".notice-spot")!.append(line);
    w.m.say("a", "words");
    await wait(5);
    expect(w.now()).toBeNull();
    line.hidden = true;
    expect(w.m.remarkTurn()).toBe(true);
    await wait(1);
    expect(w.now()).toBe("words");
    expect(w.m.remarkTurn()).toBe(false);
  });

  it("several wait their turn, one at a time", async () => {
    const w = await open();
    w.m.say("a", "first");
    w.m.say("b", "second");
    await wait(3);
    expect(w.now()).toBe("first");
    expect(document.querySelectorAll(".notice-now:not([hidden])")).toHaveLength(1);
    await wait(9);
    expect(w.now()).toBe("second");
  });

  it("is not seen in a hidden page: it waits, then names its time", async () => {
    hidden = true;
    const w = await open();
    w.m.say("a", "words");
    await wait(120);
    expect(w.now()).toBeNull();
    expect(program.kinds[0].seen).toBe(false);
    hidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
    await wait(1);
    expect(w.now()).toBe("2:21 pm · words");
  });

  it("put away before it was read, comes again", async () => {
    const w = await open();
    w.m.say("a", "words");
    await wait(4);
    expect(w.now()).toBe("words");
    hidden = true;
    document.dispatchEvent(new Event("visibilitychange"));
    expect(w.now()).toBeNull();
    hidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
    await wait(2);
    expect(w.now()).toBe("words");
  });

  it("covered by something else, is not taken as seen", async () => {
    const over = document.createElement("div");
    let covered = true;
    (document as any).elementFromPoint = () => (covered ? over : document.querySelector(".notice-now"));
    const w = await open();
    w.m.say("a", "words");
    await wait(14);
    expect(w.now()).toBeNull();
    covered = false;
    await wait(4);
    expect(w.now()).toBe("words");
  });

  it("a window too narrow for it does not show it: it stays new in the log, and shows once there is room", async () => {
    room = 97;
    const w = await open();
    w.m.say("a", "words");
    await wait(30);
    expect(w.now()).toBeNull();
    expect(w.n()).toBe("1");
    expect(program.kinds[0].seen).toBe(false);
    room = 300;
    await wait(4);
    expect(w.now()).toBe("words");
  });

  it("words longer than the room pass in parts of whole lines, and are seen only when all were in view", async () => {
    tall = 75; // two lines at a time: three parts
    const w = await open();
    w.m.say("a", "long words");
    await wait(2);
    const moved = () => w.app.querySelector<HTMLElement>(".notice-words > span")!.style.transform;
    expect(moved()).toBe("");
    await wait(5);
    expect(moved()).toBe("translateY(-30px)");
    await wait(3);
    expect(program.kinds[0].seen).toBe(false);
    expect(w.now()).toBe("long words");
    await wait(4);
    expect(moved()).toBe("translateY(-60px)");
    await wait(8);
    expect(program.kinds[0].seen).toBe(true);
    expect(w.now()).toBeNull();
  });

  it("on the phone it never stays over a button: it waits for a page where nothing to press is there", async () => {
    const w = await open(true);
    const under = document.createElement("button");
    const line = () => w.app.querySelector(".notice-now")!;
    let button = true;
    (document as any).elementFromPoint = () => line();
    (document as any).elementsFromPoint = () => [line(), ...(button ? [under] : []), w.app];
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ left: 8, top: 3, right: 308, bottom: 51, width: 300, height: 48 } as DOMRect);
    w.m.say("a", "words");
    await wait(12);
    expect(w.now()).toBeNull();
    expect(program.kinds[0].seen).toBe(false);
    button = false;
    await wait(8);
    expect(w.now()).toBe("words");
  });

  it("a line that gets wider while it is shown is still taken as seen", async () => {
    tall = 90;
    const w = await open();
    w.m.say("a", "long words");
    await wait(8);
    expect(w.now()).toBe("long words");
    tall = 30;
    await wait(3);
    expect(program.kinds[0].seen).toBe(true);
  });

  it("closed by hand is seen at once, and a reload does not bring it back", async () => {
    const w = await open();
    w.m.say("a", "words");
    await wait(2.5);
    w.app.querySelector<HTMLElement>(".notice-shut")!.click();
    expect(w.now()).toBeNull();
    await wait(2);
    expect(program.kinds[0].seen).toBe(true);
    w.app.remove();
    const again = await open();
    again.m.say("a", "words");
    await wait(30);
    expect(again.now()).toBeNull();
  });

  it("that has passed before its turn is only in the log, and shows when it is so again", async () => {
    const w = await open();
    let so = false;
    w.m.say("a", "words", { still: () => so });
    await wait(5);
    expect(w.now()).toBeNull();
    so = true;
    w.m.say("a", "words", { still: () => so });
    await wait(2);
    expect(w.now()).toBe("words");
    expect(program.kinds[0].times).toBe(1);
  });

  it("the page shows in its own way goes only in the log", async () => {
    const w = await open();
    w.m.say("a", "words", { show: false });
    await wait(15);
    expect(w.now()).toBeNull();
    expect(program.kinds[0]).toMatchObject({ words: "words", times: 1 });
  });

  it("waits in stream-safe mode", async () => {
    const w = await open();
    window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: true }));
    w.m.say("a", "words");
    await wait(20);
    expect(w.now()).toBeNull();
    window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: false }));
    await wait(1);
    expect(w.now()).toBe("words");
  });

  it("with two windows open, shows in one of them only", async () => {
    const a = await open();
    const b = await open();
    a.m.say("a", "words");
    b.m.say("a", "words");
    let both = 0;
    let any = 0;
    for (let i = 0; i < 90; i++) {
      await wait(0.5);
      const n = [a.now(), b.now()].filter(Boolean).length;
      if (n) any++;
      if (n > 1) both++;
    }
    expect(any).toBeGreaterThan(0);
    expect(both).toBe(0);
    expect(any).toBeLessThan(30);
    expect(program.kinds[0].times).toBe(1);
  });

  it("the program not answering, still shows once in this browser", async () => {
    program.down = true;
    const w = await open();
    w.m.say("a", "words");
    await wait(3);
    expect(w.now()).toBe("words");
    await wait(20);
    w.app.remove();
    const again = await open();
    again.m.say("a", "words");
    await wait(30);
    expect(again.now()).toBeNull();
  });

  it("still goes to the log when the page closes", async () => {
    const w = await open();
    await wait(3);
    w.m.say("a", "words", { show: false });
    window.dispatchEvent(new Event("pagehide"));
    expect(program.posts().at(-1)).toMatchObject({ keepalive: true, body: { said: [{ key: "a", words: "words" }] } });
  });

  it("asks nothing while signed out", async () => {
    const w = await open();
    await wait(3);
    const { SIGNED_OUT } = await import("../src/orderreq");
    window.dispatchEvent(new Event(SIGNED_OUT));
    const n = program.asked.length;
    w.m.say("a", "words");
    await wait(60);
    expect(program.asked).toHaveLength(n);
    expect(w.now()).toBeNull();
  });
});

describe("the log", () => {
  it("drops from its button, newest first, with time, page and how often; the count goes", async () => {
    const t = Date.now();
    program.kinds = [
      { key: "a", words: "older", page: "Desk", times: 14, first: t - 90_000_000, last: t - 60_000, seen: true },
      { key: "b", words: "newer", page: "Market", times: 1, first: t - 30_000, last: t - 30_000, seen: true },
      { key: "gone", words: "", page: "", times: 3, first: 1, last: 1, seen: true },
    ];
    const w = await open();
    expect(w.n()).toBe("");
    await wait(2);
    expect(w.n()).toBe("2");
    expect(w.list.hidden).toBe(true);
    w.btn.click();
    expect(w.list.hidden).toBe(false);
    expect(w.lines()).toEqual(["newerMarket", "olderDesk · 14 times"]);
    expect(w.list.querySelector(".notice-at")!.textContent).toBe("2:20 PM");
    expect(w.list.querySelectorAll(".is-new")).toHaveLength(2);
    expect(w.n()).toBe("");
    await wait(1);
    expect(program.opened).toBeGreaterThan(t);
  });

  it("closes with Esc, with a click elsewhere and with its button, and keeps Esc from the page", async () => {
    const w = await open();
    const esc = vi.fn();
    document.body.addEventListener("keydown", esc);
    w.btn.click();
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(w.list.hidden).toBe(true);
    expect(esc).not.toHaveBeenCalled();
    w.btn.click();
    w.list.click();
    expect(w.list.hidden).toBe(false);
    document.body.click();
    expect(w.list.hidden).toBe(true);
    w.btn.click();
    w.btn.click();
    expect(w.list.hidden).toBe(true);
    document.body.removeEventListener("keydown", esc);
  });

  it("Show again brings a remark back once, the next time it is so", async () => {
    const w = await open();
    w.m.say("a", "words");
    await wait(25);
    w.btn.click();
    const again = () => w.list.querySelector<HTMLElement>("[data-key=a]")!;
    expect(again().textContent).toBe("Show again");
    again().click();
    expect(again().textContent).toBe("Will show");
    expect(w.list.hidden).toBe(false);
    document.body.click();
    await wait(5);
    expect(w.now()).toBeNull();
    w.m.say("a", "words now");
    await wait(2);
    expect(w.now()).toBe("words now");
    await wait(20);
    w.m.say("a", "words now");
    await wait(20);
    expect(w.now()).toBeNull();
    expect(program.kinds[0].seen).toBe(true);
  });

  it("asked for on the phone, comes back on the desktop too", async () => {
    const w = await open();
    w.m.say("a", "words");
    await wait(25);
    program.kinds[0].seen = false;
    await wait(61);
    document.dispatchEvent(new Event("visibilitychange"));
    await wait(1);
    w.m.say("a", "words");
    await wait(2);
    expect(w.now()).toBe("words");
  });

  it("draws words as plain text", async () => {
    const w = await open();
    w.m.say("a", "<img src=x onerror=alert(1)>");
    await wait(3);
    w.btn.click();
    expect(w.app.querySelector("img")).toBeNull();
    expect(w.lines()[0]).toContain("<img src=x");
  });

  it("a pressed remark opens it, and counts as seen", async () => {
    const w = await open();
    w.m.say("a", "words");
    await wait(3);
    w.app.querySelector<HTMLElement>(".notice-words")!.click();
    expect(w.list.hidden).toBe(false);
    expect(w.now()).toBeNull();
    await wait(2);
    expect(program.kinds[0].seen).toBe(true);
  });

  it("on the phone the remark takes the phone line's place and the log lies over the page", async () => {
    const w = await open(true);
    w.m.say("a", "words");
    await wait(3);
    expect(w.now()).toBe("words");
    expect(w.app.querySelector(".notice-now")!.classList.contains("ph-bar")).toBe(true);
    w.m.openLog();
    expect(w.list.hidden).toBe(false);
    w.list.querySelector<HTMLElement>("[aria-label=Close]")!.click();
    expect(w.list.hidden).toBe(true);
  });
});

it("moves no money: it posts to its own path only, and is not counted as an order on its way", async () => {
  const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
  const read = (f: string) => readFileSync(`${(globalThis as any).process.cwd()}/src/${f}`, "utf8") as string;
  expect([...new Set(read("notices.ts").match(/"\/api\/[^"]*"/g))]).toEqual(['"/api/notices"']);
  expect(read("api.ts")).toMatch(/NO_ORDER = .*\|notices\|/);
});
