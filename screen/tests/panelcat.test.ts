import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { workspace } from "../src/pages/workspace";
import { CATALOG_ITEMS } from "../src/pages/panelcat";
import { setBusFactory } from "../src/windows";
import { PANEL_GROUPS } from "../src/layouts";
import { clearTimersAfterEach } from "./timers";
import { halfHours } from "./chartlibstub";

clearTimersAfterEach();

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
const LISTS = { lists: [{ id: 1, name: "Bot 1", items: [{ symbol: "GLDM", kind: "fund" }] }] };
const CLAUDE = { ready: true, messages: [], tool_calls: [], drafts: [], spent_today: 0, cap: 5, budget_pct: 0 };

function server(saved: [string, any][] = []) {
  const calls: string[] = [];
  const kept = new Map<string, any>(saved);
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path === "/api/layouts" && (init.method ?? "GET") === "GET") {
      return ok({ layouts: [...kept].map(([name, body]) => ({ name, version: body.version ?? 2, body })), marks: { starred: [], hidden: [] } });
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
  return calls;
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

beforeEach(() => setBusFactory(null));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.body.replaceChildren();
  localStorage.clear();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

const btn = (host: ParentNode, text: string) => [...host.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === text)!;

describe("the Add panel catalog", () => {
  it("lists all 5 collapsible accordion groups, omits excluded widgets, and renders every SAMPLE preview with zero fetches", () => {
    expect(PANEL_GROUPS).toEqual(["QUOTE", "TRADE", "STOCK", "GENERAL", "MARKET"]);
    for (const grp of PANEL_GROUPS) {
      expect(CATALOG_ITEMS.some((i) => i.group === grp), grp).toBe(true);
    }
    const allTitles = CATALOG_ITEMS.map((i) => i.title.toLowerCase()).join(" | ");
    for (const omitted of ["bond screener", "messages", "community", "vega", "banking", "classic trade", "ipo orders"]) {
      expect(allTitles).not.toContain(omitted);
    }
    const spy = vi.spyOn(globalThis, "fetch");
    for (const it of CATALOG_ITEMS) {
      const pv = it.preview();
      expect(pv.querySelector(".cat-sample")?.textContent, it.id).toBe("SAMPLE");
      expect(pv.querySelectorAll("img").length, it.id).toBe(0);
    }
    expect(spy).not.toHaveBeenCalled();
    spy.mockRestore();
  });

  it("searches across groups, '/' focuses search, accordions collapse/expand, and Add as tab / Add as split / Open in window work", async () => {
    const calls = server();
    const opened = vi.spyOn(window, "open").mockImplementation(() => null);
    const root = await open("/?layout=TRADE&symbol=NVDA");

    btn(root.querySelector(".ws-layout")!, "+ Add panel").click();
    const cat = document.querySelector(".cat-dialog") as HTMLElement;
    expect(cat).not.toBeNull();
    expect(cat.querySelectorAll(".cat-acc").length).toBe(5);

    const quoteHead = cat.querySelector('.cat-acc-head[data-group="QUOTE"]') as HTMLButtonElement;
    expect(quoteHead.getAttribute("aria-expanded")).toBe("true");
    quoteHead.click();
    expect((cat.querySelector('.cat-acc-head[data-group="QUOTE"]') as HTMLElement).getAttribute("aria-expanded")).toBe("false");
    expect((cat.querySelector(".cat-acc ul") as HTMLElement).hidden).toBe(true);
    quoteHead.click();
    expect((cat.querySelector(".cat-acc ul") as HTMLElement).hidden).toBe(false);

    (cat.querySelector(".cat-acc-head") as HTMLButtonElement).focus();
    cat.dispatchEvent(new KeyboardEvent("keydown", { key: "/", bubbles: true }));
    const search = cat.querySelector("input.cat-search") as HTMLInputElement;
    expect(document.activeElement).toBe(search);

    const beforeCalls = calls.length;
    search.value = "level 2";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    const visibleRows = [...cat.querySelectorAll(".cat-item-btn")];
    expect(visibleRows.map((b) => b.getAttribute("data-panel-id"))).toEqual(["level2", "ladder", "trade"]);
    expect(calls.length).toBe(beforeCalls);

    (cat.querySelector('[data-panel-id="level2"]') as HTMLButtonElement).click();
    expect(btn(cat, "Add as tab").disabled).toBe(false);
    expect(btn(cat, "Add as split").disabled).toBe(false);
    expect(btn(cat, "Open in window").disabled).toBe(false);

    (cat.querySelector('[data-panel-id="ladder"]') as HTMLButtonElement).click();
    expect(cat.querySelector(".cat-needs")?.textContent).toMatch(/^needs: /);
    expect(btn(cat, "Add as tab").disabled).toBe(true);
    expect(btn(cat, "Add as split").disabled).toBe(true);
    expect(btn(cat, "Open in window").disabled).toBe(true);

    search.value = "";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    (cat.querySelector('[data-panel-id="books"]') as HTMLButtonElement).click();
    expect(btn(cat, "Add as split").disabled).toBe(false);
    btn(cat, "Add as split").click();
    await settle();
    expect(document.querySelector(".cat-dialog")).toBeNull();
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(5);
    expect(root.querySelector(".ws-lname")?.textContent).toBe("TRADE •");

    btn(root.querySelector(".ws-layout")!, "+ Add panel").click();
    const cat2 = document.querySelector(".cat-dialog") as HTMLElement;
    (cat2.querySelector('[data-panel-id="chart"]') as HTMLButtonElement).click();
    btn(cat2, "Open in window").click();
    expect(opened).toHaveBeenCalledWith(expect.stringContaining("/w/chart?"), "_blank", expect.stringContaining("popup,width="));
    expect(document.querySelector(".cat-dialog")).toBeNull();
  });

  it("disables Add for single-instance panels already on screen with Jump to panel, refuses on full budget, and refuses while locked or order box open", async () => {
    const SYMS = ["SPY", "QQQ", "NVDA", "AMD", "AAPL", "MSFT", "META", "AMZN", "GOOG", "TSLA"];
    const tenCharts = {
      version: 2,
      cols: ["1fr", "1fr", "1fr", "1fr", "1fr"],
      rows: ["1fr", "1fr", "1fr"],
      areas: [
        {
          id: "a1",
          col: 1,
          row: 1,
          active: 0,
          tabs: [
            { id: "t0", panel: "books", link: "desk", state: {} },
            { id: "t1", panel: "news", link: "1", state: {} },
          ],
        },
        ...SYMS.map((sym, i) => ({
          id: `a${i + 2}`,
          col: ((i + 1) % 5) + 1,
          row: Math.floor((i + 1) / 5) + 1,
          active: 0,
          tabs: [{ id: "t1", panel: "chart", link: "1", state: { symbol: sym, range: "1Y", size: "1D" } }],
        })),
      ],
    };
    const lockedDoc = {
      version: 2,
      locked: true,
      cols: ["1fr"],
      rows: ["1fr"],
      areas: [{ id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "1", state: { symbol: "SPY" } }] }],
    };
    server([
      ["FullIbkr", tenCharts],
      ["LockedLay", lockedDoc],
    ]);

    const root = await open("/?layout=FullIbkr&symbol=NFLX");

    btn(root.querySelector(".ws-layout")!, "+ Add panel").click();
    const cat = document.querySelector(".cat-dialog") as HTMLElement;

    (cat.querySelector('[data-panel-id="chart"]') as HTMLButtonElement).click();
    expect(cat.querySelector(".cat-reason")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");
    expect(btn(cat, "Add as tab").disabled).toBe(true);
    expect(btn(cat, "Add as split").disabled).toBe(true);
    expect(btn(cat, "Open in window").disabled).toBe(true);

    (cat.querySelector('[data-panel-id="news"]') as HTMLButtonElement).click();
    expect(cat.querySelector(".cat-reason")?.textContent).toContain("Already on screen.");
    expect(btn(cat, "Add as tab").disabled).toBe(true);
    btn(cat, "Jump to panel").click();
    await settle();
    expect(document.querySelector(".cat-dialog")).toBeNull();
    expect((root.querySelectorAll(".ws-grid > section.wpanel")[0] as HTMLElement).classList.contains("area-news")).toBe(true);

    (root.querySelectorAll("section.area-chart")[0].querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    btn(root.querySelector(".ws-layout")!, "+ Add panel").click();
    expect(document.querySelector(".cat-dialog")).toBeNull();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("An order box is open: close it first.");

    document.body.replaceChildren();
    const rLocked = await open("/?layout=LockedLay");
    btn(rLocked.querySelector(".ws-layout")!, "+ Add panel").click();
    expect(document.querySelector(".cat-dialog")).toBeNull();
    expect(rLocked.querySelector(".ws-lsay")?.textContent).toBe("Layout is locked: unlock to change panels.");
  });
});
