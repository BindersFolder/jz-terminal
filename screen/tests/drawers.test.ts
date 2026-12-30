import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 40));
};
const LISTS = [{ id: 1, name: "Morning", items: [{ symbol: "QMVR", kind: "stock" }, { symbol: "ZLTX", kind: "stock" }] }];
const calls: string[] = [];

beforeEach(async () => {
  localStorage.clear();
  calls.length = 0;
  vi.stubGlobal("fetch", async (path: string) => {
    calls.push(path);
    const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
    if (path === "/api/session") return ok({ logged_in: true, mode: "paper" });
    if (path.startsWith("/api/watchlists")) return ok({ lists: LISTS });
    if (path.startsWith("/api/news?") || path === "/api/news") return ok({ items: [], sources: [] });
    return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
  });
  if (!document.getElementById("app")) document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
});
afterEach(() => vi.unstubAllGlobals());

const app = () => document.getElementById("app")!;
const btn = (name: string) => [...app().querySelectorAll<HTMLButtonElement>(".rail-foot [data-drawer]")].find((b) => b.textContent === name)!;
const drawer = () => app().querySelector<HTMLElement>(".drawer");
const visit = async (path: string) => {
  history.replaceState(null, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await settle();
};
const pressed = () => [...app().querySelectorAll('.rail-foot [aria-pressed="true"]')].map((b) => b.textContent);

describe("the drawers of the rail", () => {
  it("open one at a time, stay open over pages, follow the chart and close by hand", async () => {
    history.replaceState(null, "", "/?symbol=QMVR");
    await import("../src/main");
    await settle();
    expect(drawer()).toBeNull();

    btn("Level 2").click();
    expect(pressed()).toEqual(["Level 2"]);
    expect(drawer()!.querySelector("h2")!.textContent).toBe("Level 2 · QMVR");
    expect(drawer()!.querySelector<HTMLElement>(".l2-src-sel")!.closest(".fold-pop")).not.toBeNull();
    const l2 = () => [...calls].reverse().find((c) => c.includes("/api/moomoo/book") || c.includes("/api/market/quote") || c.includes("symbol="));
    expect(l2()).toContain("QMVR");

    window.dispatchEvent(new CustomEvent("station:symbol", { detail: "ZLTX" }));
    await settle();
    const before = calls.length;
    expect(calls.slice(-6).join()).toContain("ZLTX");

    btn("List").click();
    await settle();
    expect(calls.length).toBeGreaterThan(before);
    expect(app().querySelectorAll(".drawer")).toHaveLength(1);
    expect(pressed()).toEqual(["List"]);
    expect(drawer()!.textContent).toContain("QMVR");
    const row = [...drawer()!.querySelectorAll<HTMLElement>(".wl-list button")].find((b) => b.textContent!.includes("QMVR"))!;
    row.click();
    await settle();
    expect(new URLSearchParams(location.search).get("symbol")).toBe("QMVR");

    // Another page, and back again: still open, the same panel.
    const kept = drawer()!.firstElementChild;
    app().querySelector<HTMLElement>('.rail a[href="/kalshi"]')!.click();
    await settle();
    expect(drawer()!.firstElementChild).toBe(kept);
    expect(pressed()).toEqual(["List"]);

    // From a page without a chart, a pick goes to the main screen.
    [...drawer()!.querySelectorAll<HTMLElement>(".wl-list button")].find((b) => b.textContent!.includes("ZLTX"))!.click();
    await settle();
    expect(location.pathname).toBe("/");
    expect(new URLSearchParams(location.search).get("symbol")).toBe("ZLTX");

    btn("List").click();
    expect(drawer()).toBeNull();
    expect(pressed()).toEqual([]);
    expect(localStorage.getItem("jz.drawer")).toBeNull();
  });

  it("stands beside the page, not over it, as wide as it was dragged", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/@media \(min-width: 761px\) \{\s*#app:has\(> \.drawer\):not\(:has\(\.full-chart\)\) > :is\(main#page, nav\.fkeys, \.left-order, \.news-ticker\) \{ margin-left: calc\(var\(--drawer-w, 348px\) \+ 8px\); \}/);

    btn("List").click();
    await settle();
    const w = () => document.documentElement.style.getPropertyValue("--drawer-w");
    expect(w()).toBe("348px");
    const at = (type: string, x: number) => Object.assign(new Event(type, { bubbles: true, cancelable: true }), { clientX: x, clientY: 200, button: 0 });
    drawer()!.getBoundingClientRect = () => ({ left: 80, right: 428, top: 40, bottom: 700, width: 348, height: 660, x: 80, y: 40, toJSON() {} } as DOMRect);
    const pull = (from: number, to: number, end = "pointerup") => {
      drawer()!.querySelector(".drawer-edge")!.dispatchEvent(at("pointerdown", from));
      window.dispatchEvent(at("pointermove", to));
      window.dispatchEvent(at(end, to));
    };
    pull(430, 480);
    expect([w(), localStorage.getItem("jz.drawer.w")]).toEqual(["398px", "398"]);
    pull(480, 430, "pointercancel");
    expect([w(), localStorage.getItem("jz.drawer.w")]).toEqual(["398px", "398"]);
    // It leaves the page 480 px and is never narrower than 300.
    pull(430, 2000);
    expect(w()).toBe(`${innerWidth - 90 - 480}px`);
    pull(430, 10);
    expect(w()).toBe("300px");
    drawer()!.querySelector(".drawer-edge")!.dispatchEvent(new Event("dblclick"));
    expect(w()).toBe("348px");
    btn("List").click();
    expect(drawer()).toBeNull();
  });

  it("News holds the running headlines with their filters, and the command box opens it", async () => {
    history.replaceState(null, "", "/?symbol=QMVR");
    window.dispatchEvent(new PopStateEvent("popstate"));
    await settle();
    const cmd = app().querySelector<HTMLInputElement>("#cmd")!;
    cmd.value = "news ZLTX";
    cmd.form!.requestSubmit();
    await settle();
    expect(pressed()).toEqual(["News"]);
    expect([...drawer()!.querySelectorAll(".nt-filter")].map((b) => b.textContent)).toEqual(["My symbols", "Scanner rows", "All"]);
    expect(drawer()!.querySelector("[data-ticker-mute]")).not.toBeNull();
    expect(calls.some((c) => c.startsWith("/api/news") && c.includes("ZLTX"))).toBe(true);

    // Muted or hidden is said on the dots that keep the way back.
    const dots = () => drawer()!.querySelector<HTMLElement>(".wp-strip .fold > .more-btn")!.textContent;
    const ticker = drawer()!.querySelector<HTMLElement>(".news-ticker")!;
    ticker.querySelector<HTMLElement>("[data-ticker-mute]")!.click();
    expect(ticker.querySelector(".more-btn")!.textContent).toBe("⋯muted");
    ticker.querySelector<HTMLElement>("[data-ticker-mute]")!.click();
    expect([ticker.querySelector(".more-btn")!.textContent, dots()]).toEqual(["⋯", "⋯"]);
    ticker.querySelector<HTMLElement>("[data-ticker-hide]")!.click();
    await settle();
    expect([ticker.hidden, dots()]).toEqual([true, "⋯ticker hidden"]);
    [...drawer()!.querySelectorAll<HTMLElement>(".fold-pop button")].find((b) => b.textContent === "Show the news ticker")!.click();
    await settle();
    expect([ticker.hidden, dots()]).toEqual([false, "⋯"]);

    // Never over a replay: nothing live there, not even a button for it. It is open again on the next page.
    await visit("/replay");
    expect(drawer()).toBeNull();
    expect(app().querySelector("[data-drawer], [data-ticker-mute]")).toBeNull();
    expect(app().querySelector(".rail-foot .win-btn")).not.toBeNull();
    await visit("/kalshi");
    expect(pressed()).toEqual(["News"]);
    drawer()!.querySelector<HTMLButtonElement>('[aria-label="Close News"]')!.click();
    expect(drawer()).toBeNull();
  });

  it("Level 2 names its stock; its dot follows the chart or a colour, or it stays on one stock", async () => {
    const win = await import("../src/windows");
    const title = () => drawer()!.querySelector("h2")!.textContent;
    const chip = () => drawer()!.querySelector<HTMLButtonElement>(".wp-link-chip")!;
    const dot = () => chip().querySelector<HTMLElement>(".ld-sq")!;
    const menu = () => drawer()!.querySelector(".wp-link-pop");
    const choose = (words: string) => {
      chip().click();
      [...menu()!.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent!.includes(words))!.click();
    };
    const chart = async (s: string) => {
      window.dispatchEvent(new CustomEvent("station:symbol", { detail: s }));
      await settle();
    };
    await visit("/?symbol=QMVR");
    btn("Level 2").click();
    expect([title(), dot().className]).toEqual(["Level 2 · QMVR", "ld-sq desk"]);
    await chart("ZLTX");
    expect(title()).toBe("Level 2 · ZLTX");

    // On a colour the chart moves it no more, on this page or the next.
    choose("Blue");
    expect([menu(), dot().className, dot().title]).toEqual([null, "ld-sq", "Link 2"]);
    await chart("QMVR");
    await visit("/kalshi");
    await visit("/?symbol=QMVR");
    expect(title()).toBe("Level 2 · ZLTX");
    // A pick on that colour does, in this window and in another one.
    win.shareSymbol("2", "PLMF");
    expect(title()).toBe("Level 2 · PLMF");
    win.shareSymbol("3", "GRNX");
    expect(title()).toBe("Level 2 · PLMF");
    const other = new BroadcastChannel("jz.link");
    other.postMessage({ from: "another", link: "2", symbol: "WXYA" });
    await settle();
    other.close();
    expect(title()).toBe("Level 2 · WXYA");

    // Locked, it stays through picks, pages and Replay, and its own window opens the same way.
    choose("Lock to WXYA");
    expect(chip().querySelector(".wp-symlock-badge")!.textContent).toBe("🔒");
    win.shareSymbol("2", "PLMF");
    await chart("ZLTX");
    await visit("/replay");
    expect(drawer()).toBeNull();
    await visit("/?symbol=ZLTX");
    expect([title(), chip().classList.contains("is-sym-locked")]).toEqual(["Level 2 · WXYA", true]);
    const opened = vi.spyOn(window, "open").mockReturnValue(null);
    drawer()!.querySelector<HTMLButtonElement>('[aria-label="Level 2 in its own window"]')!.click();
    const to = new URL(String(opened.mock.calls[0][0]), location.origin);
    expect([to.pathname, to.searchParams.get("symbol"), to.searchParams.get("link"), to.searchParams.get("symlock")]).toEqual(["/w/level2", "WXYA", "2", "WXYA"]);
    opened.mockRestore();

    // Unlocked it is where its colour is, and on Desk where the chart is.
    choose("Unlock");
    expect(title()).toBe("Level 2 · PLMF");
    choose("Desk");
    expect(title()).toBe("Level 2 · ZLTX");

    // Escape and a click elsewhere close the menu, never the drawer.
    chip().click();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(menu()).toBeNull();
    chip().click();
    document.body.click();
    expect([menu(), pressed()]).toEqual([null, ["Level 2"]]);
    btn("Level 2").click();
    expect(drawer()).toBeNull();
  });
});
