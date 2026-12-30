import { keepFullChart, placeFullChart, setFullChart, toggleFullChart } from "../src/fullchart";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { workspace } from "../src/pages/workspace";
import { setBusFactory } from "../src/windows";
import { BUILT_INS, gridCss, type LayoutDoc } from "../src/layouts";
import { session } from "./schwabstub";
import { menuBtn } from "./chartpick";

function weekdays() {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 8, 1); t <= Date.UTC(2026, 11, 4); t += 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.push({ time: d.toISOString().slice(0, 10), open: 31, high: 34, low: 30, close: 32, volume: 1000 });
  }
  return out;
}

const WS = {
  mode: "paper",
  connection: { ok: true },
  disk: { state: "ok" },
  clock: { ny_day: "TUE 1 DEC", open: true, words: "NY OPEN" },
  books: [{ strategy: "me", mode: "paper", money: 5000, cash: 5000, value: 5000, value_src: "table books", autonomy: "auto", autonomy_src: "x", positions: [], working: [] }],
  plans: [],
  orders: [],
};
const LISTS = {
  lists: [{ id: 3, name: "Mine", items: [{ symbol: "SPY", kind: "stock" }, { symbol: "NVDA", kind: "stock" }, { symbol: "QQQ", kind: "stock" }] }],
};
const CLAUDE = { ready: true, messages: [], tool_calls: [], drafts: [], spent_today: 0, cap: 5, budget_pct: 0 };

function server(saved: [string, any][] = []) {
  const calls: string[] = [];
  const kept = new Map<string, any>(saved);
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    calls.push(`${m} ${path}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path === "/api/layouts" && m === "GET") {
      return ok({ layouts: [...kept].map(([name, body]) => ({ name, version: body.version ?? 2, body })), marks: { starred: [], hidden: [] } });
    }
    if (path === "/api/layouts" && m === "POST") {
      const body = JSON.parse(String(init.body));
      kept.set(body.name, body.body);
      return ok({ layout: { name: body.name, body: body.body } });
    }
    if (path.startsWith("/api/market/bars")) {
      const u = new URL(path, "http://x").searchParams;
      const daily = ["1 Y", "5 Y", "10 Y"].includes(u.get("span") ?? "1 Y");
      return ok({ symbol: u.get("symbol"), bars: daily ? weekdays() : session(390, 60), src: "made-up bars", read_at_utc: "2026-12-01T16:00:00Z", session: { day: "2026-12-01", trading: true, close: "16:00" } });
    }
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path === "/api/workspace") return ok(WS);
    if (path.startsWith("/api/watchlists")) return ok(LISTS);
    if (path.startsWith("/api/quotes")) return ok({ quotes: {} });
    if (path.startsWith("/api/news")) return ok({ items: [], sources: [], my_symbols: [] });
    if (path.startsWith("/api/claude")) return ok(CLAUDE);
    if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
    return ok({ error: "no such endpoint" }, 404);
  });
  return { kept, calls };
}

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 30));
};

async function open(url: string) {
  history.replaceState(null, "", url);
  const app = document.createElement("div");
  app.id = "app";
  app.className = "ws-app";
  const root = document.createElement("main");
  root.className = "ws";
  app.append(root);
  document.body.append(app);
  await workspace(root);
  await settle();
  return root;
}

const said = (root: HTMLElement) => root.querySelector(".ws-lsay")?.textContent ?? "";
const nameShown = (root: HTMLElement) => root.querySelector(".ws-lname")?.textContent ?? "";
const lockBtn = (root: HTMLElement) => root.querySelector("button.ws-lock-btn") as HTMLButtonElement;
const btn = (host: ParentNode, words: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;

beforeEach(() => setBusFactory(null));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
  document.body.replaceChildren();
  localStorage.clear();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

describe("Lock layout and order-box auto-lock", () => {
  it("persists locked in v2 layouts, blocks structural edits while locked, and keeps symbol/range/tab actions working", async () => {
    const multi = {
      version: 2,
      cols: ["240px", "1fr"],
      rows: ["1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 3 } }] },
        {
          id: "a2",
          col: 2,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "chart", link: "1", state: { symbol: "SPY", range: "1Y", size: "1D", type: "candles", inds: ["volume"], ext: false } },
            { id: "t2", panel: "news", link: "1", state: {} },
          ],
        },
      ],
    };
    const srv = server([["MyTabs", multi]]);
    const root = await open("/?layout=MyTabs");

    expect(lockBtn(root).textContent).toBe("🔓 UNLOCKED");
    expect(lockBtn(root).getAttribute("aria-pressed")).toBe("false");

    lockBtn(root).click();
    expect(lockBtn(root).textContent).toBe("🔒 LOCKED");
    expect(lockBtn(root).getAttribute("aria-pressed")).toBe("true");
    expect(nameShown(root)).toBe("MyTabs •");

    btn(root.querySelector(".ws-layout")!, "Save").click();
    await settle();
    expect(nameShown(root)).toBe("MyTabs");
    expect((srv.kept.get("MyTabs") as LayoutDoc).locked).toBe(true);

    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    const hd = root.querySelector(".ws-h") as HTMLElement;
    hd.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 240 }));
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");

    root.querySelector(".ws-lsay")!.textContent = "";
    hd.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");

    root.querySelector(".ws-lsay")!.textContent = "";
    (panels[0].querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(panels[0].querySelector(".wp-pop")!, "BOOKS").click();
    await settle();
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");

    root.querySelector(".ws-lsay")!.textContent = "";
    (panels[0].querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(panels[0].querySelector(".wp-pop")!, "2").click();
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");

    root.querySelector(".ws-lsay")!.textContent = "";
    btn(root.querySelector(".ws-layout")!, "+ Add panel").click();
    expect(document.querySelector(".cat-dialog")).toBeNull();
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");

    root.querySelector(".ws-lsay")!.textContent = "";
    (panels[1].querySelector("button.wp-tab-x") as HTMLButtonElement).click();
    await settle();
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");
    expect(panels[1].querySelectorAll("button.wp-tab").length).toBe(2);

    ([...panels[0].querySelectorAll("button.link.sym")].find((b) => b.textContent === "NVDA") as HTMLButtonElement).click();
    await settle();
    expect(panels[1].querySelector("#wp-chart")?.textContent).toBe("3 · CHART · NVDA");

    ([...panels[1].querySelectorAll(".cv-ranges button")].find((b) => b.textContent === "5Y") as HTMLButtonElement).click();
    await settle();
    expect(panels[1].querySelector(".cv-ranges button[aria-pressed='true']")?.textContent).toBe("5Y");

    const nowChartArea = root.querySelector('[data-area="a2"]') as HTMLElement;
    nowChartArea.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect((root.querySelector('[data-area="a2"]') as HTMLElement).classList.contains("area-news")).toBe(true);
    expect(nameShown(root)).toBe("MyTabs");
  });

  it("auto-locks with LOCKED · ORDER BOX OPEN while an order box is open and restores prior lock setting when closed", async () => {
    server([["SavedLocked", { ...BUILT_INS.TRADE, version: 2, locked: true }]]);

    const root = await open("/?layout=TRADE");
    expect(lockBtn(root).textContent).toBe("🔓 UNLOCKED");
    (root.querySelector("section.area-chart a.buy") as HTMLAnchorElement).click();
    await settle();
    expect(lockBtn(root).textContent).toBe("🔒 LOCKED · ORDER BOX OPEN");
    expect(lockBtn(root).getAttribute("aria-pressed")).toBe("true");
    expect(nameShown(root)).toBe("TRADE");

    (root.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    await settle();
    expect(lockBtn(root).textContent).toBe("🔓 UNLOCKED");
    expect(lockBtn(root).getAttribute("aria-pressed")).toBe("false");
    expect(nameShown(root)).toBe("TRADE");

    document.body.replaceChildren();
    const root2 = await open("/?layout=SavedLocked");
    expect(lockBtn(root2).textContent).toBe("🔒 LOCKED");
    (root2.querySelector("section.area-chart a.buy") as HTMLAnchorElement).click();
    await settle();
    expect(lockBtn(root2).textContent).toBe("🔒 LOCKED · ORDER BOX OPEN");
    (root2.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    await settle();
    expect(lockBtn(root2).textContent).toBe("🔒 LOCKED");
    expect(lockBtn(root2).getAttribute("aria-pressed")).toBe("true");
  });
});

describe("Maximize and Restore", () => {
  it("maximizes and restores via button, strip double-click, and Escape without dirtying or saving a 1-panel layout, and refuses when an order box is open on another chart", async () => {
    const srv = server([["My2x2", BUILT_INS["CHARTS 2x2"]]]);
    const root = await open("/?layout=My2x2");
    const grid = root.querySelector(".ws-grid") as HTMLElement;
    const panels = [...grid.querySelectorAll(":scope > section.wpanel")] as HTMLElement[];
    expect(panels.length).toBe(5);
    const priorCss = root.querySelector("style")?.textContent;
    expect(priorCss).toBe(gridCss(BUILT_INS["CHARTS 2x2"]));

    const maxBtn = panels[1].querySelector("button.wp-max") as HTMLButtonElement;
    expect(maxBtn.getAttribute("aria-label")).toBe("Maximize panel");
    expect(maxBtn.textContent).toBe("⤢");
    maxBtn.click();

    expect(grid.classList.contains("ws-max")).toBe(true);
    expect(panels[1].classList.contains("ws-max-on")).toBe(true);
    expect(panels[0].classList.contains("ws-max-hide")).toBe(true);
    expect(maxBtn.getAttribute("aria-label")).toBe("Restore panel");
    expect(maxBtn.textContent).toBe("⤡");
    expect(nameShown(root)).toBe("My2x2");

    btn(root.querySelector(".ws-layout")!, "Save").click();
    await settle();
    expect((srv.kept.get("My2x2") as LayoutDoc).areas.length).toBe(5);

    maxBtn.click();
    expect(grid.classList.contains("ws-max")).toBe(false);
    expect(panels[1].classList.contains("ws-max-on")).toBe(false);
    expect(panels[0].classList.contains("ws-max-hide")).toBe(false);
    expect(maxBtn.getAttribute("aria-label")).toBe("Maximize panel");
    expect(root.querySelector("style")?.textContent).toBe(priorCss);

    const h2 = panels[2].querySelector(".wp-strip h2") as HTMLElement;
    h2.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(grid.classList.contains("ws-max")).toBe(true);
    expect(panels[2].classList.contains("ws-max-on")).toBe(true);
    h2.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(grid.classList.contains("ws-max")).toBe(false);

    h2.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(grid.classList.contains("ws-max")).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(grid.classList.contains("ws-max")).toBe(false);
    expect(nameShown(root)).toBe("My2x2");

    (panels[1].querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    (panels[2].querySelector("button.wp-max") as HTMLButtonElement).click();
    expect(grid.classList.contains("ws-max")).toBe(false);
    expect(panels[1].classList.contains("ws-max-hide")).toBe(false);
    expect(said(root)).toBe("An order box is open on chart 1: close it first.");
  });

  it("a chart's button lays it over the whole window, kept for this window; F does the same, and Escape first closes what is open over it", async () => {
    server([["My2x2", BUILT_INS["CHARTS 2x2"]]]);
    const root = await open("/?layout=My2x2");
    const charts = [...root.querySelectorAll(".ws-grid > section.wpanel.area-chart")] as HTMLElement[];
    const esc = () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    (charts[0].querySelector("button.wp-max") as HTMLButtonElement).click();
    expect(charts[0].classList.contains("full-chart")).toBe(true);
    expect(sessionStorage.getItem("jz.fullChart")).toMatch(/^\/ \d+$/);
    const menu = menuBtn(charts[0], "size");
    menu.click();
    esc();
    expect(charts[0].classList.contains("full-chart")).toBe(true);
    menu.click();
    esc();
    expect(root.querySelector(".full-chart")).toBeNull();
    expect(sessionStorage.getItem("jz.fullChart")).toBeNull();

    expect(toggleFullChart(charts[1].querySelector(".cv") as HTMLElement)).toBe(true);
    expect(charts[1].classList.contains("full-chart")).toBe(true);
    expect(toggleFullChart(charts[1].querySelector(".cv") as HTMLElement)).toBe(true);
    expect(root.querySelector(".full-chart")).toBeNull();
  });

  it("the same chart comes back full, under the account line, an order left on its way and a red warning", () => {
    const low = (cls: string, bottom: number) => {
      const el = document.createElement("div");
      el.className = cls;
      el.getBoundingClientRect = () => ({ bottom }) as DOMRect;
      return el;
    };
    const tiles = [0, 1].map(() => {
      const t = low("dt-chartwrap", 0);
      t.append(low("cv", 0));
      return t;
    });
    const cv = (i: number) => tiles[i].firstElementChild as HTMLElement;
    const [order, alerts] = [low("left-order", 80), low("ws-alerts", 110)];
    document.body.replaceChildren(low("money-slot", 28), order, alerts, ...tiles);
    const top = () => tiles[1].style.getPropertyValue("--full-top");
    toggleFullChart(cv(1));
    expect(top()).toBe("80px");
    alerts.innerHTML = '<p class="note bad">made-up</p>';
    placeFullChart();
    expect(top()).toBe("110px");
    alerts.replaceChildren();
    order.remove();
    placeFullChart();
    expect(top()).toBe("28px");

    const kept = sessionStorage.getItem("jz.fullChart")!;
    setFullChart(null);
    sessionStorage.setItem("jz.fullChart", kept);
    keepFullChart(cv(0));
    expect(document.querySelector(".full-chart")).toBeNull();
    keepFullChart(cv(1));
    expect(tiles[1].classList.contains("full-chart")).toBe(true);
    setFullChart(null);

    const to = vi.spyOn(window, "scrollTo").mockImplementation((() => {}) as any);
    vi.stubGlobal("scrollY", 500);
    toggleFullChart(cv(0));
    expect(to).toHaveBeenLastCalledWith(0, 0);
    toggleFullChart(cv(0));
    expect(to).toHaveBeenLastCalledWith(0, 500);
    vi.stubGlobal("scrollY", 0);
    to.mockRestore();
  });

  it("F fills a narrow window too, where the panel has no button for it, and Escape ends it", async () => {
    server([["My2x2", BUILT_INS["CHARTS 2x2"]]]);
    const root = await open("/?layout=My2x2");
    const chart = root.querySelector(".ws-grid > section.wpanel.area-chart") as HTMLElement;
    const max = chart.querySelector("button.wp-max") as HTMLButtonElement;
    max.style.display = "none";
    toggleFullChart(chart.querySelector(".cv") as HTMLElement);
    lockBtn(root).click();
    await settle();
    expect(chart.classList.contains("full-chart")).toBe(true);
    // Made wide meanwhile: Escape still ends it.
    max.style.display = "";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(chart.classList.contains("full-chart")).toBe(false);
  });

  it("stops hidden panel reads and excludes them from budget projections while maximized, then restarts reads on restore", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const maxBudgetLay = {
      version: 2,
      cols: ["1fr", "1fr"],
      rows: ["1fr", "1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 3 } }] },
        { id: "a3", col: 1, row: 2, active: 0, tabs: [{ id: "t1", panel: "chart", link: "desk", state: { symbol: "SPY", range: "1D", size: "1m" } }] },
        { id: "a4", col: 2, row: 2, active: 0, tabs: [{ id: "t1", panel: "news", link: "1", state: { filter: "fed" } }] },
      ],
    };
    const srv = server([["MaxBudget", maxBudgetLay]]);
    const root = await open("/?layout=MaxBudget&symbol=SPY");

    const panelReadCount = () =>
      srv.calls.filter(
        (c) =>
          c.startsWith("GET /api/quotes") ||
          c.startsWith("GET /api/market/bars") ||
          c.startsWith("GET /api/news") ||
          c.startsWith("GET /api/schwab/"),
      ).length;

    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 5/30");

    const a1 = root.querySelector('[data-area="a1"]') as HTMLElement;
    const maxBtn = a1.querySelector("button.wp-max") as HTMLButtonElement;
    maxBtn.click();
    await settle();

    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 0/30");
    const tipWhileMax = root.querySelector(".ws-budget-wrap .hint-tip")?.textContent ?? "";
    expect(tipWhileMax).toContain("paused while another panel is maximized");

    const readsAtMaxStart = panelReadCount();
    window.dispatchEvent(new CustomEvent("station:symbol", { detail: "QQQ" }));
    await vi.advanceTimersByTimeAsync(120_000);
    await settle();
    expect(panelReadCount()).toBe(readsAtMaxStart);

    maxBtn.click();
    await settle();
    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 5/30");
    const readsAfterRestore = panelReadCount();
    expect(readsAfterRestore).toBeGreaterThan(readsAtMaxStart);

    await vi.advanceTimersByTimeAsync(16_000);
    await settle();
    expect(panelReadCount()).toBeGreaterThan(readsAfterRestore);
  });

  it("keeps DESK responsive without .ws-lay when locked, blocks GRID/Sync while locked, and persists DESK lock state", async () => {
    server();
    const root = await open("/?layout=DESK");
    const grid = () => root.querySelector(".ws-grid") as HTMLElement;
    expect(grid().classList.contains("ws-lay")).toBe(false);

    lockBtn(root).click();
    expect(lockBtn(root).textContent).toBe("🔒 LOCKED");
    expect(grid().classList.contains("ws-lay")).toBe(false);
    expect(grid().classList.contains("ws-locked")).toBe(true);
    expect(localStorage.getItem("ws.desk.locked")).toBe("1");

    // Blocking Sync & GRID while locked
    root.querySelector<HTMLButtonElement>(".ws-sync-btn")!.click();
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");
    root.querySelector(".ws-lsay")!.textContent = "";
    root.querySelector<HTMLButtonElement>(".ws-grid-btn")!.click();
    const twoChartsBtn = [...root.querySelectorAll<HTMLButtonElement>(".ws-grid-pop button")].find((b) => b.textContent?.includes("2 side by side"))!;
    twoChartsBtn.click();
    await settle();
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");

    // Reload preserves DESK locked state
    document.body.replaceChildren();
    const root2 = await open("/?layout=DESK");
    expect(lockBtn(root2).textContent).toBe("🔒 LOCKED");
    expect((root2.querySelector(".ws-grid") as HTMLElement).classList.contains("ws-lay")).toBe(false);
  });

  it("supports multiple independent color-synced groups (DUAL DESK) and per-panel symbol locking across broadcasts", async () => {
    const subs = new Map<string, Set<(m: any) => void>>();
    const posted: any[] = [];
    setBusFactory((name) => ({
      post: (m) => posted.push({ name, m }),
      on: (fn) => {
        if (!subs.has(name)) subs.set(name, new Set());
        subs.get(name)!.add(fn);
        return () => subs.get(name)!.delete(fn);
      },
    }));
    const deliver = (link: string, sym: string) =>
      [...(subs.get("jz.link") ?? [])].forEach((f) => f({ from: "remote-win", link, symbol: sym }));

    server();
    const root = await open("/?layout=DUAL%20DESK&symbol=SPY");
    const chart1 = root.querySelector('[data-area="a1"]') as HTMLElement;
    const l2_1 = root.querySelector('[data-area="a2"]') as HTMLElement;
    const chart2 = root.querySelector('[data-area="a4"]') as HTMLElement;
    const l2_2 = root.querySelector('[data-area="a5"]') as HTMLElement;

    // Blue link "2" broadcast updates Blue setup only
    deliver("2", "NVDA");
    await settle();
    expect(chart1.querySelector("#wp-chart")?.textContent).toContain("NVDA");
    expect(l2_1.querySelector("#wp-level2")?.textContent).toContain("NVDA");
    expect(chart2.querySelector("#wp-chart-2")?.textContent).toContain("SPY");
    expect(l2_2.querySelector("#wp-level2")?.textContent).toContain("SPY");

    // Green link "3" broadcast updates Green setup only
    deliver("3", "AMD");
    await settle();
    expect(chart2.querySelector("#wp-chart-2")?.textContent).toContain("AMD");
    expect(chart1.querySelector("#wp-chart")?.textContent).toContain("NVDA");

    // Lock chart1 symbol to NVDA via its header link chip -> subsequent Blue updates skip locked chart1
    chart1.querySelector<HTMLButtonElement>(".wp-link-chip")!.click();
    const pinBtn = [...document.querySelectorAll<HTMLButtonElement>(".wp-link-pop button")].find((b) => b.textContent?.includes("Lock to NVDA"))!;
    pinBtn.click();
    expect(chart1.querySelector(".wp-link-chip .wp-symlock-badge")?.textContent).toBe("🔒 NVDA");

    deliver("2", "TSLA");
    await settle();
    expect(chart1.querySelector("#wp-chart")?.textContent).toContain("NVDA");
    expect(l2_1.querySelector("#wp-level2")?.textContent).toContain("TSLA");
  });
});
