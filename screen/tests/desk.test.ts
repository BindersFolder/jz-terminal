import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { clearTimersAfterEach } from "./timers";

clearTimersAfterEach();

type Fake = { closed: boolean; focus: ReturnType<typeof vi.fn>; close: ReturnType<typeof vi.fn>; location: { href: string; replace: ReturnType<typeof vi.fn> } };
const fake = (href = "x"): Fake => ({ closed: false, focus: vi.fn(), close: vi.fn(), location: { href, replace: vi.fn() } });

/** The desk's own file afresh, as a page has it when it loads, and the other windows it hears. */
async function page(url: string) {
  vi.resetModules();
  history.replaceState(null, "", url);
  const windows = await import("../src/windows");
  const posted: { name: string; m: any }[] = [];
  const subs = new Map<string, ((m: any) => void)[]>();
  windows.setBusFactory((name) => ({
    post: (m) => void posted.push({ name, m }),
    on: (fn) => {
      subs.set(name, [...(subs.get(name) ?? []), fn]);
      return () => {};
    },
  }));
  const desk = await import("../src/desk");
  const hear = (m: object, from = "other") => (subs.get("jz.desk") ?? []).forEach((f) => f({ from, ...m }));
  const said = () => posted.filter((p) => p.name === "jz.desk").map((p) => p.m);
  return { ...desk, windows, posted, hear, said };
}
const noteOf = () => document.querySelector<HTMLElement>(".desk-note");
const press = (words: string) => [...document.querySelectorAll<HTMLButtonElement>(".desk-note button")].find((b) => b.textContent === words)!.click();
const FIND = "/w/find?link=1&symbol=QMVR";
const READ = "/?layout=READ&w=1&link=1&symbol=QMVR";
const MONEY = "/w/money?link=1&symbol=QMVR";

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  delete (window as any).ipc;
  delete (window as any).__jztDesk;
  document.body.replaceChildren();
  localStorage.clear();
  history.replaceState(null, "", "/");
});

describe("the desk's windows", () => {
  it("are known by their address, each a window of its own", async () => {
    const { windows: w } = await page("/");
    const at = (href: string) => new URL(href, "http://x");
    expect(["/w/find", "/w/money?symbol=QMVR", "/?layout=READ&w=1", "/?w=1&layout=read&symbol=QMVR"].map((u) => w.deskKey(at(u)))).toEqual(["find", "money", "read", "read"]);
    expect(["/", "/?layout=READ", "/?layout=MAIN&w=1", "/w/chart", "/accounts?w=1"].map((u) => w.deskKey(at(u)))).toEqual([null, null, null, null, null]);
    expect(w.windowMode(at("/w/find"))).toBe(true);
    expect(w.windowHref("/w/money?symbol=QMVR")).toBe("/w/money?symbol=QMVR");
  });

  it("open with one press on one symbol; the next press brings them forward and opens only what is missing", async () => {
    const d = await page("/?symbol=QMVR");
    const wins = [fake(), fake(), fake()];
    const open = vi.spyOn(window, "open").mockImplementation(() => wins[open.mock.calls.length - 1] as any);
    d.deskHere(() => {});
    d.openDesk("QMVR");
    expect(open.mock.calls.map((c) => c[0])).toEqual([FIND, READ, MONEY]);
    expect(d.posted.filter((p) => p.name === "jz.link").map((p) => [p.m.link, p.m.symbol])).toEqual([["1", "QMVR"]]);
    expect(d.windows.lastLinkSymbol("1")).toBe("QMVR");
    expect(noteOf()).toBeNull();

    d.hear({ part: "find" }, "f");
    d.hear({ part: "read" }, "r");
    d.hear({ part: "money" }, "m");
    d.openDesk("QMVR");
    expect(open).toHaveBeenCalledTimes(3);
    expect(wins.map((w) => w.focus.mock.calls.length)).toEqual([2, 2, 2]);

    d.hear({ part: null }, "r");
    wins[1].closed = true;
    wins.push(fake());
    d.openDesk("QMVR");
    expect(open.mock.calls.slice(3).map((c) => c[0])).toEqual([READ]);
  });

  it("a page that was reloaded finds its open windows by name; one out of reach is replaced, never doubled", async () => {
    const d = await page("/");
    d.deskHere(() => {});
    d.hear({ part: "find" }, "f");
    d.hear({ part: "read" }, "r");
    d.hear({ part: "money" }, "m");
    const [here, blank] = [fake("http://x/w/find"), fake("about:blank")];
    const open = vi.spyOn(window, "open").mockImplementation((_u, name) => (name === "jz-desk-read" ? blank : here) as any);
    d.openDesk("QMVR");
    expect(open.mock.calls.map((c) => c[0])).toEqual(["", "", ""]);
    expect(here.location.replace).not.toHaveBeenCalled();
    expect(blank.location.replace).toHaveBeenCalledWith(READ);
    expect(d.said().filter((m) => m.close)).toEqual([expect.objectContaining({ close: true, only: "read" })]);
  });

  it("a browser that blocks windows is answered with one button for each", async () => {
    const d = await page("/");
    let let1 = 1;
    const open = vi.spyOn(window, "open").mockImplementation(() => (let1-- > 0 ? fake() : null) as any);
    d.deskHere(() => {});
    d.openDesk("QMVR");
    expect(noteOf()?.textContent).toContain("This browser opens one window for each press.");
    const names = () => [...noteOf()!.querySelectorAll(".desk-note-each button")].map((b) => b.textContent);
    expect(names()).toEqual(["Open Read", "Open Money"]);
    let1 = 1;
    press("Open Money");
    expect(open.mock.lastCall?.[0]).toBe(MONEY);
    expect(names()).toEqual(["Open Read"]);
    press("Open Read");
    expect(names()).toEqual(["Open Read"]);
    let1 = 1;
    press("Open Read");
    expect(noteOf()).toBeNull();
  });

  it("closing asks the three to close, and says which the browser kept", async () => {
    const d = await page("/");
    d.deskHere(() => {});
    d.hear({ part: "find" }, "f");
    d.hear({ part: "money" }, "m");
    void d.closeDesk();
    expect(d.said()).toContainEqual(expect.objectContaining({ close: true }));
    d.hear({ part: null }, "m");
    await vi.advanceTimersByTimeAsync(600);
    d.hear({ part: "find" }, "f");
    await vi.advanceTimersByTimeAsync(1_200);
    expect(noteOf()?.textContent).toContain("Still open: Find.");
    expect(noteOf()?.textContent).toContain("close it by hand");
  });

  it("only a desk window closes when asked, and never Trade", async () => {
    const shut = vi.spyOn(window, "close").mockImplementation(() => {});
    const trade = await page("/");
    trade.deskHere(() => {});
    trade.hear({ close: true });
    expect(shut).not.toHaveBeenCalled();
    const read = await page("/?layout=READ&w=1");
    read.deskHere(() => {});
    read.hear({ close: true, only: "find" });
    expect(shut).not.toHaveBeenCalled();
    read.hear({ close: true });
    expect(shut).toHaveBeenCalledTimes(1);
  });

  it("counts as open while one is there, through a reload, and not when one is gone without a word", async () => {
    const d = await page("/");
    const seen: boolean[] = [];
    d.deskHere(() => seen.push(d.deskOpen()));
    expect(d.deskOpen()).toBe(false);
    d.hear({ part: "trade" }, "t");
    expect(d.deskOpen()).toBe(false);
    d.hear({ part: "read" }, "r");
    d.hear({ part: null }, "r");
    expect(d.deskOpen()).toBe(true);
    d.hear({ part: "read" }, "r2");
    await vi.advanceTimersByTimeAsync(2_100);
    expect(d.deskOpen()).toBe(true);
    d.askDesk();
    await vi.advanceTimersByTimeAsync(1_100);
    expect(d.deskOpen()).toBe(false);
    expect(seen.at(-1)).toBe(false);
  });

  it("a symbol pressed in Find goes to the open Trade, and to a new window when there is none", async () => {
    const d = await page("/w/find");
    d.deskHere(() => {});
    expect(d.toDesk("/?symbol=NVDA")).toBe(false);
    d.hear({ part: "trade" }, "t");
    expect(d.toDesk("/news?symbol=NVDA")).toBe(false);
    expect(d.toDesk("/?symbol=NVDA")).toBe(true);
    expect(d.posted.filter((p) => p.name === "jz.link").map((p) => [p.m.link, p.m.symbol])).toEqual([["1", "NVDA"]]);
  });
});

describe("the desk in the Mac app", () => {
  function app(answer: (m: any) => object) {
    const asked: any[] = [];
    (window as any).ipc = {
      postMessage: (s: string) => {
        const m = JSON.parse(s);
        asked.push(m);
        queueMicrotask(() => (window as any).__jztReply({ ref: m.ref, ...answer(m) }));
      },
    };
    return asked;
  }

  it("the app opens and closes them, and says which are open", async () => {
    const asked = app((m) => (m.do === "who" ? { open: ["find"] } : { ok: true }));
    const d = await page("/");
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    d.deskHere(() => {});
    await vi.advanceTimersByTimeAsync(10);
    expect(d.deskOpen()).toBe(true);
    d.openDesk("QMVR");
    expect(open).not.toHaveBeenCalled();
    expect(asked.at(-1)).toMatchObject({ jzt: "desk", do: "open", pages: [FIND, READ, MONEY] });
    (window as any).__jztDesk(["find", "read", "money", "other"]);
    void d.closeDesk();
    expect(asked.at(-1)).toMatchObject({ jzt: "desk", do: "close" });
    (window as any).__jztDesk([]);
    expect(d.deskOpen()).toBe(false);
    expect(noteOf()).toBeNull();
  });

  it("an app from before the desk opens them as any window; no answer from it is no blocked window", async () => {
    app(() => ({ error: "not a request this app knows" }));
    const d = await page("/");
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    d.deskHere(() => {});
    await vi.advanceTimersByTimeAsync(10);
    d.hear({ part: "read" }, "r");
    d.openDesk("QMVR");
    expect(open.mock.calls.map((c) => c[0])).toEqual([FIND, MONEY]);
    expect(noteOf()).toBeNull();
    void d.closeDesk();
    await vi.advanceTimersByTimeAsync(600);
    d.hear({ part: "read" }, "r");
    await vi.advanceTimersByTimeAsync(1_200);
    expect(noteOf()?.textContent).toContain("Still open: Read. This version of the Mac app does not let the page close it: close it by hand.");
  });
});
