import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { workspace } from "../src/pages/workspace";
import { setBusFactory } from "../src/windows";
import { checkPanelBudget, projectWorkspaceBudget, validateActivePanelsBudget } from "../src/layouts";
import { session } from "./schwabstub";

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
  lists: [{ id: 3, name: "Mine", items: [{ symbol: "SPY", kind: "stock" }, { symbol: "NVDA", kind: "stock" }] }],
};
const CLAUDE = { ready: true, messages: [], tool_calls: [], drafts: [], spent_today: 0, cap: 5, budget_pct: 0 };

function server(saved: [string, any][] = [], dataBudget?: any) {
  const calls: string[] = [];
  const kept = new Map<string, any>(saved);
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    calls.push(`${m} ${path}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path === "/api/data-budget") {
      return dataBudget ? ok(typeof dataBudget === "function" ? dataBudget() : dataBudget) : ok({ error: "not mocked" }, 404);
    }
    if (path === "/api/layouts" && m === "GET") {
      return ok({ layouts: [...kept].map(([name, body]) => ({ name, version: body.version ?? 2, body })), marks: { starred: [], hidden: [] } });
    }
    if (path === "/api/layouts" && m === "POST") {
      const body = JSON.parse(String(init.body));
      kept.set(body.name, body.body);
      return ok({ layout: { name: body.name, body: body.body } });
    }
    if (path.startsWith("/api/schwab/chart")) {
      return ok({ signed_in: Boolean(dataBudget?.schwab?.signed_in), offers: [], words: null });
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

const btn = (host: ParentNode, words: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;

beforeEach(() => setBusFactory(null));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  delete (document as any).hidden;
  document.body.replaceChildren();
  localStorage.clear();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

describe("screen data-budget projection, deduplication, pill, and '?' breakdown", () => {
  it("deduplicates identical symbol+source+range charts and batched Schwab quotes, and counts 0 projected reads when hidden", () => {
    const twoSame = projectWorkspaceBudget(
      [
        { areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
        { areaId: "a2", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
      ],
      { schwabSignedIn: true },
    );
    expect(twoSame.schwab.projected).toBe(43);

    const twoDiff = projectWorkspaceBudget(
      [
        { areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
        { areaId: "a2", panel: "chart", state: { symbol: "NVDA", range: "1Y", size: "1D" } },
      ],
      { schwabSignedIn: true },
    );
    expect(twoDiff.schwab.projected).toBe(46);

    const hidden = projectWorkspaceBudget(
      [{ areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } }],
      { schwabSignedIn: true },
      null,
      true,
    );
    expect(hidden.schwab.projected).toBe(0);
    expect(hidden.schwab.used).toBe(0);
  });

  it("renders BUDGET pill with HIGH (>= 80%) and FULL (>= 100%) words and '?' breakdown from /api/data-budget", async () => {
    const budgetPayload = {
      schwab: {
        signed_in: true,
        cooling: "Schwab answered 429 at 14:00:00 UTC: reads besides the chart's quote wait 45 s more",
        own_limit: 93,
        ticket_reserved: 18,
        panel_ceiling: 75,
        used: 62,
        bars_used: 8,
        bars_limit: 10,
        rest_used: 14,
        rest_limit: 25,
        quote_used: 40,
        quote_room: 40,
        scanner_used: 0,
        scanner_limit: 12,
      },
      ibkr: { used: 30, panel_ceiling: 30, quiet: true },
      webull: { configured: false, http_used: 0, http_limit: 300, panel_ceiling: 300, stream_connected: false },
      webull_scanner: { scanner_used: 1, scanner_limit: 1 },
    };
    server([], budgetPayload);
    const root = await open("/?layout=TRADE&symbol=SPY");

    const pill = root.querySelector(".ws-budget") as HTMLElement;
    expect(pill.textContent).toBe("BUDGET: SCHWAB 62/75 HIGH · IBKR 30/30 FULL");
    expect(pill.querySelector(".ws-bseg.high")?.textContent).toBe("SCHWAB 62/75 HIGH");
    expect(pill.querySelector(".ws-bseg.full")?.textContent).toBe("IBKR 30/30 FULL");
    expect(pill.dataset.odd).toBe("budget full");

    const helpBtn = root.querySelector('.ws-budget-wrap button[aria-label="Explain the data budget"]') as HTMLButtonElement;
    expect(helpBtn).not.toBeNull();
    helpBtn.click();
    const tipText = root.querySelector(".ws-budget-wrap .hint-tip")?.textContent ?? "";
    expect(tipText).toContain("18/min kept aside for orders");
    expect(tipText).toContain("429 cooldown");
    expect(tipText).toContain("Gateway quiet window (8:20–9:35 am NY)");
    expect(tipText).toContain("Active panel reads:");
    expect(tipText).toContain("Webull scanner: 1/1 reads/min (gainers, losers).");
  });
});

describe("over-budget layout pausing, Resume, and Show here enforcement", () => {
  it("mounts priority panels up to ceiling, pauses excess panels without fetching their bars, refuses Show here over budget, and resumes when room frees", async () => {
    const SYMS = ["S1", "S2", "S3", "S4", "S5", "S6", "S7", "S8", "S9", "S10", "S11", "S12"];
    const twelvePlusBooks = {
      version: 2,
      cols: ["1fr", "1fr", "1fr", "1fr", "1fr"],
      rows: ["1fr", "1fr", "1fr"],
      areas: [
        ...SYMS.map((sym, i) => ({
          id: `a${i + 1}`,
          col: (i % 5) + 1,
          row: Math.floor(i / 5) + 1,
          active: 0,
          tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: sym, range: "1Y", size: "1D" } }],
        })),
        { id: "a13", col: 3, row: 3, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] },
      ],
    };
    const srv = server([["TwelveIbkr", twelvePlusBooks]]);
    const root = await open("/?layout=TwelveIbkr&symbol=NFLX");

    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 30/30 FULL");

    const pausedPanels = [...root.querySelectorAll("section.ws-paused-panel")] as HTMLElement[];
    expect(pausedPanels.length).toBe(2);
    expect(pausedPanels.map((p) => p.dataset.area)).toEqual(["a11", "a12"]);
    expect(pausedPanels[0].querySelector(".ws-paused-msg")?.textContent).toBe("Paused: IBKR data budget full");
    expect((root.querySelector('[data-area="a13"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);

    const barSymbols = srv.calls
      .filter((c) => c.startsWith("GET /api/market/bars?"))
      .map((c) => new URL(c.slice(4), "http://x").searchParams.get("symbol"));
    expect(barSymbols).toContain("S1");
    expect(barSymbols).toContain("S10");
    expect(barSymbols).not.toContain("S11");
    expect(barSymbols).not.toContain("S12");

    const a13 = root.querySelector('[data-area="a13"]') as HTMLElement;
    (a13.querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(a13.querySelector(".wp-pop")!, "CHART").click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");

    (pausedPanels[0].querySelector("button.ws-resume-btn") as HTMLButtonElement).click();
    await settle();
    expect(pausedPanels[0].querySelector(".ws-paused-say")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");

    const a10 = root.querySelector('[data-area="a10"]') as HTMLElement;
    (a10.querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(a10.querySelector(".wp-pop")!, "Close panel").click();
    await settle();
    const pill = root.querySelector<HTMLElement>(".ws-budget")!;
    expect(pill.textContent).toContain("IBKR 27/30 HIGH");
    expect([pill.dataset.odd, pill.dataset.oddWarn], "said on the top bar's dots too").toEqual(["budget high", "1"]);

    const nowA11 = root.querySelector('[data-area="a11"]') as HTMLElement;
    (nowA11.querySelector("button.ws-resume-btn") as HTMLButtonElement).click();
    await settle();

    expect(root.querySelectorAll("section.ws-paused-panel").length).toBe(1);
    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 30/30 FULL");
    const afterSymbols = srv.calls
      .filter((c) => c.startsWith("GET /api/market/bars?"))
      .map((c) => new URL(c.slice(4), "http://x").searchParams.get("symbol"));
    expect(afterSymbols).toContain("S11");
    expect(afterSymbols).not.toContain("S12");
  });

  it("refuses adding or resuming a 3-read chart at 29/30 server usage with a zero-cost active panel while allowing shared reads", async () => {
    const srv29 = { ibkr: { used: 29, panel_ceiling: 30, quiet: false } };
    expect(
      checkPanelBudget(
        [{ areaId: "a1", panel: "books", state: {} }],
        { panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
        {},
        srv29,
      ),
    ).toBe("IBKR budget full (32 / 30 reads/min): pause or close a panel first.");

    expect(
      checkPanelBudget(
        [{ areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } }],
        { panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
        {},
        srv29,
      ),
    ).toBeNull();

    let ibkrUsed = 29;
    const booksAndTwo = {
      version: 2,
      cols: ["1fr", "1fr", "1fr", "1fr"],
      rows: ["1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "QQQ", range: "1Y", size: "1D" } }] },
        { id: "a3", col: 3, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "SPY", range: "1Y", size: "1D" } }] },
        { id: "a4", col: 4, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "SPY", range: "1Y", size: "1D" } }] },
      ],
    };
    server([["SubCeiling", booksAndTwo]], () => ({
      ibkr: { used: ibkrUsed, panel_ceiling: 30, quiet: false },
    }));
    const root = await open("/?layout=SubCeiling&symbol=NVDA");

    expect((root.querySelector('[data-area="a1"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);
    // The first chart always opens, whatever was read before.
    expect((root.querySelector('[data-area="a2"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);
    expect((root.querySelector('[data-area="a3"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(true);
    expect((root.querySelector('[data-area="a4"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(true);

    const a1 = root.querySelector('[data-area="a1"]') as HTMLElement;
    (a1.querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(a1.querySelector(".wp-pop")!, "CHART").click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("IBKR budget full (32 / 30 reads/min): pause or close a panel first.");

    const a3 = root.querySelector('[data-area="a3"]') as HTMLElement;
    (a3.querySelector("button.ws-resume-btn") as HTMLButtonElement).click();
    await settle();
    expect(a3.querySelector(".ws-paused-say")?.textContent).toBe("IBKR budget full (32 / 30 reads/min): pause or close a panel first.");

    ibkrUsed = 27;
    (a3.querySelector("button.ws-resume-btn") as HTMLButtonElement).click();
    await settle();
    expect((root.querySelector('[data-area="a3"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);

    ibkrUsed = 29;
    const a4 = root.querySelector('[data-area="a4"]') as HTMLElement;
    (a4.querySelector("button.ws-resume-btn") as HTMLButtonElement).click();
    await settle();
    expect((root.querySelector('[data-area="a4"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);
  });

  it("a page opened while Schwab's and Webull's shares are used up shows every chart, and only says that they are", async () => {
    const at = (id: string, col: number, symbol: string, source: string) => ({
      id, col, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol, range: "1D", size: "1m", source } }],
    });
    const three = { version: 2, cols: ["1fr", "1fr", "1fr"], rows: ["1fr"], areas: [at("a1", 1, "CTSO", "schwab"), at("a2", 2, "SPY", "schwab"), at("a3", 3, "QQQ", "webull")] };
    server([["Clicked", three]], () => ({
      schwab: { signed_in: true, used: 90, panel_ceiling: 75, scanner_used: 20 },
      webull: { used: 90, panel_ceiling: 60 },
      ibkr: { used: 0, panel_ceiling: 30, quiet: false },
    }));
    const root = await open("/?layout=Clicked&symbol=CTSO");
    expect(root.querySelectorAll("section.ws-paused-panel").length).toBe(0);
    expect(root.querySelectorAll("[data-area] .cv-foot").length).toBe(3);
    expect(root.querySelector(".ws-budget")?.textContent).toContain("FULL");
  });

  it("validates final active-panel set on tab switch, Show here inactive activation, and drag-split out of a multi-tab area", async () => {
    const SYMS = ["S1", "S2", "S3", "S4", "S5", "S6", "S7", "S8", "S9", "S10"];
    const multiAtCeiling = {
      version: 2,
      cols: ["1fr", "1fr", "1fr", "1fr"],
      rows: ["1fr", "1fr", "1fr"],
      areas: [
        {
          id: "a1",
          col: 1,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "books", link: "desk", state: {} },
            { id: "t2", panel: "chart", link: "none", state: { symbol: "S11", range: "1Y", size: "1D" } },
          ],
        },
        {
          id: "a2",
          col: 2,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "orders", link: "1", state: {} },
            { id: "t2", panel: "watchlist", link: "1", state: { list: 3 } },
          ],
        },
        ...SYMS.map((sym, i) => ({
          id: `a${i + 3}`,
          col: ((i + 2) % 4) + 1,
          row: Math.floor((i + 2) / 4) + 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "chart", link: "none", state: { symbol: sym, range: "1Y", size: "1D" } },
            ...(i === 0 ? [{ id: "t2", panel: "chart", link: "none", state: { symbol: "S12", range: "1Y", size: "1D" } }] : []),
          ],
        })),
      ],
    };
    const srv = server([["MultiCeiling", multiAtCeiling]]);
    const root = await open("/?layout=MultiCeiling&symbol=NFLX");
    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 30/30 FULL");

    const fetchedSymbols = () =>
      srv.calls
        .filter((c) => c.startsWith("GET /api/market/bars?"))
        .map((c) => new URL(c.slice(4), "http://x").searchParams.get("symbol"));

    const a1 = root.querySelector('[data-area="a1"]') as HTMLElement;
    a1.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");
    expect((root.querySelector('[data-area="a1"]') as HTMLElement).classList.contains("area-books")).toBe(true);
    expect(fetchedSymbols()).not.toContain("S11");

    root.querySelector(".ws-lsay")!.textContent = "";
    const a3 = root.querySelector('[data-area="a3"]') as HTMLElement;
    a3.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("");
    expect(fetchedSymbols()).toContain("S12");

    const quoteCallsBefore = srv.calls.filter((c) => c.startsWith("GET /api/quotes")).length;
    const nowA1 = root.querySelector('[data-area="a1"]') as HTMLElement;
    (nowA1.querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(nowA1.querySelector(".wp-pop")!, "WATCHLIST").click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("IBKR budget full (32 / 30 reads/min): pause or close a panel first.");
    expect((root.querySelector('[data-area="a1"]') as HTMLElement).classList.contains("area-books")).toBe(true);
    expect(srv.calls.filter((c) => c.startsWith("GET /api/quotes")).length).toBe(quoteCallsBefore);

    root.querySelector(".ws-lsay")!.textContent = "";
    const a1ChartTab = (root.querySelector('[data-area="a1"]') as HTMLElement).querySelectorAll<HTMLButtonElement>("button.wp-tab")[1];
    const a2 = root.querySelector('[data-area="a2"]') as HTMLElement;
    a1ChartTab.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 40, clientY: 40 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 70, clientY: 40 }));
    a2.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 70, clientY: 40 }));
    const dockRight = a2.querySelector('[data-dock-zone="right"]') as HTMLElement;
    dockRight.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 70, clientY: 40 }));
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(12);
    expect(fetchedSymbols()).not.toContain("S11");
  });

  it("charges newly introduced dedup keys on same-cost Add tab / tab switch at 29/30 and on full layout replacement", async () => {
    const srvIbkr29 = { ibkr: { used: 29, panel_ceiling: 30, quiet: false } };
    expect(
      validateActivePanelsBudget(
        [{ areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } }],
        [{ areaId: "a1", panel: "chart", state: { symbol: "QQQ", range: "1Y", size: "1D" } }],
        {},
        srvIbkr29,
      )?.reason,
    ).toBe("IBKR budget full (32 / 30 reads/min): pause or close a panel first.");

    expect(
      validateActivePanelsBudget(
        [{ areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } }],
        [{ areaId: "a1", panel: "chart", state: { symbol: "QQQ", range: "1Y", size: "1D" } }],
        { schwabSignedIn: true },
        { schwab: { signed_in: true, used: 73, panel_ceiling: 75 } },
      ),
    ).toBeNull();

    let ibkrUsed = 0;
    const spyAndQqqTabs = {
      version: 2,
      cols: ["1fr", "1fr"],
      rows: ["1fr"],
      areas: [
        {
          id: "a1",
          col: 1,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "chart", link: "none", state: { symbol: "SPY", range: "1Y", size: "1D" } },
            { id: "t2", panel: "chart", link: "none", state: { symbol: "QQQ", range: "1Y", size: "1D" } },
          ],
        },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] },
      ],
    };
    const oldSet = {
      version: 2,
      cols: ["1fr", "1fr", "1fr"],
      rows: ["1fr"],
      areas: ["S1", "S2", "S3"].map((sym, i) => ({
        id: `a${i + 1}`,
        col: i + 1,
        row: 1,
        active: 0,
        tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: sym, range: "1Y", size: "1D" } }],
      })),
    };
    const newSet = {
      version: 2,
      cols: ["1fr", "1fr", "1fr", "1fr", "1fr"],
      rows: ["1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "Q1", range: "1Y", size: "1D" } }] },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "Q1", range: "1Y", size: "1D" } }] },
        { id: "a3", col: 3, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "Q2", range: "1Y", size: "1D" } }] },
        { id: "a4", col: 4, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "Q3", range: "1Y", size: "1D" } }] },
        { id: "a5", col: 5, row: 1, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] },
      ],
    };

    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const srv = server(
      [
        ["SpyQqq", spyAndQqqTabs],
        ["OldSet", oldSet],
        ["NewSet", newSet],
      ],
      () => ({ ibkr: { used: ibkrUsed, panel_ceiling: 30, quiet: false } }),
    );

    const root = await open("/?layout=SpyQqq&symbol=AMD");
    const fetchedSymbols = () =>
      srv.calls
        .filter((c) => c.startsWith("GET /api/market/bars?"))
        .map((c) => new URL(c.slice(4), "http://x").searchParams.get("symbol"));
    expect(fetchedSymbols()).toContain("SPY");
    expect(fetchedSymbols()).not.toContain("QQQ");

    ibkrUsed = 29;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 29/30 HIGH");

    const a1 = root.querySelector('[data-area="a1"]') as HTMLElement;
    a1.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("IBKR budget full (32 / 30 reads/min): pause or close a panel first.");
    expect(a1.querySelector("#wp-chart")?.textContent).toContain("SPY");
    expect(fetchedSymbols()).not.toContain("QQQ");

    (a1.querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(a1.querySelector(".wp-pop")!, "Add tab…").click();
    const cat = document.querySelector(".cat-dialog") as HTMLElement;
    expect(cat).not.toBeNull();
    (cat.querySelector('[data-panel-id="chart"]') as HTMLButtonElement).click();
    expect(cat.querySelector(".cat-reason")?.textContent).toBe("IBKR budget full (32 / 30 reads/min): pause or close a panel first.");
    expect(btn(cat, "Add as tab").disabled).toBe(true);
    (cat.querySelector('button[aria-label="Close"]') as HTMLButtonElement).click();
    expect(fetchedSymbols()).not.toContain("AMD");

    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "OldSet", say: () => {} } }));
    await settle();
    // All but its first chart.
    expect(root.querySelectorAll("section.ws-paused-panel").length).toBe(2);

    ibkrUsed = 0;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "SWING", say: () => {} } }));
    await settle();
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "OldSet", say: () => {} } }));
    await settle();
    expect(root.querySelectorAll("section.ws-paused-panel").length).toBe(0);

    ibkrUsed = 27;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();

    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "NewSet", say: () => {} } }));
    await settle();

    const pausedIds = [...root.querySelectorAll<HTMLElement>("section.ws-paused-panel")].map((p) => p.dataset.area);
    expect(pausedIds).toEqual(["a3", "a4"]);
    expect((root.querySelector('[data-area="a1"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);
    expect((root.querySelector('[data-area="a2"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);
    expect((root.querySelector('[data-area="a5"]') as HTMLElement).classList.contains("ws-paused-panel")).toBe(false);
    expect(fetchedSymbols()).toContain("Q1");
    expect(fetchedSymbols()).not.toContain("Q2");
    expect(fetchedSymbols()).not.toContain("Q3");
  });

  it("does not recharge a candidate key shared with another mounted area at cap, and conservatively refuses sole-copy same-key replacement at cap", async () => {
    expect(
      validateActivePanelsBudget(
        [{ areaId: "a2", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } }],
        [
          { areaId: "a2", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
          { areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
        ],
        {},
        { ibkr: { used: 30, panel_ceiling: 30, quiet: false } },
      ),
    ).toBeNull();

    expect(
      validateActivePanelsBudget(
        [{ areaId: "a2", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D", ext: false } }],
        [
          { areaId: "a2", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D", ext: false } },
          { areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D", ext: false } },
        ],
        { schwabSignedIn: true },
        { schwab: { signed_in: true, used: 75, panel_ceiling: 75 } },
      ),
    ).toBeNull();

    expect(
      validateActivePanelsBudget(
        [{ areaId: "a2", panel: "books", state: {} }],
        [
          { areaId: "a2", panel: "books", state: {} },
          { areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
        ],
        {},
        { ibkr: { used: 27, panel_ceiling: 30, quiet: false } },
      ),
    ).toBeNull();

    expect(
      validateActivePanelsBudget(
        [{ areaId: "a2", panel: "books", state: {} }],
        [
          { areaId: "a2", panel: "books", state: {} },
          { areaId: "a1", panel: "chart", state: { symbol: "SPY", range: "1Y", size: "1D" } },
        ],
        {},
        { ibkr: { used: 30, panel_ceiling: 30, quiet: false } },
      )?.reason,
    ).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");

    let ibkrUsed = 0;
    const sharedAcrossAreas = {
      version: 2,
      cols: ["1fr", "1fr"],
      rows: ["1fr"],
      areas: [
        {
          id: "a1",
          col: 1,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "books", link: "desk", state: {} },
            { id: "t2", panel: "chart", link: "none", state: { symbol: "SPY", range: "1D", size: "1m" } },
          ],
        },
        {
          id: "a2",
          col: 2,
          row: 1,
          active: 0,
          tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: "SPY", range: "1D", size: "1m" } }],
        },
      ],
    };
    const soleCopyInArea = {
      version: 2,
      cols: ["1fr", "1fr"],
      rows: ["1fr"],
      areas: [
        {
          id: "a1",
          col: 1,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "chart", link: "none", state: { symbol: "SPY", range: "1Y", size: "1D" } },
            { id: "t2", panel: "chart", link: "none", state: { symbol: "SPY", range: "1Y", size: "1D" } },
          ],
        },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] },
      ],
    };

    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    server(
      [
        ["SharedAcross", sharedAcrossAreas],
        ["SoleCopy", soleCopyInArea],
      ],
      () => ({ ibkr: { used: ibkrUsed, panel_ceiling: 30, quiet: false } }),
    );

    const root = await open("/?layout=SharedAcross&symbol=SPY");
    ibkrUsed = 30;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(root.querySelector(".ws-budget")?.textContent).toContain("IBKR 30/30 FULL");

    const a1Shared = root.querySelector('[data-area="a1"]') as HTMLElement;
    a1Shared.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("");
    expect((root.querySelector('[data-area="a1"]') as HTMLElement).classList.contains("area-chart")).toBe(true);

    const nowA1Shared = root.querySelector('[data-area="a1"]') as HTMLElement;
    (nowA1Shared.querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(nowA1Shared.querySelector(".wp-pop")!, "Add tab…").click();
    const catShared = document.querySelector(".cat-dialog") as HTMLElement;
    (catShared.querySelector('[data-panel-id="chart"]') as HTMLButtonElement).click();
    expect(btn(catShared, "Add as tab").disabled).toBe(false);
    btn(catShared, "Add as tab").click();
    await settle();
    expect((root.querySelector('[data-area="a1"]') as HTMLElement).querySelectorAll("button.wp-tab").length).toBe(3);

    ibkrUsed = 0;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "SoleCopy", say: () => {} } }));
    await settle();

    ibkrUsed = 27;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    const a1Sole = root.querySelector('[data-area="a1"]') as HTMLElement;
    a1Sole.querySelectorAll<HTMLButtonElement>("button.wp-tab")[1].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("");
    expect((root.querySelector('[data-area="a1"]') as HTMLElement).querySelectorAll("button.wp-tab")[1].getAttribute("aria-selected")).toBe("true");

    ibkrUsed = 30;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    const a1SoleAtCap = root.querySelector('[data-area="a1"]') as HTMLElement;
    a1SoleAtCap.querySelectorAll<HTMLButtonElement>("button.wp-tab")[0].click();
    await settle();
    expect(root.querySelector(".ws-lsay")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");
    expect(a1SoleAtCap.querySelectorAll("button.wp-tab")[1].getAttribute("aria-selected")).toBe("true");

    (a1SoleAtCap.querySelector(".wp-menu") as HTMLButtonElement).click();
    btn(a1SoleAtCap.querySelector(".wp-pop")!, "Add tab…").click();
    const catSole = document.querySelector(".cat-dialog") as HTMLElement;
    (catSole.querySelector('[data-panel-id="chart"]') as HTMLButtonElement).click();
    expect(catSole.querySelector(".cat-reason")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");
    expect(btn(catSole, "Add as tab").disabled).toBe(true);
    (catSole.querySelector('button[aria-label="Close"]') as HTMLButtonElement).click();
  });
});
