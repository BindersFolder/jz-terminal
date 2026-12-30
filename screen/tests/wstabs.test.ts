import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { workspace } from "../src/pages/workspace";
import { miniature } from "../src/pages/layoutlib";
import { setBusFactory } from "../src/windows";
import { BUILT_INS, readLayout } from "../src/layouts";
import { halfHours } from "./chartlibstub";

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
  lists: [
    { id: 1, name: "Bot 1", items: [{ symbol: "GLDM", kind: "fund" }] },
    { id: 3, name: "Mine", items: [{ symbol: "SPY", kind: "stock" }, { symbol: "NVDA", kind: "stock" }] },
  ],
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
      return ok({ symbol: u.get("symbol"), bars: /[?&]size=1d(&|$)/.test(path) ? weekdays() : halfHours(), src: "made-up bars", read_at_utc: "2026-12-01T16:00:00Z", session: { day: "2026-12-01", trading: true, close: "16:00" } });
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
  return { calls, kept };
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

const realSetInterval = globalThis.setInterval;
const realSetTimeout = globalThis.setTimeout;
const pageTimers: { interval: unknown[]; timeout: unknown[] } = { interval: [], timeout: [] };
beforeEach(() => {
  setBusFactory(null);
  globalThis.setInterval = ((...a: Parameters<typeof setInterval>) => {
    const h = realSetInterval(...a);
    pageTimers.interval.push(h);
    return h;
  }) as typeof setInterval;
  globalThis.setTimeout = ((...a: Parameters<typeof setTimeout>) => {
    const h = realSetTimeout(...a);
    pageTimers.timeout.push(h);
    return h;
  }) as typeof setTimeout;
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
  globalThis.setInterval = realSetInterval;
  globalThis.setTimeout = realSetTimeout;
  for (const h of pageTimers.interval) clearInterval(h as ReturnType<typeof setInterval>);
  for (const h of pageTimers.timeout) clearTimeout(h as ReturnType<typeof setTimeout>);
  pageTimers.interval = [];
  pageTimers.timeout = [];
  document.body.replaceChildren();
  localStorage.clear();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

const MULTI = {
  version: 2,
  cols: ["260px", "1fr"],
  rows: ["1fr"],
  areas: [
    {
      id: "a1",
      col: 1,
      row: 1,
      active: 0,
      tabs: [
        { id: "t1", panel: "watchlist", link: "1", state: { list: 3 } },
        { id: "t2", panel: "books", link: "desk", state: {} },
      ],
    },
    {
      id: "a2",
      col: 2,
      row: 1,
      active: 0,
      tabs: [
        { id: "t1", panel: "chart", link: "1", state: { symbol: "NVDA", range: "1Y", size: "1D" } },
        { id: "t2", panel: "news", link: "1", state: { filter: "fed", symbol: "NVDA" } },
        { id: "t3", panel: "orders", link: "1", state: {} },
      ],
    },
  ],
};

describe("tab groups inside an area", () => {
  it("single-tab areas render zero extra tab chrome; multi-tab areas render tabs, switch cleanly without dirtying, and restore from the address", async () => {
    server([["Tabbed", MULTI]]);
    const desk = await open("/");
    expect(desk.querySelectorAll(".wp-tabs").length).toBe(0);
    document.body.replaceChildren();

    const root = await open("/?layout=Tabbed");
    expect(root.querySelector(".ws-lname")?.textContent).toBe("Tabbed");
    const areas = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    expect(areas.length).toBe(2);
    const tabs2 = [...areas[1].querySelectorAll<HTMLButtonElement>("button.wp-tab")];
    expect(tabs2.map((b) => b.textContent)).toEqual(["CHART · NVDA", "NEWS · NVDA", "ORDERS AND POSITIONS"]);
    expect(tabs2.map((b) => b.getAttribute("aria-selected"))).toEqual(["true", "false", "false"]);

    tabs2[0].focus();
    areas[1].querySelector(".wp-tabs")!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(document.activeElement).toBe(tabs2[1]);
    areas[1].querySelector(".wp-tabs")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();

    expect(root.querySelector(".ws-lname")?.textContent).toBe("Tabbed");
    const p = new URLSearchParams(location.search);
    expect(p.get("a2")).toBe("@1:fed~NVDA");
    const savedUrl = location.pathname + location.search;

    document.body.replaceChildren();
    const reopened = await open(savedUrl);
    const reopenedArea2 = reopened.querySelectorAll(".ws-grid > section.wpanel")[1] as HTMLElement;
    expect(reopenedArea2.classList.contains("area-news")).toBe(true);
    expect(reopenedArea2.querySelector('button.wp-tab[aria-selected="true"]')?.textContent).toBe("NEWS · NVDA");
  });

  it("stops timers on inactive tabs and restores saved state when switched back", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const srv = server([["Tabbed", MULTI]]);
    const root = await open("/?layout=Tabbed");
    const quoteCalls = () => srv.calls.filter((c) => c.startsWith("GET /api/quotes")).length;
    const initialQuotes = quoteCalls();
    expect(initialQuotes).toBeGreaterThanOrEqual(1);

    const area1 = root.querySelectorAll(".ws-grid > section.wpanel")[0] as HTMLElement;
    area1.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    const afterSwitch = quoteCalls();

    await vi.advanceTimersByTimeAsync(60_000);
    await settle();
    expect(quoteCalls()).toBe(afterSwitch);

    const area1Now = root.querySelectorAll(".ws-grid > section.wpanel")[0] as HTMLElement;
    area1Now.querySelectorAll<HTMLButtonElement>("button.wp-tab")[0].click();
    await settle();
    const restored = root.querySelectorAll(".ws-grid > section.wpanel")[0] as HTMLElement;
    expect((restored.querySelector("select") as HTMLSelectElement).value).toBe("3");
  });

  it("adding and closing tabs marks the layout unsaved, strips tab bar at 1 tab, and never closes the last panel", async () => {
    const onePanel = {
      version: 2,
      cols: ["1fr"],
      rows: ["1fr"],
      areas: [{ id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] }],
    };
    server([["Solo", onePanel]]);
    const root = await open("/?layout=Solo");
    expect(root.querySelector(".ws-lname")?.textContent).toBe("Solo");

    const panel = root.querySelector("section.wpanel") as HTMLElement;
    (panel.querySelector(".wp-menu") as HTMLButtonElement).click();
    const addTabMenu = [...panel.querySelectorAll(".wp-pop button")].find((b) => b.textContent === "Add tab…") as HTMLButtonElement;
    addTabMenu.click();
    const addAsTab = [...document.querySelectorAll(".cat-dialog button")].find((b) => b.textContent === "Add as tab") as HTMLButtonElement;
    addAsTab.click();
    await settle();
    expect(root.querySelector(".ws-lname")?.textContent).toBe("Solo •");
    expect(root.querySelectorAll("button.wp-tab").length).toBe(2);

    const tab0 = root.querySelectorAll<HTMLButtonElement>("button.wp-tab")[0];
    tab0.dispatchEvent(new MouseEvent("auxclick", { button: 1, bubbles: true }));
    await settle();
    expect(root.querySelectorAll(".wp-tabs").length).toBe(0);
    expect(root.querySelectorAll("section.wpanel").length).toBe(1);
    const last = root.querySelector("section.wpanel") as HTMLElement;
    (last.querySelector(".wp-menu") as HTMLButtonElement).click();
    expect([...last.querySelectorAll(".wp-pop button")].some((b) => b.textContent?.startsWith("Close"))).toBe(false);
  });

  it("refuses switching or closing tabs on an area while its active chart holds an open order box", async () => {
    server([["Tabbed", MULTI]]);
    const root = await open("/?layout=Tabbed");
    const area2 = root.querySelectorAll(".ws-grid > section.wpanel")[1] as HTMLElement;
    (area2.querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    const box = area2.querySelector("aside.obox") as HTMLElement;
    expect(box.hidden).toBe(false);

    area2.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("An order box is open on this chart: close it first.");
    expect(box.isConnected && !box.hidden).toBe(true);

    area2.querySelectorAll<HTMLButtonElement>("button.wp-tab-x")[0].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("An order box is open: close it first.");
    expect(box.isConnected && !box.hidden).toBe(true);

    const area1 = root.querySelectorAll(".ws-grid > section.wpanel")[0] as HTMLElement;
    area1.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect((root.querySelectorAll(".ws-grid > section.wpanel")[0] as HTMLElement).classList.contains("area-books")).toBe(true);
    expect(box.isConnected && !box.hidden).toBe(true);
  });

  it("draws active tab name +N in the Layout Library miniature for multi-tab areas", () => {
    const parsed = readLayout(MULTI);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    const mini = miniature(parsed.doc);
    const boxes = [...mini.querySelectorAll(".lib-box")].map((b) => b.textContent);
    expect(boxes).toEqual(["WATCHLIST +1", "CHART +2"]);
    expect(mini.getAttribute("aria-label")).toBe("5 panels");

    const single = miniature(BUILT_INS.DAY);
    expect([...single.querySelectorAll(".lib-box")].map((b) => b.textContent)).toEqual([
      "WATCHLIST",
      "CHART",
      "ORDER ENTRY",
      "QUOTES",
      "ORDERS AND POSITIONS",
      "ASKJ",
      "LEVEL 2",
      "QUICK TRADE",
    ]);
  });
});
