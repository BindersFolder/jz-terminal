import { afterEach, describe, expect, it, vi } from "vitest";

const shown: string[] = [];
vi.mock("../src/chart", () => ({
  schwabStatus: async () => ({}),
  webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
  chartView: () => ({
    menus: document.createElement("span"),
    el: document.createElement("div"),
    show: async (s: string) => void shown.push(s),
    dispose() {},
  }),
}));

import { ALERT_SORTS, CHART_SIZES, chartState, tapeSvg, chimes, soundFor, soundChoice, setSoundChoice, SOUND_CHOICES, alertsUrl, scannerPage, scannerSwitch, scannerFloorsBox, scannerPanel, auditBody, tableBody, reversalLaneBody, headerRow, quoteBody, newsLaneBar, atrFilterBar, sortScannerRows, rowTier, COLUMNS, SORTS, TICKS, emptyWords, alertsBody, floatCell, newsCell, marks, burstWords, velocityCell, signed, usdCompact, spreadWords, OFF_WORDS, THIN_WORDS } from "../src/pages/scanner";
import { tradeLogPanel, gradeMonthView, rWords, scanFacts, holdWords, NO_SCAN } from "../src/pages/tradelog";
import { reportCardPanel } from "../src/pages/reportcard";
import { checklistPanel, DEFAULT_CHECKLIST_ITEMS } from "../src/pages/checklist";
import { positionAlertsPanel } from "../src/pages/watches";
import { PAGES, pageFor } from "../src/nav";

type Call = { method: string; path: string; body: any };
function answer(by: Record<string, unknown>) {
  const calls: Call[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init?.method ?? "GET", path, body: init?.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(by)
      .sort((a, b) => b.length - a.length)
      .find((k) => path.startsWith(k));
    const v = key ? by[key] : { error: "no such endpoint" };
    return new Response(JSON.stringify(typeof v === "function" ? (v as any)(path) : v), { status: key ? 200 : 404 });
  });
  return calls;
}
const settle = () => new Promise((r) => setTimeout(r, 0));
const flush = async () => {
  for (let i = 0; i < 6; i++) await settle();
};
afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
  shown.length = 0;
  history.replaceState(null, "", "/");
});

const row = (sym: string, rank: number, shown: string, group: string, extra: any = {}) => ({
  symbol: sym,
  rank,
  change_pct: 38.4,
  price: 6.42,
  relvol: 12.6,
  five_min_relvol: 9.4,
  prev_close: 4.64,
  high: 6.5,
  volume: 4.21e6,
  relvol_days: 50,
  float: { state: "known", shares: 8.1e6, as_of: "2026-12-01", source: "SEC" },
  rotation: { times: 0.5, at_least: false, may_be_stale: false, mark: 1 },
  news: { state: "found", headline: "x", source: "SEC", at: new Date().toISOString() },
  score: {
    shown,
    group,
    checks: [
      ["up", "pass"],
      ["rel_vol", "pass"],
      ["news", "pass"],
      ["price", "pass"],
      ["float", "pass"],
    ],
  },
  missing: [],
  print_stale: false,
  ...extra,
});

const TABLE = {
  on: true,
  preset: "5 PILLARS",
  thresholds: { up_min_pct: 10, relvol_min: 5, price_min: 2, price_max: 20, float_max: 2e7, hours: null },
  relvol_days: 50,
  read_at: new Date().toISOString(),
  nothing_meets: false,
  rows: [
    row("ABCD", 1, "5 / 5", "meets_all"),
    row("WXYZ", 2, "4 / 5 ?", "one_short", {
      news: { state: "not_checked", why: "no source asked" },
      float: { state: "unknown", why: "no SEC contact set" },
      score: {
        shown: "4 / 5 ?",
        group: "one_short",
        checks: [
          ["up", "pass"],
          ["rel_vol", "pass"],
          ["news", "unknown"],
          ["price", "pass"],
          ["float", "unknown"],
        ],
      },
      missing: ["news catalyst"],
    }),
    row("MNOP", 3, "2 / 5", "two_or_more", {
      news: { state: "none_found", source: "IBKR", asked_at: new Date().toISOString() },
      print_stale: true,
      score: {
        shown: "2 / 5",
        group: "two_or_more",
        checks: [
          ["up", "pass"],
          ["rel_vol", "fail"],
          ["news", "fail"],
          ["price", "pass"],
          ["float", "fail"],
        ],
      },
      missing: ["relative volume", "news catalyst", "float"],
    }),
  ],
  excluded_by_checklist: [{ symbol: "HIJK", line: "Chinese ADRs" }],
};

const QUOTE = (symbol: string, news: any, headlines: any[] = []) => ({
  on: true,
  symbol,
  in_table: true,
  row: TABLE.rows.find((r) => r.symbol === symbol),
  headlines,
  news,
  ran_before: null,
  halted: null,
});

describe("Scanner page", () => {
  it("is a page of its own in the nav", () => {
    expect(PAGES.map((p) => p.path)).toContain("/scanner");
    expect(pageFor("/scanner").name).toBe("Scanner");
  });

  it("off says so and draws no table", async () => {
    answer({ "/api/scanner/alerts": { on: false, kinds: [], alerts: [] }, "/api/scanner/quote": { on: false, symbol: "X" }, "/api/scanner": { on: false, preset: "5 PILLARS", thresholds: TABLE.thresholds, relvol_days: 50, rows: [] }, "/api/tradelog": { rows: [], week: {} } });
    const root = document.createElement("div");
    await scannerPage(root);
    await flush();
    expect(root.textContent).toContain(OFF_WORDS);
    expect(root.querySelector("tr.pick")).toBeNull();
  });

  it("groups rows, names the missing pillar, marks unknown and never turns not checked into a no", () => {
    const body = tableBody(TABLE, "ABCD", () => {}, true);
    const t = document.createElement("table");
    t.append(...body);
    const subs = [...t.querySelectorAll("td.sub")].map((x) => x.textContent);
    expect(subs).toEqual(["MEETS ALL 5", "ONE SHORT", "TWO OR MORE SHORT", "EXCLUDED BY CHECKLIST"]);
    const wx = t.querySelector('tr[data-s="WXYZ"]')!;
    expect(wx.textContent).toContain("NOT CHECKED");
    expect(wx.textContent).not.toContain("NONE");
    expect(wx.textContent).toContain("news catalyst");
    expect(wx.textContent).toContain("unknown ?");
    const mn = t.querySelector('tr[data-s="MNOP"]')!;
    expect(mn.textContent).toContain("NONE ✕");
    expect(mn.classList.contains("stale")).toBe(true);
    expect(t.textContent).toContain("Chinese ADRs");
    expect(t.querySelector('tr[data-s="ABCD"]')!.classList.contains("sel")).toBe(true);
  });

  it("a volume column shows the day's shares and fills pale under 500,000", () => {
    const t = document.createElement("table");
    t.append(...tableBody({ rows: [row("THIN", 1, "3 / 5", "two_or_more", { volume: 320000, low_volume: true }), row("FAT", 2, "3 / 5", "two_or_more", { volume: 4.21e6, low_volume: false })] }, "", () => {}));
    const cell = (s: string) => t.querySelector(`tr[data-s="${s}"] td[data-col=vol]`)!;
    expect(cell("THIN").textContent).toBe("320K");
    expect(cell("THIN").classList.contains("thin")).toBe(true);
    expect(cell("THIN").getAttribute("title")).toBe(THIN_WORDS);
    expect(cell("FAT").textContent).toBe("4.21M");
    expect(cell("FAT").classList.contains("thin")).toBe(false);
  });

  it("one unbroken rank by default, the groups only when asked, a row with no news still shown", () => {
    const t = document.createElement("table");
    t.append(...tableBody(TABLE, "", () => {}));
    expect(t.querySelectorAll("td.sub").length).toBe(1);
    expect([...t.querySelectorAll("tr[data-s]")].map((r) => r.getAttribute("data-s"))).toEqual(["ABCD", "WXYZ", "MNOP"]);
    const wx = t.querySelector('tr[data-s="WXYZ"]')!;
    expect(wx.textContent).toContain("NOT CHECKED");
    expect(wx.textContent).toContain("4 / 5 ?");
  });

  it("heat shades the move, volume and float cells; a tick arrow follows the last print; the 5-minute number is a percent; the gap is drawn", () => {
    const t = document.createElement("table");
    t.append(...tableBody({ rows: [row("HOT", 1, "5 / 5", "meets_all", { heat: { change: 3, volume: 2, float: 1 }, tick: "up", five_min_pct: 940, gap_pct: 9.9, volume: 3e6 })] }, "", () => {}));
    const tr = t.querySelector('tr[data-s="HOT"]')!;
    const cell = (id: string) => tr.querySelector(`td[data-col="${id}"]`)!;
    expect(cell("vol").classList.contains("h2")).toBe(true);
    expect(cell("up").classList.contains("h3")).toBe(true);
    expect(cell("up").textContent).toContain(TICKS.up);
    expect(cell("five").textContent).toBe("940%");
    expect(cell("five").classList.contains("cy")).toBe(true);
    expect(cell("gap").textContent).toBe("+9.9%");
    expect(cell("float").classList.contains("h1")).toBe(true);
  });

  it("shows pre-market volume % of 20d avg and level validity on table and Quote panel", () => {
    const t = document.createElement("table");
    t.append(
      ...tableBody(
        {
          rows: [
            row("VALIDPM", 1, "4 / 5", "one_short", { pm_volume: 180_000, avg_vol_20d: 1_000_000, pm_vol_pct: 18.0, pm_high: 6.2, pm_low: 4.1, pm_levels_valid: true, pm_valid_min_pct: 10 }),
            row("THINPM", 2, "3 / 5", "two_or_more", { pm_volume: 40_000, avg_vol_20d: 1_000_000, pm_vol_pct: 4.0, pm_high: 5.5, pm_low: 4.9, pm_levels_valid: false, pm_valid_min_pct: 10 }),
          ],
        },
        "",
        () => {},
      ),
    );
    const vCell = t.querySelector('tr[data-s="VALIDPM"] td[data-col=pm]')!;
    expect(vCell.textContent).toBe("18%");
    expect(vCell.classList.contains("ok")).toBe(true);
    const tCell = t.querySelector('tr[data-s="THINPM"] td[data-col=pm]')!;
    expect(tCell.textContent).toBe("4.0%");
    expect(tCell.classList.contains("dim")).toBe(true);

    const el = document.createElement("div");
    el.append(
      ...quoteBody(
        {
          on: true,
          symbol: "VALIDPM",
          in_table: true,
          row: { ...TABLE.rows[0], pm_volume: 180_000, pm_vol_pct: 18.0, pm_high: 6.2, pm_low: 4.1, pm_levels_valid: true, pm_valid_min_pct: 10 },
          headlines: [],
          news: { state: "found" },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    expect(el.textContent).toContain("Pre-market vol");
    expect(el.textContent).toContain("180K (18% of 20d avg)");
    expect(el.textContent).toContain("H $6.20 · L $4.10 (chart on ≥ 10%)");

    const unk = document.createElement("div");
    unk.append(
      ...quoteBody(
        {
          on: true,
          symbol: "NOAVG",
          in_table: true,
          row: { ...TABLE.rows[0], pm_volume: 50_000, pm_vol_pct: null, avg_vol_20d: null, pm_high: 6.2, pm_low: 4.1, pm_levels_valid: false, pm_valid_min_pct: 10 },
          headlines: [],
          news: { state: "found" },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    expect(unk.textContent).toContain("chart off: 20d average unknown");
    expect(unk.textContent).not.toContain("under 10%");
    expect(el.textContent).not.toContain("average unknown");
  });

  it("shows dollar volume and live spread next to relative volume, and dims rows under a floor with the reason", () => {
    expect(usdCompact(80_000)).toBe("$80k");
    expect(usdCompact(1_500_000)).toBe("$1.5M");
    expect(spreadWords(0.04, 0.62)).toBe("$0.04 (0.6%)");
    const t = document.createElement("table");
    t.append(
      ...tableBody(
        {
          rows: [
            row("THIN", 1, "3 / 5", "two_or_more", {
              volume: 12_500,
              dollar_volume: 80_000,
              bid: 6.39,
              ask: 6.41,
              spread_usd: 0.02,
              spread_pct: 0.31,
              below_floor: true,
              floor_reason: "thin: $80k today",
            }),
          ],
        },
        "",
        () => {},
      ),
    );
    const tr = t.querySelector('tr[data-s="THIN"]')!;
    expect(tr.classList.contains("dim-floor")).toBe(true);
    expect(tr.textContent).toContain("thin: $80k today");
    expect(tr.textContent).toContain("$80k");
    expect(tr.textContent).toContain("$0.02 (0.3%)");
    const el = document.createElement("div");
    el.append(
      ...quoteBody(
        {
          on: true,
          symbol: "THIN",
          in_table: true,
          row: { ...TABLE.rows[0], dollar_volume: 80_000, bid: 6.39, ask: 6.41, spread_usd: 0.02, spread_pct: 0.31, below_floor: true, floor_reason: "thin: $80k today" },
          headlines: [],
          news: { state: "found" },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    expect(el.textContent).toContain("Dollar volume today");
    expect(el.textContent).toContain("$80k");
    expect(el.textContent).toContain("Live spread");
    expect(el.textContent).toContain("$0.02 (0.3%)");
  });

  it("every column that sorts is a header button, the one in use is marked, and a tap sends its key", () => {
    const sent: string[] = [];
    const tr = headerRow("relvol", (k) => sent.push(k));
    const sorts = [...tr.querySelectorAll<HTMLElement>("button.hd")];
    expect(sorts.length).toBe(COLUMNS.filter((c) => c.sort).length);
    expect(tr.querySelector("button.hd.on")!.getAttribute("data-sort")).toBe("relvol");
    sorts.find((b) => b.getAttribute("data-sort") === "gap")!.click();
    expect(sent).toEqual(["gap"]);
  });

  it("the quote header names the company, its country, exchange and industry, same-industry names, and the gap, lows and highs", () => {
    const r = { ...TABLE.rows[0], gap_pct: 9.9, day_low: 5.1, week52_high: 12, week52_low: 1.2, five_min_pct: 940, five_min_volume: 120000, relvol_day: 12, relvol_basis: "by_time", profile: { name: "Abcd Therapeutics", exchange: "Nasdaq", sic: "2834", sector: "Pharmaceutical Preparations", country: "CHINA" } };
    const el = document.createElement("div");
    el.append(...quoteBody({ on: true, symbol: "ABCD", in_table: true, row: r, headlines: [], news: { state: "found" }, sympathy: [{ symbol: "WXYZ", change_pct: 22 }] }, () => {}, document.createElement("div")));
    expect(el.querySelector(".co .name")!.textContent).toBe("Abcd Therapeutics");
    expect(el.querySelector(".badge")!.textContent).toBe("CHINA");
    expect(el.querySelector(".badge")!.classList.contains("foreign")).toBe(true);
    expect(el.textContent).toContain("Nasdaq");
    expect(el.textContent).toContain("Pharmaceutical Preparations");
    expect(el.textContent).toContain("Same industry, also up: WXYZ +22.0%");
    for (const k of ["Gap", "Day low", "52-week high", "52-week low", "Volume (5 min)"]) expect(el.textContent).toContain(k);
    expect(el.textContent).toContain("120K");
    const none = document.createElement("div");
    none.append(...quoteBody({ on: true, symbol: "ABCD", in_table: true, row: TABLE.rows[0], headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(none.querySelector(".co")).toBeNull();
  });

  it("the relative volume says what it is measured against, or why there is none, where the row is explained", () => {
    const read = { basis: "by_time", volume: 9.1e6, at: "2026-12-07T16:00:00Z", source: "Webull", tape: "whole", normal: 5.1e6, normal_source: "Webull", why: null };
    const shown = (more: object) => {
      const row = { ...TABLE.rows[0], ...more };
      const tr = document.createElement("div");
      tr.append(...tableBody({ ...TABLE, rows: [row] }, "", () => {}));
      const card = document.createElement("div");
      card.append(...quoteBody({ on: true, symbol: "ABCD", in_table: true, row, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
      const fact = [...card.querySelectorAll(".f")].find((f) => f.querySelector(".k")?.textContent === "Relative volume (rate)")!;
      const hover = [...tr.querySelectorAll("[title]")].map((e) => e.getAttribute("title")!).find((t) => t.includes("relative volume: ")) ?? "";
      const volume = [...card.querySelectorAll(".f")].find((f) => f.querySelector(".k")?.textContent === "Volume today")!;
      return { cells: tr.textContent!, fact: fact.querySelector(".v")!.textContent, hover: hover.split("relative volume: ")[1], volume: volume.textContent };
    };
    expect(shown({ relvol: 1.79, relvol_basis: "by_time", relvol_read: read })).toMatchObject({ fact: "1.8x", hover: "today's volume against the normal by this time of day; volume from Webull at 11:00 am" });
    const one = shown({ relvol: null, relvol_basis: null, relvol_read: { ...read, basis: null, source: "Alpaca", tape: "one_exchange", normal: null, why: "one exchange only" } });
    expect(one).toMatchObject({ fact: "unknown: one exchange only", hover: "unknown: one exchange only; volume from Alpaca at 11:00 am" });
    expect(one.cells).not.toContain("one exchange");
    expect(one.volume).toContain("(one exchange only)");
    expect(shown({ relvol: 1.2, relvol_basis: "day", relvol_read: { ...read, basis: "day", why: "no candles yet" } }).fact).toBe("1.2x · not counted: no candles yet");
    const least = shown({ relvol: 777, relvol_basis: "at_least", relvol_read: { ...read, basis: "at_least", normal: 10_000 } });
    expect(least.fact).toBe("≥777.0x");
    expect(least.hover).toContain("under 10,000 shares");
    const old = shown({ relvol: 12.6, relvol_basis: "by_time" });
    expect(old).toMatchObject({ fact: "12.6x", hover: "today's volume against the normal by this time of day" });
    expect(old.volume).not.toContain("exchange");
    expect(shown({ relvol: null }).fact).toBe("—");
  });

  it("a preset with hours says so, and says when now is outside them", async () => {
    answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": { ...TABLE, preset: "A QUALITY", hours: { from: 7, to: 10, inside: false, words: "Outside this preset's hours (7:00 to 10:00 am ET)" } },
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    await scannerPage(root);
    await flush();
    expect(root.querySelector(".hours.out")!.textContent).toContain("7:00 to 10:00 am ET");
  });

  it("says when nothing meets all 5 and how many are one short", () => {
    expect(emptyWords({ empty_words: "No stock meets all 5. 1 one short." })).toBe("No stock meets all 5. 1 one short.");
    expect(emptyWords({ empty_words: null })).toBeNull();
    expect(emptyWords({})).toBeNull();
  });

  it("float cells say what the float is and where from", () => {
    expect(floatCell({ state: "manual", shares: 8.1e6, set_on: "2026-12-04" }).text).toBe("8.1M you");
    expect(floatCell({ state: "ceiling", shares: 9e6, form: "10-Q", as_of: "x" }).text).toBe("≤9.0M");
    expect(floatCell({ state: "may_be_stale", shares: 5e6, why: "offering filed", source: "SEC", as_of: "x" }).title).toContain("offering filed");
    expect(floatCell({ state: "unknown", why: "w" }).text).toBe("unknown");
    expect(marks(TABLE.rows[1]).news).toBe("unknown");
  });

  it("a click shows that symbol's quote and news: not checked has Check now, none found says so, headlines are text", async () => {
    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/news": { words: "3 headlines read, 1 new" },
      "/api/scanner/quote": (p: string) =>
        p.includes("WXYZ")
          ? QUOTE("WXYZ", { state: "not_checked", why: "w" })
          : p.includes("MNOP")
            ? QUOTE("MNOP", { state: "none_found", asked_at: new Date().toISOString() })
            : QUOTE("ABCD", { state: "found" }, [{ id: 1, at: new Date().toISOString(), source: "SEC", headline: "<img src=x onerror=alert(1)> Form 8-K", fresh: "hot", since_close: true, src: "row 1" }]),
      "/api/scanner": TABLE,
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    expect(root.querySelector(".qh")).toBeNull();
    root.querySelector<HTMLElement>('tr[data-s="WXYZ"]')!.click();
    await flush();
    expect(root.textContent).toContain("News not checked");
    const check = [...root.querySelectorAll("button")].find((b) => b.textContent === "Check now")!;
    check.click();
    await flush();
    expect(calls.some((c) => c.path === "/api/scanner/news" && c.body.symbol === "WXYZ")).toBe(true);
    root.querySelector<HTMLElement>('tr[data-s="MNOP"]')!.click();
    await flush();
    expect(root.textContent).toContain("No headline since yesterday's close");
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Look again")).toBe(true);
    root.querySelector<HTMLElement>('tr[data-s="ABCD"]')!.click();
    await flush();
    expect(root.querySelector(".hl img")).toBeNull();
    expect(root.textContent).toContain("<img src=x onerror=alert(1)> Form 8-K");
    expect(shown).toContain("WXYZ");
    expect(shown).toContain("ABCD");
    root.remove();
  });

  it("a preset tap and a sort tap are sent; your float goes in as shares", async () => {
    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/settings": { saved: true },
      "/api/scanner/float": { saved: true },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": TABLE,
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    root.querySelector<HTMLElement>('tr[data-s="ABCD"]')!.click();
    await flush();
    [...root.querySelectorAll("button")].find((b) => b.textContent === "A QUALITY")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/scanner/settings")!.body).toEqual({ preset: "A QUALITY" });
    expect(calls.some((c) => c.path === "/api/scanner?sort=auto")).toBe(true);
    root.querySelector<HTMLElement>('button.hd[data-sort="relvol"]')!.click();
    await flush();
    expect(calls.some((c) => c.path === "/api/scanner?sort=relvol")).toBe(true);
    const box = root.querySelector<HTMLInputElement>('input[aria-label^="Your float for ABCD"]')!;
    box.value = "8.1";
    [...root.querySelectorAll("button")].find((b) => b.textContent === "Set float")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/scanner/float")!.body).toEqual({ symbol: "ABCD", shares: 8100000 });
    root.remove();
  });

  it("5 PILLARS numbers are directly editable on 5 PILLARS", async () => {
    answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": { ...TABLE, preset: "5 PILLARS" },
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    await scannerPage(root);
    await flush();
    const boxes = [...root.querySelectorAll<HTMLInputElement>("input.th")];
    expect(boxes.length).toBe(6);
    expect(boxes.every((b) => !b.disabled)).toBe(true);
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Save 5 PILLARS")).toBe(true);
    const rows = [...root.querySelectorAll<HTMLElement>(".pillar-form tr")];
    expect(rows.map((r) => r.dataset.pillar)).toEqual(["1 UP", "2 REL VOL", "3 PRICE", "4 FLOAT", "5 BREAKING NEWS"]);
    expect(rows[2].querySelectorAll("input").length).toBe(2);
    expect(rows[1].querySelector("select")).not.toBeNull();
    expect((rows[4].querySelector("input") as HTMLInputElement).value).toBe("24");
  });

  it("the news window is set in hours in every preset and saved by itself", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const calls = answer({
        "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
        "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
        "/api/scanner/settings": { saved: true },
        "/api/scanner": { ...TABLE, news_hours: 24 },
        "/api/tradelog": { rows: [], week: {} },
      });
      const root = document.createElement("div");
      document.body.append(root);
      await scannerPage(root);
      await vi.advanceTimersByTimeAsync(10);
      const news = root.querySelector<HTMLInputElement>('input[aria-label="5 BREAKING NEWS within hours"]')!;
      expect(news.disabled).toBe(false);
      news.value = "6";
      news.dispatchEvent(new Event("input"));
      await vi.advanceTimersByTimeAsync(700);
      expect(calls.some((c) => c.path === "/api/scanner/settings" && c.body?.news_hours === 6)).toBe(true);
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  const OWN = { up_min_pct: 10, relvol_min: 5, price_min: 1, price_max: 20, float_max: 2e7, hours: null };
  const ownPage = async (preset: string, thresholds: any = OWN) => {
    let th = thresholds;
    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner/settings": (_p: string) => ({ saved: true }),
      "/api/scanner": () => ({ ...TABLE, preset, thresholds: th }),
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await vi.advanceTimersByTimeAsync(10);
    return { root, calls, set: (t: any) => (th = t) };
  };
  const box = (root: HTMLElement, label: string) => root.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;

  it("a typed number survives refresh ticks and auto-saves; the new numbers show after", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const { root, calls, set } = await ownPage("5 PILLARS");
      const up = box(root, "1 UP");
      up.focus();
      up.value = "25";
      up.dispatchEvent(new Event("input", { bubbles: true }));
      for (let i = 0; i < 3; i++) {
        await vi.advanceTimersByTimeAsync(200);
      }
      expect(box(root, "1 UP")).toBe(up);
      expect(up.value).toBe("25");
      set({ ...OWN, up_min_pct: 25 });
      await vi.advanceTimersByTimeAsync(600);
      const sent = calls.filter((c) => c.path === "/api/scanner/settings");
      expect(sent.length).toBe(1);
      expect(sent[0].body).toEqual({ preset: "5 PILLARS", my_own: { ...OWN, up_min_pct: 25 } });
      up.blur();
      await vi.advanceTimersByTimeAsync(5100);
      expect(box(root, "1 UP").value).toBe("25");
      expect(root.textContent).toContain("5 PILLARS saved");
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("saving NEWS while a pillar edit waits does not wipe the pillar edit", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const { root, calls } = await ownPage("5 PILLARS");
      const up = box(root, "1 UP");
      up.value = "25";
      up.dispatchEvent(new Event("input", { bubbles: true }));
      const news = box(root, "5 BREAKING NEWS within hours");
      news.value = "6";
      news.dispatchEvent(new Event("input", { bubbles: true }));
      news.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
      await vi.advanceTimersByTimeAsync(50);
      expect(calls.some((c) => c.body?.news_hours === 6)).toBe(true);
      expect(box(root, "1 UP")).toBe(up);
      expect(up.value).toBe("25");
      await vi.advanceTimersByTimeAsync(700);
      expect(calls.some((c) => c.body?.my_own?.up_min_pct === 25)).toBe(true);
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("an unsaved typed number is not wiped by refresh ticks while it waits", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const { root } = await ownPage("5 PILLARS");
      const up = box(root, "1 UP");
      up.value = "33";
      up.dispatchEvent(new Event("input", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(400);
      expect(box(root, "1 UP").value).toBe("33");
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("a refused value says why and keeps what was typed", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      answer({
        "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
        "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
        "/api/scanner/settings": { error: "price from is above price to" },
        "/api/scanner": { ...TABLE, preset: "5 PILLARS", thresholds: OWN },
        "/api/tradelog": { rows: [], week: {} },
      });
      const inner = globalThis.fetch;
      vi.stubGlobal("fetch", async (path: string, init: RequestInit) =>
        path === "/api/scanner/settings" ? new Response(JSON.stringify({ error: "price from is above price to" }), { status: 400 }) : inner(path, init),
      );
      const root = document.createElement("div");
      document.body.append(root);
      await scannerPage(root);
      await vi.advanceTimersByTimeAsync(10);
      const pf = box(root, "3 PRICE from");
      pf.value = "50";
      pf.dispatchEvent(new Event("input", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(700);
      await vi.advanceTimersByTimeAsync(5100);
      expect(box(root, "3 PRICE from").value).toBe("50");
      expect(root.textContent).toContain("price from is above price to");
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("empty, partial or NaN input sends nothing and says why", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const { root, calls } = await ownPage("5 PILLARS");
      for (const bad of ["", "-", "e"]) {
        const up = box(root, "1 UP");
        up.value = bad;
        up.dispatchEvent(new Event("input", { bubbles: true }));
        await vi.advanceTimersByTimeAsync(700);
        up.dispatchEvent(new Event("change", { bubbles: true }));
        await vi.advanceTimersByTimeAsync(10);
      }
      expect(calls.filter((c) => c.path === "/api/scanner/settings").length).toBe(0);
      expect(root.textContent).toContain("1 UP: enter a number");
      expect(box(root, "1 UP").value).toBe("");
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("choosing a preset before the save fires drops the draft and shows that preset's numbers", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const fixed = { up_min_pct: 30, relvol_min: 5, price_min: 5, price_max: 10, float_max: 1e7, hours: [7, 10] };
      let preset = "5 PILLARS";
      let th: any = OWN;
      const calls = answer({
        "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
        "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
        "/api/scanner": () => ({ ...TABLE, preset, thresholds: th }),
        "/api/tradelog": { rows: [], week: {} },
      });
      const inner = globalThis.fetch;
      vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
        if (path === "/api/scanner/settings") {
          await inner(path, init);
          const body = JSON.parse(String(init.body));
          if (body.preset === "A QUALITY") {
            preset = "A QUALITY";
            th = fixed;
          }
          return new Response(JSON.stringify({ saved: true }), { status: 200 });
        }
        return inner(path, init);
      });
      const root = document.createElement("div");
      document.body.append(root);
      await scannerPage(root);
      await vi.advanceTimersByTimeAsync(10);
      const up = box(root, "1 UP");
      up.focus();
      up.value = "33";
      up.dispatchEvent(new Event("input", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(200);
      [...root.querySelectorAll("button")].find((b) => b.textContent === "A QUALITY")!.click();
      await vi.advanceTimersByTimeAsync(700);
      const sent = calls.filter((c) => c.path === "/api/scanner/settings");
      expect(sent.map((c) => c.body)).toEqual([{ preset: "A QUALITY" }]);
      expect(box(root, "1 UP").value).toBe("30");
      expect(box(root, "1 UP").disabled).toBe(true);
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("a real click on a preset chip (blur and change first) posts only that preset", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const fixed = { up_min_pct: 30, relvol_min: 5, price_min: 5, price_max: 10, float_max: 1e7, hours: [7, 10] };
      let preset = "5 PILLARS";
      let th: any = OWN;
      const calls = answer({
        "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
        "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
        "/api/scanner": () => ({ ...TABLE, preset, thresholds: th }),
        "/api/tradelog": { rows: [], week: {} },
      });
      const inner = globalThis.fetch;
      vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
        if (path === "/api/scanner/settings") {
          await inner(path, init);
          const body = JSON.parse(String(init.body));
          if (body.preset === "A QUALITY") {
            preset = "A QUALITY";
            th = fixed;
          }
          return new Response(JSON.stringify({ saved: true }), { status: 200 });
        }
        return inner(path, init);
      });
      const root = document.createElement("div");
      document.body.append(root);
      await scannerPage(root);
      await vi.advanceTimersByTimeAsync(10);
      const up = box(root, "1 UP");
      up.focus();
      up.value = "33";
      up.dispatchEvent(new Event("input", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(200);
      up.dispatchEvent(new Event("blur"));
      up.dispatchEvent(new Event("change", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(10);
      [...root.querySelectorAll("button")].find((b) => b.textContent === "A QUALITY")!.click();
      await vi.advanceTimersByTimeAsync(700);
      const sent = calls.filter((c) => c.path === "/api/scanner/settings");
      expect(sent.map((c) => c.body)).toEqual([{ preset: "A QUALITY" }]);
      expect(box(root, "1 UP").value).toBe("30");
      expect(box(root, "1 UP").disabled).toBe(true);
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("choosing a preset after a rejected save keeps the preset and its numbers", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const fixed = { up_min_pct: 30, relvol_min: 5, price_min: 5, price_max: 10, float_max: 1e7, hours: [7, 10] };
      let preset = "5 PILLARS";
      let th: any = OWN;
      const calls = answer({
        "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
        "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
        "/api/scanner": () => ({ ...TABLE, preset, thresholds: th }),
        "/api/tradelog": { rows: [], week: {} },
      });
      const inner = globalThis.fetch;
      vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
        if (path === "/api/scanner/settings") {
          const body = JSON.parse(String(init.body));
          if (body.my_own) return new Response(JSON.stringify({ error: "price from is above price to" }), { status: 400 });
          preset = body.preset;
          th = fixed;
          return new Response(JSON.stringify({ saved: true }), { status: 200 });
        }
        return inner(path, init);
      });
      const root = document.createElement("div");
      document.body.append(root);
      await scannerPage(root);
      await vi.advanceTimersByTimeAsync(10);
      const pf = box(root, "3 PRICE from");
      pf.value = "50";
      pf.dispatchEvent(new Event("input", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(700);
      expect(root.textContent).toContain("price from is above price to");
      [...root.querySelectorAll("button")].find((b) => b.textContent === "A QUALITY")!.click();
      await vi.advanceTimersByTimeAsync(5100);
      expect(calls.length).toBeGreaterThan(0);
      expect(box(root, "3 PRICE from").value).toBe("5");
      expect(box(root, "3 PRICE from").disabled).toBe(true);
      expect([...root.querySelectorAll("button.on")].map((b) => b.textContent)).toContain("A QUALITY");
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("an older save's answer does not set the status over newer edits", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      answer({
        "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
        "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
        "/api/scanner": { ...TABLE, preset: "5 PILLARS", thresholds: OWN },
        "/api/tradelog": { rows: [], week: {} },
      });
      const inner = globalThis.fetch;
      let release: () => void = () => {};
      vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
        if (path === "/api/scanner/settings") {
          await new Promise<void>((r) => (release = r));
          return new Response(JSON.stringify({ saved: true }), { status: 200 });
        }
        return inner(path, init);
      });
      const root = document.createElement("div");
      document.body.append(root);
      await scannerPage(root);
      await vi.advanceTimersByTimeAsync(10);
      const up = box(root, "1 UP");
      up.value = "30";
      up.dispatchEvent(new Event("input", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(700);
      up.value = "31";
      up.dispatchEvent(new Event("input", { bubbles: true }));
      release();
      await vi.advanceTimersByTimeAsync(10);
      expect(root.textContent).not.toContain("Saved");
      expect(box(root, "1 UP").value).toBe("31");
      root.remove();
    } finally {
      vi.useRealTimers();
    }
  });

  it("omits MY OWN preset, keeps A QUALITY read-only with Copy to 5 PILLARS, and resets edited 5 PILLARS to defaults", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] });
    try {
      const fixed = { up_min_pct: 30, relvol_min: 5, price_min: 5, price_max: 10, float_max: 1e7, hours: [7, 10] };
      const { root, calls } = await ownPage("A QUALITY", fixed);
      expect([...root.querySelectorAll("button")].some((b) => b.textContent === "MY OWN")).toBe(false);
      const boxes = [...root.querySelectorAll<HTMLInputElement>("input.th")].filter((b) => !b.getAttribute("aria-label")!.startsWith("5 BREAKING NEWS"));
      expect(boxes.length).toBe(5);
      expect(boxes.every((b) => b.disabled && b.classList.contains("ro"))).toBe(true);
      expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Save 5 PILLARS")).toBe(false);
      [...root.querySelectorAll("button")].find((b) => b.textContent === "Copy to 5 PILLARS")!.click();
      await vi.advanceTimersByTimeAsync(10);
      expect(calls.find((c) => c.path === "/api/scanner/settings")!.body).toEqual({
        preset: "5 PILLARS",
        my_own: { ...fixed, hours: null },
      });
      root.remove();

      const custom = { up_min_pct: 25, relvol_min: 8, price_min: 3, price_max: 15, float_max: 15_000_000, hours: null };
      const edited = await ownPage("5 PILLARS", custom);
      const resetBtn = [...edited.root.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Reset defaults")!;
      expect(resetBtn.disabled).toBe(false);
      resetBtn.click();
      await vi.advanceTimersByTimeAsync(10);
      expect(edited.calls.find((c) => c.path === "/api/scanner/settings")!.body).toEqual({
        preset: "5 PILLARS",
        my_own: { up_min_pct: 10, relvol_min: 5, price_min: 2, price_max: 20, float_max: 20_000_000, hours: null },
      });
      edited.root.remove();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("Alerts stream", () => {
  it("lists newest first with the kind's words, and a chip flips one kind", () => {
    const flips: string[] = [];
    const picks: string[] = [];
    const d = {
      kinds: [
        { key: "new_high", words: "NEW HIGH", on: true },
        { key: "news", words: "NEWS", on: false },
      ],
      alerts: [{ id: 2, at: "2026-12-04T12:41:02Z", symbol: "ABCD", kind: "new_high", words: "NEW HIGH", price: 6.42, detail: "d", src: "row" }],
    };
    const el = document.createElement("div");
    el.append(...alertsBody(d, (k) => flips.push(k), (s) => picks.push(s)));
    expect(el.querySelector("td.ev")!.textContent).toBe("NEW HIGH");
    el.querySelector<HTMLElement>('button[data-k="news"]')!.click();
    expect(flips).toEqual(["news"]);
    expect(el.querySelector('button[data-k="news"]')!.getAttribute("aria-pressed")).toBe("false");
    el.querySelector<HTMLElement>("td.sym button")!.click();
    expect(picks).toEqual(["ABCD"]);
    const none = document.createElement("div");
    none.append(...alertsBody({ kinds: [], alerts: [] }, () => {}, () => {}));
    expect(none.textContent).toContain("No alerts yet today");
  });
});

describe("Alert rows carry the numbers", () => {
  const m = { price: 6.42, volume: 320000, low_volume: true, float: { state: "known", shares: 8.1e6, as_of: "x", source: "SEC" }, relvol: 12.6, five_min_pct: 940, gap_pct: 9.9, change_pct: 38.4, strategy: "5 PILLARS" };
  const draw = (alerts: any[]) => {
    const el = document.createElement("div");
    el.append(...alertsBody({ kinds: [], alerts }, () => {}, () => {}));
    return el;
  };
  it("shows volume, float, both relative volumes, gap, change and the strategy, thin volume filled, heat on the row", () => {
    const el = draw([{ id: 1, at: "2026-12-04T14:41:02Z", symbol: "ABCD", kind: "up_5_in_5", words: "UP 5% IN 5 MIN", price: 6.42, detail: "d", src: "row", metrics: m, heat: 2, count: 1 }]);
    const tds = [...el.querySelectorAll("tbody td")].map((x) => x.textContent);
    expect(tds).toContain("320K");
    expect(tds).toContain("8.1M");
    expect(tds).toContain("12.6x");
    expect(tds).toContain("940%");
    expect(tds).toContain("+9.9%");
    expect(tds).toContain("+38.4%");
    expect(tds).toContain("5 PILLARS");
    expect(el.querySelector("td.thin")!.getAttribute("title")).toBe(THIN_WORDS);
    expect(el.querySelector("tbody tr")!.classList.contains("heat2")).toBe(true);
    const ok = draw([{ id: 2, at: "2026-12-04T14:41:02Z", symbol: "ABCD", kind: "news", price: 6.42, detail: "d", src: "row", metrics: { ...m, low_volume: false, volume: 2.5e6 }, count: 1 }]);
    expect(ok.querySelector("td.thin")).toBeNull();
  });
  it("an old row without numbers shows dashes, a burst says how many in how long, a note shows", () => {
    const el = draw([{ id: 3, at: "2026-12-04T14:41:02Z", symbol: "ABCD", kind: "halt", words: "HALT", price: null, detail: "d", src: "row", metrics: {}, count: 3, span_secs: 50, note: "LULD pause: x" }]);
    expect(el.querySelectorAll("tbody td")[3].textContent).toBe("—");
    expect(el.textContent).toContain("(3 in 50 sec)");
    expect(el.textContent).toContain("LULD pause");
    expect(burstWords({ count: 1 })).toBe("");
    expect(signed(null)).toBe("—");
  });

  it("shows former momo flag on loose table and Quote, silent kind labels, and editable strict alert filter without altering input.th count", () => {
    const t = document.createElement("table");
    t.append(
      ...tableBody(
        {
          rows: [row("MOMO", 1, "3 / 5", "two_or_more", { is_former_momo: true, former_momo: { day: "2026-12-01", gain_pct: 48, window_days: 14, min_pct: 30, src: "table scanner_hits" } })],
        },
        "",
        () => {},
      ),
    );
    expect(t.querySelector(".momo")!.textContent).toBe("MOMO");

    const q = document.createElement("div");
    q.append(...quoteBody({ on: true, symbol: "MOMO", in_table: true, row: TABLE.rows[0], headlines: [], news: { state: "found" }, former_momo: { day: "2026-12-01", gain_pct: 48, src: "table scanner_hits" } }, () => {}, document.createElement("div")));
    expect(q.textContent).toContain("FORMER MOMO");
    expect(q.textContent).toContain("+48% within 14 days (2026-12-01)");

    let savedFilter: any = null;
    localStorage.setItem("sc.sound.up_5_in_5", "silent");
    const el = document.createElement("div");
    el.append(
      ...alertsBody(
        {
          kinds: [
            { key: "up_5_in_5", words: "UP 5% IN 5 MIN", on: true, silent: true },
            { key: "new_high", words: "NEW HIGH", on: true, silent: false },
          ],
          alert_filter: {
            up_min_pct: 10,
            relvol_min: 5,
            price_min: 2,
            price_max: 20,
            float_max: 20_000_000,
            require_news: false,
            require_floors: true,
            former_momo_loose: true,
            silent_kinds: ["up_5_in_5"],
          },
          alerts: [],
        },
        () => {},
        () => {},
        (af) => (savedFilter = af),
      ),
    );
    expect(el.querySelectorAll("input.th").length).toBe(0);
    expect(el.querySelector('button[data-k="up_5_in_5"]')!.textContent).toBe("UP 5% IN 5 MIN (silent)");
    expect(el.querySelector(".sc-af-sum")!.textContent).toContain("Strict alerts: ≥ +10%");
    const upIn = el.querySelector<HTMLInputElement>('input[aria-label="Alert min % up"]')!;
    upIn.value = "15";
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Save alert filter")!.click();
    expect(savedFilter.up_min_pct).toBe(15);
    expect(savedFilter.silent_kinds).toEqual(["up_5_in_5"]);
    localStorage.removeItem("sc.sound.up_5_in_5");
  });
  it("shows rolling 15s and 60s alert velocity on rows and offers velocity sorting", async () => {
    expect(ALERT_SORTS.map((s) => s[0])).toEqual(["time", "velocity_15s", "velocity_60s"]);
    expect(velocityCell({ count_15s: 7, span_15s: 11, count_60s: 9, span_60s: 44, words: "7 in 11s" })).toEqual({
      text: "7 in 11s",
      title: "15s: 7 in 11s · 60s: 9 in 44s",
      hot: true,
    });
    expect(velocityCell({ count_15s: 1, span_15s: 0, count_60s: 1, span_60s: 0, words: null })).toEqual({
      text: "1",
      title: "15s: 1 · 60s: 1",
      hot: false,
    });
    expect(alertsUrl(null, "velocity_15s")).toBe("/api/scanner/alerts?sort=velocity_15s");
    expect(alertsUrl(7, "velocity_60s")).toBe("/api/scanner/alerts?after=7&sort=velocity_60s");

    const sorted: string[] = [];
    const el = document.createElement("div");
    el.append(
      ...alertsBody(
        {
          sort: "velocity_15s",
          kinds: [],
          alerts: [{ id: 8, at: "2026-12-04T14:31:11Z", symbol: "ABCD", kind: "new_high", words: "NEW HIGH", price: 6.42, detail: "d", src: "row", velocity: { count_15s: 7, span_15s: 11, count_60s: 8, span_60s: 46, words: "7 in 11s" } }],
        },
        () => {},
        () => {},
        undefined,
        (s) => sorted.push(s),
      ),
    );
    const vel = el.querySelector("td.vel")!;
    expect(vel.textContent).toBe("7 in 11s");
    expect(vel.classList.contains("cy")).toBe(true);
    expect(el.querySelector('button[data-alert-sort="velocity_15s"]')!.getAttribute("aria-pressed")).toBe("true");
    el.querySelector<HTMLElement>('button[data-alert-sort="velocity_60s"]')!.click();
    expect(sorted).toEqual(["velocity_60s"]);
  });
  it("NEWEST tapped again lists the alerts oldest first, and back", async () => {
    answer({
      "/api/scanner/alerts": {
        on: true,
        sound: false,
        newest_id: 2,
        kinds: [],
        alerts: [
          { id: 2, at: "2026-12-04T14:32:00Z", symbol: "NEWR", kind: "new_high", words: "NEW HIGH", price: 6, src: "row" },
          { id: 1, at: "2026-12-04T14:31:00Z", symbol: "OLDR", kind: "new_high", words: "NEW HIGH", price: 5, src: "row" },
        ],
      },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": TABLE,
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await settle();
    await settle();
    const syms = () => [...root.querySelectorAll("table.al tbody button.sym")].map((b) => b.textContent);
    expect(syms()).toEqual(["NEWR", "OLDR"]);
    const time = () => root.querySelector<HTMLButtonElement>('button[data-alert-sort="time"]')!;
    time().click();
    await settle();
    await settle();
    expect(syms()).toEqual(["OLDR", "NEWR"]);
    expect(time().textContent).toBe("OLDEST");
    // A list in use is not drawn anew: a mouse's tap on AskJ does not make it one.
    const tap = root.querySelector<HTMLElement>("table.al tbody [data-askj]")!;
    expect(tap.dataset.askj).toBe("OLDR");
    if (tap.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }))) tap.focus();
    tap.click();
    await settle();
    expect(root.querySelector(".sc-alert-scroll")!.contains(document.activeElement)).toBe(false);
    time().click();
    await settle();
    await settle();
    expect(syms()).toEqual(["NEWR", "OLDR"]);
    root.remove();
  });
  it("shows the pattern rule text on first pullback and VWAP reclaim rows", () => {
    const el = draw([
      {
        id: 9,
        at: "2026-12-04T14:34:05Z",
        symbol: "ABCD",
        kind: "first_pullback",
        words: "FIRST PULLBACK",
        price: 5.56,
        detail: "Rule: first 1m pullback after a 10%+ surge holding >=50% of the leg ($5.00 -> $5.80, +16.0%; pullback low $5.50 >= 50% mark $5.40)",
        src: "row",
      },
      {
        id: 10,
        at: "2026-12-04T14:35:05Z",
        symbol: "WXYZ",
        kind: "vwap_reclaim",
        words: "VWAP RECLAIM",
        price: 5.32,
        detail: "Rule: 1m close reclaimed above session VWAP after a break below (below close $5.05 < VWAP $5.17; reclaim $5.32 > VWAP $5.19)",
        src: "row",
      },
    ]);
    const rules = [...el.querySelectorAll("td.ev .rule")].map((x) => x.textContent);
    expect(rules.length).toBe(2);
    expect(rules[0]).toContain("first 1m pullback after a 10%+ surge holding >=50%");
    expect(rules[1]).toContain("reclaimed above session VWAP after a break below");
  });
  it("shows notify-only exit-cue details on scanner rows and the Watches position alerts panel", () => {
    const el = draw([
      {
        id: 12,
        at: "2026-12-04T14:36:05Z",
        symbol: "ABCD",
        kind: "exit_high_vol_red",
        words: "EXIT CUE · HIGH-VOL RED",
        price: 5.3,
        detail: "Exit cue (notify only): high-volume 1m red candle ($5.90 -> $5.30, -10.2%) on 140K vol (3.1x recent 1m avg 45K)",
        metrics: { strategy: "me (paper): 200 sh" },
        src: "row",
      },
    ]);
    expect(el.querySelector("td.ev .rule")?.textContent).toContain("Exit cue (notify only): high-volume 1m red candle");
    expect(positionAlertsPanel([])).toBeNull();
    const p = positionAlertsPanel([
      {
        id: 12,
        at: "2026-12-04T14:36:05Z",
        symbol: "ABCD",
        kind: "exit_vwap_loss",
        words: "EXIT CUE · LOSS OF VWAP",
        price: 5.3,
        books: "me (paper): 200 sh",
        detail: "Exit cue (notify only): 1m close lost session VWAP ($5.30 < VWAP $5.62)",
        src: "table scanner_alerts",
      },
      {
        id: 13,
        at: "2026-12-04T21:12:00Z",
        symbol: "WXYZ",
        kind: "offering",
        words: "OFFERING",
        price: null,
        books: "Watched: Focus",
        form: "424B5",
        link: "https://www.sec.gov/Archives/edgar/data/200002/000020000226000052/0000200002-26-000052-index.htm",
        detail: "SEC 424B5 (Form 424B5 prospectus supplement)",
        src: "table scanner_alerts",
      },
    ])!;
    expect(p.textContent).toContain("Open-position + watchlist alerts (notify only)");
    expect(p.textContent).toContain("ABCD");
    expect(p.textContent).toContain("lost session VWAP");
    expect(p.querySelector<HTMLAnchorElement>("a")?.textContent).toContain("SEC 424B5");
  });
});

describe("The chart under the quote", () => {
  it("offers 10s, 1m, 5m and 1D; the intraday sizes carry VWAP and the session shading, the daily size does not", () => {
    expect(CHART_SIZES).toEqual(["10s", "1m", "5m", "1D"]);
    expect(chartState("1m")).toMatchObject({ range: "1D", size: "1m", inds: ["volume", "vwap", "sessions"] });
    expect(chartState("5m").size).toBe("5m");
    expect(chartState("1D").inds).toEqual(["volume"]);
  });

  it("the 10-second tape draws candles, the VWAP line and the hours outside the session shaded; empty says why", () => {
    const bars = [
      { utc: 1, open: 5, high: 5.4, low: 5, close: 5.2, sess: "pre", vwap: 5.2 },
      { utc: 11, open: 5.2, high: 5.6, low: 5.1, close: 5.5, sess: "regular", vwap: 5.35 },
      { utc: 21, open: 5.5, high: 5.5, low: 5.3, close: 5.3, sess: "regular", vwap: null },
    ];
    const svg = tapeSvg({ symbol: "ABCD", bars }) as SVGElement;
    expect(svg.querySelectorAll("rect.up").length).toBe(2);
    expect(svg.querySelectorAll("rect.down").length).toBe(1);
    expect(svg.querySelectorAll("rect.sess").length).toBe(1);
    expect(svg.querySelectorAll("polyline.vwap").length).toBe(1);
    expect(tapeSvg({ symbol: "ABCD", bars: [] }).textContent).toContain("No prints read yet");
  });

  it("a tap on 10s reads the tape for the clicked symbol and draws it in place of the chart", async () => {
    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner/tape": { on: true, symbol: "ABCD", bars: [{ utc: 1, open: 5, high: 5.4, low: 5, close: 5.2, sess: "regular", vwap: 5.2 }] },
      "/api/scanner": TABLE,
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    root.querySelector<HTMLElement>('tr[data-s="ABCD"]')!.click();
    await flush();
    expect(calls.some((c) => c.path.startsWith("/api/scanner/tape"))).toBe(false);
    root.querySelector<HTMLElement>('button[data-size="10s"]')!.click();
    await flush();
    expect(calls.some((c) => c.path === "/api/scanner/tape?symbol=ABCD")).toBe(true);
    expect(root.querySelector("svg.tape")).not.toBeNull();
    expect(root.querySelector('button[data-size="10s"]')!.getAttribute("aria-pressed")).toBe("true");
    root.remove();
  });
});

describe("Alert sounds", () => {
  it("a chime for new alerts, a ding for a burst, silence when muted or nothing is new", () => {
    expect(soundFor({ sound: true, fresh: { count: 2, burst: false } })).toBe("chime");
    expect(soundFor({ sound: true, fresh: { count: 3, burst: true } })).toBe("ding");
    expect(soundFor({ sound: true, fresh: { count: 0, burst: false } })).toBeNull();
    expect(soundFor({ sound: false, fresh: { count: 3, burst: true } })).toBeNull();
    expect(soundFor({ sound: true, fresh: null })).toBeNull();
    expect(alertsUrl(null)).toBe("/api/scanner/alerts");
    expect(alertsUrl(7)).toBe("/api/scanner/alerts?after=7");
  });

  it("UP 5% IN 5 MIN chimes by default and each kind plays the sound chosen in this browser", () => {
    for (const k of ["up_5_in_5", "new_high"]) localStorage.removeItem(`sc.sound.${k}`);
    expect(SOUND_CHOICES.map((c) => c[0])).toEqual(["silent", "chime", "ding", "alarm"]);
    const fresh = (kinds: string[]) => ({ sound: true, fresh: { count: kinds.length, burst: false, kinds } });
    expect(soundChoice("up_5_in_5")).toBe("chime");
    expect(soundFor(fresh(["up_5_in_5"]))).toBe("chime");
    setSoundChoice("up_5_in_5", "silent");
    expect(soundFor(fresh(["up_5_in_5"]))).toBeNull();
    setSoundChoice("new_high", "alarm");
    expect(soundFor(fresh(["up_5_in_5", "new_high"]))).toBe("alarm");
    setSoundChoice("up_5_in_5", "ding");
    expect(soundFor(fresh(["up_5_in_5"]))).toBe("ding");
    expect(soundFor({ ...fresh(["new_high"]), sound: false })).toBeNull();
    localStorage.setItem("sc.sound.new_high", "bogus");
    expect(soundChoice("new_high")).toBe("chime");
    for (const k of ["up_5_in_5", "new_high"]) localStorage.removeItem(`sc.sound.${k}`);
  });

  it("the Sounds box keeps a choice per kind and plays it once to hear", () => {
    localStorage.removeItem("sc.sound.up_5_in_5");
    const played: string[] = [];
    const spy = vi.spyOn(chimes, "play").mockImplementation((k) => (played.push(k), true));
    const kinds = [
      { key: "up_5_in_5", words: "UP 5% IN 5 MIN", on: true },
      { key: "news", words: "NEWS", on: true },
    ];
    const draw = () => {
      const el = document.createElement("div");
      el.append(...alertsBody({ kinds, alerts: [] }, () => {}, () => {}));
      return el;
    };
    const el = draw();
    const sel = el.querySelector<HTMLSelectElement>('select[data-sound="up_5_in_5"]')!;
    expect(sel.value).toBe("chime");
    expect([...sel.options].map((o) => o.textContent)).toEqual(["Silent", "Chime", "Ding", "Alarm"]);
    sel.value = "alarm";
    sel.dispatchEvent(new Event("change"));
    expect(localStorage.getItem("sc.sound.up_5_in_5")).toBe("alarm");
    expect(played).toEqual(["alarm"]);
    sel.value = "silent";
    sel.dispatchEvent(new Event("change"));
    expect(played).toEqual(["alarm"]);
    expect(draw().querySelector('button[data-k="up_5_in_5"]')!.textContent).toBe("UP 5% IN 5 MIN (silent)");
    expect(draw().querySelector('button[data-k="news"]')!.textContent).toBe("NEWS");
    spy.mockRestore();
    localStorage.removeItem("sc.sound.up_5_in_5");
  });

  it("a browser without audio is silent and does not fail", () => {
    expect((globalThis as any).AudioContext).toBeUndefined();
    expect(chimes.play("chime")).toBe(false);
  });

  it("the first load is silent, the mute button is sent, and what it says is drawn", async () => {
    const played: string[] = [];
    const spy = vi.spyOn(chimes, "play").mockImplementation((k) => (played.push(k), true));
    const calls = answer({
      "/api/scanner/alerts": { on: true, sound: true, newest_id: 5, fresh: { count: 4, burst: true }, kinds: [], alerts: [] },
      "/api/scanner/settings": { saved: true },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": TABLE,
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    expect(played).toEqual([]);
    expect(calls.find((c) => c.path.startsWith("/api/scanner/alerts"))!.path).toBe("/api/scanner/alerts");
    const btn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Sound on")!;
    btn.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/scanner/settings")!.body).toEqual({ sound_off: true });
    expect(calls.some((c) => c.path === "/api/scanner/alerts?after=5")).toBe(true);
    expect(played).toEqual(["ding"]);
    spy.mockRestore();
    root.remove();
  });

  it("renders SEC offering alerts with form type and external sec.gov link", () => {
    const link = "https://www.sec.gov/Archives/edgar/data/100001/000010000126000041/0000100001-26-000041-index.htm";
    const host = document.createElement("div");
    host.append(
      ...alertsBody(
        {
          sort: "time",
          kinds: [{ key: "offering", words: "OFFERING", on: true }],
          alerts: [
            {
              id: 21,
              at: "2026-12-07T21:12:00Z",
              symbol: "ABCD",
              kind: "offering",
              words: "OFFERING",
              price: null,
              link,
              detail: `SEC 424B5 (Form 424B5 prospectus supplement) · ${link}`,
              metrics: { strategy: "Held: me (paper): 150 sh", form: "424B5", link },
              velocity: { count_15s: 1, span_15s: 0, count_60s: 1, span_60s: 0, words: null },
              count: 1,
              span_secs: 0,
              src: "row 21",
            },
          ],
        },
        () => {},
        () => {},
      ),
    );
    expect(host.textContent).toContain("OFFERING");
    expect(host.textContent).toContain("SEC 424B5");
    const a = host.querySelector<HTMLAnchorElement>("a.sec-link")!;
    expect(a).not.toBeNull();
    expect(a.href).toBe(link);
    expect(a.target).toBe("_blank");
    expect(a.textContent).toContain("SEC 424B5");
  });
});

describe("Scanner switch on Setup", () => {
  it("turning on asks first and sends confirm; off is one tap", async () => {
    let on = false;
    const calls = answer({
      "/api/setup/scanner": (_: string) => ({ saved: true }),
      "/api/scanner/settings": { saved: true },
      "/api/scanner": () => ({ on, rows: [] }),
    });
    const el = scannerSwitch();
    await flush();
    expect(el.textContent).toContain("OFF");
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Turn on")!.click();
    expect(calls.filter((c) => c.path === "/api/setup/scanner").length).toBe(0);
    on = true;
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Yes, turn on")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/setup/scanner")!.body).toEqual({ on: true, confirm: true });
    expect(el.textContent).toContain("ON");
    on = false;
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Turn off")!.click();
    await flush();
    expect(calls.filter((c) => c.path === "/api/setup/scanner").at(-1)!.body).toEqual({ on: false });

    expect(el.textContent).toContain("unverified: check the exchange rule");
    expect(calls.filter((c) => c.path === "/api/scanner").length).toBe(3);
    const pct = el.querySelector<HTMLInputElement>('input[aria-label="Overnight band percent (unverified)"]')!;
    expect(pct.value).toBe("20");
    pct.value = "15";
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Save band settings")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/scanner/settings")!.body).toEqual({
      overnight_band: { band_pct: 15, pivot_usd: 15, min_band_usd: 3, warn_within_pct: 20 },
    });
    expect(el.textContent).toContain("Overnight band settings saved (unverified: check the exchange rule).");
  });

  it("Setup floors save minimum dollar volume and regular/extended spread limits", async () => {
    const calls = answer({
      "/api/scanner/settings": { saved: true },
      "/api/scanner": { on: false, floor_settings: { min_dollar_volume: 250000, spread_max_regular_pct: 1, spread_max_ext_pct: 2 }, rows: [] },
    });
    const el = scannerFloorsBox();
    await flush();
    const dv = el.querySelector<HTMLInputElement>('input[aria-label="Minimum dollar volume today"]')!;
    const reg = el.querySelector<HTMLInputElement>('input[aria-label="Max spread regular hours (%)"]')!;
    const ext = el.querySelector<HTMLInputElement>('input[aria-label="Max spread outside regular (%)"]')!;
    const pm = el.querySelector<HTMLInputElement>('input[aria-label="Min pre-market volume (% of 20d avg)"]')!;
    expect(dv.value).toBe("250000");
    expect(pm.value).toBe("10");
    dv.value = "500000";
    reg.value = "0.8";
    ext.value = "1.5";
    pm.value = "15";
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Save floors")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/scanner/settings")!.body).toEqual({
      floors: { min_dollar_volume: 500000, spread_max_regular_pct: 0.8, spread_max_ext_pct: 1.5 },
      pm_vol_min_pct: 15,
    });
  });

  it("Setup scannerPanel loads /api/scanner once for switch and floors", async () => {
    const calls = answer({
      "/api/scanner": { on: false, floor_settings: { min_dollar_volume: 250000, spread_max_regular_pct: 1, spread_max_ext_pct: 2 }, rows: [] },
    });
    const el = scannerPanel();
    await flush();
    expect(calls.filter((c) => c.path === "/api/scanner").length).toBe(1);
    expect(el.textContent).toContain("SCANNER FLOORS");
  });
});

describe("Trade log", () => {
  it("says no scan at entry, draws the scan kept, and saves your picks", async () => {
    const trade = (id: number, scan: any) => ({
      id,
      strategy: "me",
      mode: "paper",
      symbol: "ABCD",
      entry_at: "2026-12-04T12:42:00.000Z",
      entry_price: 6.42,
      pnl_usd: 84,
      cents_per_share: 42,
      hold_secs: 190,
      scan_at_entry: scan,
      time_frame: "",
      candle_pattern: "",
      notes: "",
      src: "row",
    });
    const calls = answer({
      "/api/tradelog/edit": { saved: true },
      "/api/tradelog": {
        rows: [trade(1, "no scan at entry"), trade(2, { meets_all: true, shown: "5 / 5", change_pct: 38.4, relvol: 12.6, float: { state: "known", shares: 8.1e6 }, news: { state: "found" } })],
        week: { avg_winner_usd: 71, avg_winner_cents: 31, avg_loser_usd: null, avg_loser_cents: null, accuracy_pct: 62, total_usd: 212 },
      },
    });
    const el = tradeLogPanel();
    await flush();
    expect(calls[0].path).toBe("/api/tradelog?days=7");
    const cards = el.querySelectorAll(".tl-card");
    expect(cards.length).toBe(2);
    expect(cards[0].textContent).toContain(NO_SCAN);
    expect(cards[1].textContent).toContain("YES · 5 / 5");
    expect(cards[1].textContent).toContain("8.1M");
    expect(cards[0].textContent).toContain("+$84.00");
    expect(cards[0].textContent).toContain("3 min 10 sec");
    expect(el.textContent).toContain("62%");
    const sel = cards[0].querySelector<HTMLSelectElement>('select[aria-label="Time frame of the trade"]')!;
    sel.value = "1 min";
    cards[0].querySelector<HTMLTextAreaElement>("textarea")!.value = "first new high";
    [...cards[0].querySelectorAll("button")].find((b) => b.textContent === "Save")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/tradelog/edit")!.body).toEqual({ id: 1, time_frame: "1 min", candle_pattern: "", notes: "first new high" });
  });

  it("adds a round trip from fills marked entry and exit; a fill already in the log cannot be marked", async () => {
    const calls = answer({
      "/api/tradelog/add": { saved: true, row: { id: 9 } },
      "/api/tradelog/fills": {
        fills: [
          { id: 3, strategy: "me", mode: "paper", symbol: "ABCD", side: "SELL", shares: 100, price: 6.84, filled_at: "2026-12-04T12:45:10Z", in_log: false },
          { id: 2, strategy: "me", mode: "paper", symbol: "ABCD", side: "BUY", shares: 100, price: 6.42, filled_at: "2026-12-04T12:42:00Z", in_log: false },
          { id: 1, strategy: "me", mode: "paper", symbol: "ABCD", side: "BUY", shares: 5, price: 6.0, filled_at: "2026-12-03T12:42:00Z", in_log: true },
        ],
      },
      "/api/tradelog": { rows: [], week: {} },
    });
    const el = tradeLogPanel();
    await flush();
    const d = el.querySelector("details")! as HTMLDetailsElement;
    d.open = true;
    d.dispatchEvent(new Event("toggle"));
    await flush();
    expect(el.querySelector<HTMLSelectElement>('select[aria-label="Fill 1"]')!.disabled).toBe(true);
    el.querySelector<HTMLSelectElement>('select[aria-label="Fill 2"]')!.value = "entry";
    el.querySelector<HTMLSelectElement>('select[aria-label="Fill 3"]')!.value = "exit";
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Add trade")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/tradelog/add")!.body).toEqual({ entry_fill_ids: [2], exit_fill_ids: [3] });
  });

  it("formats hold time and the scan facts", () => {
    expect(holdWords(45)).toBe("45 sec");
    expect(holdWords(190)).toBe("3 min 10 sec");
    expect(holdWords(null)).toBe("—");
    const none = document.createElement("div");
    none.append(...scanFacts(undefined));
    expect(none.textContent).toContain(NO_SCAN);
  });

  it("grades before entry, quick-grades a fill, edits a trade's grade and stop, and draws monthly results by grade", async () => {
    const calls = answer({
      "/api/tradelog/grade": { saved: true },
      "/api/tradelog/edit": { saved: true },
      "/api/tradelog/fills": {
        fills: [{ id: 11, strategy: "me", mode: "paper", symbol: "ABCD", side: "BUY", shares: 100, price: 6.5, filled_at: "2026-12-04T12:42:00Z", in_log: false, grade: "" }],
      },
      "/api/tradelog": {
        rows: [
          { id: 5, strategy: "me", mode: "paper", symbol: "ABCD", entry_at: "2026-12-04T12:42:00Z", entry_price: 6.5, pnl_usd: 100, cents_per_share: 100, hold_secs: 120, scan_at_entry: "no scan at entry", time_frame: "1 min", candle_pattern: "", notes: "", grade: "A", stop_price: 6.0, r_multiple: 2.0, src: "row 5" },
        ],
        week: {},
        grade_month: "2026-12",
        by_grade_src: "tables scanner_trades and scanner_trade_grades for 2026-12",
        by_grade: [
          { grade: "A", count: 2, winners: 2, win_rate_pct: 100, avg_r: 2.25, r_count: 2, total_usd: 180 },
          { grade: "B", count: 1, winners: 0, win_rate_pct: 0, avg_r: null, r_count: 0, total_usd: -40 },
          { grade: "C", count: 0, winners: 0, win_rate_pct: null, avg_r: null, r_count: 0, total_usd: 0 },
          { grade: "D", count: 0, winners: 0, win_rate_pct: null, avg_r: null, r_count: 0, total_usd: 0 },
        ],
        entry_grades: [{ id: 1, symbol: "WXYZ", grade: "A", stop_price: 5.2, created_at: "2026-12-04T12:00:00Z" }],
      },
    });
    const el = tradeLogPanel();
    await flush();
    expect(el.textContent).toContain("+2.00R");
    expect(el.textContent).toContain("WXYZ A · stop $5.20");
    expect(el.querySelector('tr[data-grade="A"]')!.textContent).toContain("+2.25R");
    expect(el.querySelector('tr[data-grade="B"]')!.textContent).toContain("—");

    el.querySelector<HTMLInputElement>('input[aria-label="Symbol to grade before entry"]')!.value = "mnop";
    el.querySelector<HTMLSelectElement>('select[aria-label="Grade before entry"]')!.value = "B";
    el.querySelector<HTMLInputElement>('input[aria-label="Planned stop price"]')!.value = "4.80";
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Save grade")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/tradelog/grade")!.body).toEqual({ symbol: "MNOP", grade: "B", stop_price: 4.8 });

    const d = el.querySelector("details")! as HTMLDetailsElement;
    d.open = true;
    d.dispatchEvent(new Event("toggle"));
    await flush();
    const qg = el.querySelector<HTMLSelectElement>('select[aria-label="Grade fill 11"]')!;
    qg.value = "C";
    qg.dispatchEvent(new Event("change"));
    await flush();
    expect(calls.filter((c) => c.path === "/api/tradelog/grade").at(-1)!.body).toEqual({ fill_id: 11, grade: "C" });

    const card = el.querySelector(".tl-card")!;
    card.querySelector<HTMLSelectElement>('select[aria-label="Grade"]')!.value = "B";
    card.querySelector<HTMLInputElement>('input[aria-label="Stop price"]')!.value = "6.10";
    [...card.querySelectorAll("button")].find((b) => b.textContent === "Save")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/tradelog/edit")!.body).toEqual({ id: 5, time_frame: "1 min", candle_pattern: "", notes: "", grade: "B", stop_price: 6.1 });

    const mv = gradeMonthView("2026-12", [{ grade: "A", count: 1, win_rate_pct: 100, avg_r: 1.5, total_usd: 50 }], "src", () => {});
    expect(mv.textContent).toContain("+1.50R");
    expect(rWords(null)).toBe("—");
  });
});

describe("Daily report card", () => {
  it("shows read-only P&L, saves process goal, five session grades and notes, and lists one row per day", async () => {
    const calls = answer({
      "/api/report-card": {
        today: "2026-12-05",
        day: "2026-12-05",
        card: {
          day: "2026-12-05",
          saved: true,
          process_goal: "Wait for pullback",
          grade_premarket: "A",
          grade_open: "B",
          grade_midday: "",
          grade_afterhours: "",
          grade_overnight: "",
          notes: "Good patience",
          trades: 2,
          pnl_usd: 142.5,
          pnl_src: "table scanner_trades (read only), rows [1, 2]",
        },
        rows: [
          {
            day: "2026-12-05",
            process_goal: "Wait for pullback",
            grade_premarket: "A",
            grade_open: "B",
            grade_midday: "",
            grade_afterhours: "",
            grade_overnight: "",
            notes: "Good patience",
            trades: 2,
            pnl_usd: 142.5,
            pnl_src: "table scanner_trades (read only), rows [1, 2]",
          },
        ],
      },
    });
    const el = reportCardPanel();
    await flush();
    expect(el.textContent).toContain("+$142.50 (2 trades)");
    expect(el.querySelector('tr[data-day="2026-12-05"]')).not.toBeNull();

    el.querySelector<HTMLInputElement>('input[aria-label="Process goal"]')!.value = "No FOMO on halt resumes";
    el.querySelector<HTMLSelectElement>('select[aria-label="Midday grade"]')!.value = "C";
    el.querySelector<HTMLSelectElement>('select[aria-label="After hours grade"]')!.value = "A";
    el.querySelector<HTMLSelectElement>('select[aria-label="Overnight grade"]')!.value = "B";
    el.querySelector<HTMLTextAreaElement>('textarea[aria-label="Report card notes"]')!.value = "Stuck to stops";
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Save report card")!.click();
    await flush();
    expect(calls.find((c) => c.method === "POST" && c.path === "/api/report-card")!.body).toEqual({
      day: "2026-12-05",
      process_goal: "No FOMO on halt resumes",
      grade_premarket: "A",
      grade_open: "B",
      grade_midday: "C",
      grade_afterhours: "A",
      grade_overnight: "B",
      notes: "Stuck to stops",
    });
  });
});

describe("Pre-market checklist", () => {
  it("loads the 7 default items for a clicked scanner row, saves ticks per symbol per day, and edits items", async () => {
    expect(DEFAULT_CHECKLIST_ITEMS).toEqual([
      "Daily chart resistance",
      "200 EMA",
      "Gaps",
      "Recent IPO / reverse split",
      "Country",
      "Borrow if known",
      "News freshness",
    ]);
    const calls = answer({
      "/api/scanner/checklist/items": { saved: true, custom: true, items: ["200 EMA", "No buyout"] },
      "/api/scanner/checklist": (p: string) =>
        p === "/api/scanner/checklist"
          ? {
              saved: true,
              checklist: { checked_count: 2, total_count: 7, src: "table scanner_checklist_ticks" },
              day: "2026-12-05",
              symbol: null,
              custom: false,
              raw_items: DEFAULT_CHECKLIST_ITEMS,
              items: DEFAULT_CHECKLIST_ITEMS.map((label) => ({ label, checked: false })),
              checked_count: 0,
              total_count: 7,
              src: "table scanner_checklist_items",
            }
          : {
              day: "2026-12-05",
              symbol: "ABCD",
              custom: false,
              raw_items: DEFAULT_CHECKLIST_ITEMS,
              items: DEFAULT_CHECKLIST_ITEMS.map((label, i) => ({ label, checked: i === 0 })),
              checked_count: 1,
              total_count: 7,
              src: "table scanner_checklist_ticks",
            },
    });
    const chk = checklistPanel();
    await flush();
    expect(chk.el.textContent).toContain("Click a scanner row");

    await chk.show("ABCD");
    await flush();
    expect(chk.el.textContent).toContain("1 / 7 checked");
    const emaBox = chk.el.querySelector<HTMLInputElement>('input[aria-label="Check 200 EMA"]')!;
    expect(emaBox.checked).toBe(false);
    emaBox.checked = true;
    emaBox.dispatchEvent(new Event("change"));
    await flush();
    expect(calls.find((c) => c.method === "POST" && c.path === "/api/scanner/checklist")!.body).toEqual({
      symbol: "ABCD",
      day: "2026-12-05",
      checked: ["Daily chart resistance", "200 EMA"],
    });
    expect(chk.el.textContent).toContain("2 / 7 checked");

    const area = chk.el.querySelector<HTMLTextAreaElement>('textarea[aria-label="Checklist items, one per line"]')!;
    area.value = "200 EMA\nNo buyout\n";
    [...chk.el.querySelectorAll("button")].find((b) => b.textContent === "Save items")!.click();
    await flush();
    expect(calls.find((c) => c.path === "/api/scanner/checklist/items")!.body).toEqual({
      items: ["200 EMA", "No buyout"],
    });

    const t = document.createElement("table");
    t.append(...tableBody({ rows: [row("ABCD", 1, "5 / 5", "meets_all", { checklist: { checked: 3, total: 7 } })] }, "", () => {}));
    expect(t.textContent).toContain("✓ 3/7");
  });
});

describe("News state lanes", () => {
  it("renders fresh, older and no-news lane marks on table rows and Quote, and triggers filtered scanner requests", async () => {
    const t = document.createElement("table");
    t.append(
      ...tableBody(
        {
          rows: [
            row("FRSH", 1, "5 / 5", "meets_all", { news_lane: { lane: "fresh", label: "Fresh news", hours: 1.5, headline: "Win", source: "PR" } }),
            row("OLDR", 2, "4 / 5 ?", "one_short", { news_lane: { lane: "older", label: "Older news", hours: 48.0, headline: "Old", source: "SEC" } }),
            row("NONE", 3, "3 / 5", "two_or_more", { news_lane: { lane: "none", label: "No news found", why: "no headline in stored feeds" } }),
          ],
        },
        "",
        () => {},
      ),
    );
    expect(t.querySelector('tr[data-s="FRSH"] .lane.fresh')!.textContent).toBe("Fresh news");
    expect(t.querySelector('tr[data-s="OLDR"] .lane.older')!.textContent).toBe("Older news");
    expect(t.querySelector('tr[data-s="NONE"] .lane.none')!.textContent).toBe("No news found");

    const q = document.createElement("div");
    q.append(
      ...quoteBody(
        {
          on: true,
          symbol: "OLDR",
          in_table: true,
          row: TABLE.rows[0],
          headlines: [],
          news: { state: "not_checked", why: "x" },
          news_lane: { lane: "older", label: "Older news", hours: 36.2 },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    expect(q.textContent).toContain("News lane");
    expect(q.textContent).toContain("Older news (36.2h ago)");

    let picked = "";
    const bar = newsLaneBar("all", { all: 3, fresh: 1, older: 1, none: 1 }, (k) => (picked = k));
    expect(bar.textContent).toContain("Fresh news (<24h) (1)");
    bar.querySelector<HTMLElement>('button[data-lane="fresh"]')!.click();
    expect(picked).toBe("fresh");

    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": { ...TABLE, news_lane: "all", news_lane_counts: { all: 3, fresh: 1, older: 1, none: 1 } },
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    root.querySelector<HTMLElement>('button[data-lane="older"]')!.click();
    await flush();
    expect(calls.some((c) => c.path === "/api/scanner?sort=auto&news_lane=older")).toBe(true);
    root.remove();
  });
});

describe("Listing badges", () => {
  it("shows exchange, country, corporate-action marks, and unknown states on rows and Quote", () => {
    const t = document.createElement("table");
    t.append(
      ...tableBody(
        {
          rows: [
            row("CNRS", 1, "5 / 5", "meets_all", {
              listing: {
                exchange: { state: "known", group: "NASDAQ", label: "NASDAQ", indicative_halts: true, source: "Schwab" },
                country: { state: "known", name: "CHINA", code: "CN", foreign: true, high_risk: true, source: "SEC submissions" },
                corporate_actions: {
                  state: "checked",
                  why: null,
                  marks: [
                    { code: "reverse_split", label: "REV SPLIT", tone: "warn", detail: "Shares fell ~10:1", source: "SEC company facts" },
                    { code: "recent_ipo", label: "IPO 18d", tone: "warn", detail: "424B4 filed 18d ago", source: "SEC submissions" },
                  ],
                },
              },
            }),
            row("UNKN", 2, "3 / 5", "two_or_more", {
              listing: {
                exchange: { state: "known", group: "NYSE", label: "NYSE", indicative_halts: false, source: "Schwab" },
                country: { state: "unknown", name: null, code: null, foreign: null, high_risk: false, source: null, why: "SEC submissions not read yet" },
                corporate_actions: { state: "unknown", why: "SEC submissions not read yet", marks: [] },
              },
            }),
          ],
        },
        "",
        () => {},
      ),
    );
    const cn = t.querySelector('tr[data-s="CNRS"]')!;
    expect(cn.querySelector(".lb.ex-nasdaq")!.textContent).toBe("NASDAQ");
    expect(cn.querySelector(".lb.ctry-risk")!.textContent).toBe("CN");
    expect(cn.querySelectorAll(".lb.ca-warn").length).toBe(2);
    expect(cn.textContent).toContain("REV SPLIT");
    expect(cn.textContent).toContain("IPO 18d");

    const uk = t.querySelector('tr[data-s="UNKN"]')!;
    expect(uk.querySelector(".lb.ex-warn")!.textContent).toBe("NYSE");
    expect(uk.textContent).toContain("CTRY?");

    const q = document.createElement("div");
    q.append(
      ...quoteBody(
        {
          on: true,
          symbol: "UNKN",
          in_table: true,
          row: TABLE.rows[0],
          headlines: [],
          news: { state: "found" },
          listing: {
            exchange: { state: "known", group: "AMEX", label: "AMEX", indicative_halts: false },
            country: { state: "unknown", why: "SEC submissions not read yet" },
            corporate_actions: { state: "unknown", why: "SEC submissions not read yet", marks: [] },
          },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    expect(q.textContent).toContain("AMEX (no indicative halt prices)");
    expect(q.textContent).toContain("unknown (SEC submissions not read yet)");
  });
});

describe("Scanner decile audit", () => {
  it("warns plainly when sample is too small and renders 10-decile forward returns when populated", () => {
    const small = document.createElement("div");
    small.append(
      ...auditBody(
        {
          days: 90,
          metrics: {
            relvol: {
              n_total: 4,
              n_with_bars: 2,
              n_5m: 2,
              n_30m: 1,
              n_close: 0,
              sample_too_small: true,
              sample_warning: "Sample too small: 2 of 4 hits have stored later bars (need at least 30 across 10 deciles before trusting the spread).",
              overall: { ret_5m: { n: 2, mean_pct: 1.5, win_pct: 50 }, ret_30m: { n: 1, mean_pct: 2.0, win_pct: 100 }, ret_close: { n: 0 } },
              top_vs_bottom: null,
              deciles: [],
            },
            change_pct: { n_total: 4, n_with_bars: 2, sample_too_small: true, sample_warning: "Sample too small", deciles: [] },
          },
        },
        "relvol",
        () => {},
      ),
    );
    expect(small.textContent).toContain("Sample too small: 2 of 4 hits");
    expect(small.textContent).toContain("Hits: 4 · With stored bars: 2");
    expect(small.querySelector("table")).toBeNull();

    const fullData = {
      days: 90,
      metrics: {
        relvol: {
          n_total: 40,
          n_with_bars: 40,
          n_5m: 40,
          n_30m: 40,
          n_close: 40,
          sample_too_small: false,
          sample_warning: null,
          overall: { ret_5m: { n: 40, mean_pct: 1.0, win_pct: 60 }, ret_30m: { n: 40, mean_pct: 2.0, win_pct: 65 }, ret_close: { n: 40, mean_pct: 3.0, win_pct: 70 } },
          top_vs_bottom: { ret_5m_pct: 2.5, ret_30m_pct: 4.0, ret_close_pct: 8.5 },
          deciles: Array.from({ length: 10 }, (_, i) => ({
            decile: i + 1,
            label: `D${i + 1}`,
            min_val: 2 + i,
            max_val: 3 + i,
            hits: 4,
            with_bars: 4,
            ret_5m: { n: 4, mean_pct: i * 0.5, win_pct: 75, small: true },
            ret_30m: { n: 4, mean_pct: i * 0.8, win_pct: 75, small: true },
            ret_close: { n: 4, mean_pct: i * 1.2, win_pct: 80, small: true },
          })),
        },
        change_pct: {
          n_total: 40,
          n_with_bars: 40,
          n_5m: 40,
          n_30m: 40,
          n_close: 40,
          sample_too_small: false,
          sample_warning: null,
          overall: { ret_5m: { n: 40, mean_pct: 1.0, win_pct: 60 } },
          top_vs_bottom: { ret_5m_pct: 1.5, ret_30m_pct: 2.5, ret_close_pct: 5.5 },
          deciles: [{ decile: 1, label: "D1", min_val: 10, max_val: 12, hits: 4, with_bars: 4, ret_5m: { n: 4, mean_pct: 0.5, win_pct: 50, small: true }, ret_30m: { n: 4, mean_pct: 1.0, win_pct: 50, small: true }, ret_close: { n: 4, mean_pct: 1.5, win_pct: 50, small: true } }],
        },
      },
    };
    let nextMetric = "";
    const full = document.createElement("div");
    full.append(...auditBody(fullData, "relvol", (m) => (nextMetric = m)));
    expect(full.textContent).toContain("Top vs bottom decile (D10 − D1): +5 min +2.50%");
    expect(full.querySelectorAll("tbody tr").length).toBe(10);
    expect(full.textContent).toContain("+10.80% (n=4, 80% win)");
    full.querySelector<HTMLElement>('button[data-audit-metric="change_pct"]')!.click();
    expect(nextMetric).toBe("change_pct");
  });
});

describe("ATR multiple column and filter", () => {
  it("renders ATRx on rows and Quote, and triggers filtered scanner requests", async () => {
    const t = document.createElement("table");
    t.append(
      ...tableBody(
        {
          rows: [
            row("ATRH", 1, "5 / 5", "meets_all", { atr_14: 1.5, today_move: 5.25, atr_multiple: 3.5 }),
            row("ATRN", 2, "4 / 5", "one_short", { atr_14: null, today_move: null, atr_multiple: null }),
          ],
        },
        "",
        () => {},
      ),
    );
    const atrCell = t.querySelector('tr[data-s="ATRH"] td[data-col=atr]')!;
    expect(atrCell.textContent).toBe("3.5x");
    expect(atrCell.classList.contains("cy")).toBe(true);
    expect(t.querySelector('tr[data-s="ATRN"] td[data-col=atr]')!.textContent).toBe("—");

    const q = document.createElement("div");
    q.append(...quoteBody({ on: true, symbol: "ATRH", in_table: true, row: { ...TABLE.rows[0], atr_14: 1.5, atr_multiple: 3.5 }, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(q.textContent).toContain("ATR (14d)");
    expect(q.textContent).toContain("$1.50");
    expect(q.textContent).toContain("ATR multiple");
    expect(q.textContent).toContain("3.5x");

    let pickedAtr: number | null = null;
    const bar = atrFilterBar(null, (v) => (pickedAtr = v));
    bar.querySelector<HTMLElement>('button[data-atr="3"]')!.click();
    expect(pickedAtr).toBe(3);

    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": TABLE,
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    root.querySelector<HTMLElement>('button[data-atr="2"]')!.click();
    await flush();
    expect(calls.some((c) => c.path === "/api/scanner?sort=auto&min_atr_mult=2")).toBe(true);
    root.remove();
  });
});

describe("Float rotation and micro-float badges", () => {
  it("shows unknown when float is unknown, rotation when known, and micro-float badges below 5M and 1M", () => {
    const t = document.createElement("table");
    t.append(
      ...tableBody(
        {
          rows: [
            row("NANO", 1, "5 / 5", "meets_all", {
              float: { state: "known", shares: 800_000, as_of: "2026-12-01", source: "SEC" },
              rotation: { times: 12.5, at_least: false, may_be_stale: false, mark: 3 },
              float_rotation: { state: "known", times: 12.5, at_least: false, may_be_stale: false, mark: 3, label: "12.5x" },
              micro_float: { tier: "sub_1m", label: "MICRO <1M", shares: 800_000, at_least_ceiling: false },
            }),
            row("MICR", 2, "5 / 5", "meets_all", {
              float: { state: "known", shares: 3_200_000, as_of: "2026-12-01", source: "SEC" },
              rotation: { times: 1.5, at_least: false, may_be_stale: false, mark: 2 },
              float_rotation: { state: "known", times: 1.5, at_least: false, may_be_stale: false, mark: 2, label: "1.5x" },
              micro_float: { tier: "sub_5m", label: "MICRO <5M", shares: 3_200_000, at_least_ceiling: false },
            }),
            row("UNKN", 3, "4 / 5 ?", "one_short", {
              float: { state: "unknown", why: "no SEC contact set" },
              rotation: null,
              float_rotation: { state: "unknown", label: "unknown", times: null, why: "no SEC contact set" },
              micro_float: null,
            }),
          ],
        },
        "",
        () => {},
      ),
    );
    expect(t.querySelector('tr[data-s="NANO"] .lb.micro-nano')!.textContent).toBe("MICRO <1M");
    expect(t.querySelector('tr[data-s="NANO"] td[data-col=rot]')!.textContent).toBe("12.5x");
    expect(t.querySelector('tr[data-s="MICR"] .lb.micro-fl')!.textContent).toBe("MICRO <5M");
    expect(t.querySelector('tr[data-s="UNKN"] td[data-col=rot]')!.textContent).toBe("unknown");
    expect(t.querySelector('tr[data-s="UNKN"] .micro-fl')).toBeNull();

    const q = document.createElement("div");
    q.append(
      ...quoteBody(
        {
          on: true,
          symbol: "UNKN",
          in_table: true,
          row: { ...TABLE.rows[1], rotation: null, float_rotation: { state: "unknown", label: "unknown", times: null, why: "no SEC contact set" } },
          headlines: [],
          news: { state: "not_checked" },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    expect(q.textContent).toContain("Float rotation");
    expect(q.textContent).toContain("unknown (no SEC contact set)");
  });
});

describe("Down-move / reversal lane", () => {
  it("renders view-only climax down-movers separately and selects row on click", async () => {
    const emptyEl = document.createElement("div");
    emptyEl.append(...reversalLaneBody({ on: true, reversal_lane: { view_only: true, count: 0, rows: [] } }, "", () => {}));
    expect(emptyEl.textContent).toContain("No climax down-moves");

    let picked = "";
    const host = document.createElement("div");
    host.append(
      ...reversalLaneBody(
        {
          on: true,
          reversal_lane: {
            view_only: true,
            count: 1,
            rows: [
              {
                symbol: "CRSH",
                lane_rank: 1,
                change_pct: -28.4,
                price: 4.45,
                volume: 3_200_000,
                relvol: 4.8,
                atr_multiple: 3.6,
                note: "-28.4% · climax relvol 4.8x · 2m high break · no fresh news · view only",
                down_move: { view_only: true, turn: "2m_break", off_lod_pct: 11.2, no_fresh_news: true },
                news: { state: "none_found", why: "no headline" },
              },
            ],
          },
        },
        "",
        (s) => (picked = s),
      ),
    );
    const revRow = host.querySelector<HTMLElement>('tr[data-rev="CRSH"]')!;
    expect(revRow.textContent).toContain("-28.4%");
    expect(revRow.textContent).toContain("2M BREAK");
    expect(revRow.textContent).toContain("+11.2% LOD");
    revRow.click();
    expect(picked).toBe("CRSH");

    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": {
        ...TABLE,
        reversal_lane: {
          view_only: true,
          count: 1,
          rows: [
            {
              symbol: "CRSH",
              lane_rank: 1,
              change_pct: -24.0,
              price: 4.5,
              volume: 2_500_000,
              relvol: 4.1,
              atr_multiple: 3.1,
              note: "-24.0% · climax relvol 4.1x · flushing · view only",
              down_move: { view_only: true, turn: "flushing", off_lod_pct: 2.0 },
              news: { state: "not_checked", why: "not asked" },
            },
          ],
        },
      },
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    expect(root.textContent).toContain("Down-move / reversal lane");
    expect(root.textContent).toContain("VIEW ONLY");
    root.querySelector<HTMLElement>('tr[data-rev="CRSH"]')!.click();
    await flush();
    expect(calls.some((c) => c.path.includes("/api/scanner/quote?symbol=CRSH"))).toBe(true);
    root.remove();
  });
});

describe("Theme leaders", () => {
  it("shows theme column, LEADER and rank badges, By theme grouping, and Quote theme fact", async () => {
    expect(COLUMNS.find((c) => c.id === "theme")).toEqual({ id: "theme", label: "THEME", sort: "theme", num: false });
    expect(SORTS.some(([k]) => k === "theme")).toBe(true);

    const t = document.createElement("table");
    const themeData = {
      rows: [
        row("BIOA", 1, "5 / 5", "meets_all", {
          theme: { state: "known", key: "2836", label: "Biological Products", role: "leader", rank: 1, size: 2, leader_symbol: "BIOA", leader_score: 92.4, group_score: 92.4 },
        }),
        row("BIOL", 2, "4 / 5", "one_short", {
          theme: { state: "known", key: "2836", label: "Biological Products", role: "laggard", rank: 2, size: 2, leader_symbol: "BIOA", leader_score: 61.0, group_score: 92.4 },
        }),
        row("UNKN", 3, "3 / 5 ?", "two_or_more", {
          theme: { state: "unknown", label: "unknown" },
        }),
      ],
    };
    t.append(...tableBody(themeData, "", () => {}, false, true));
    const text = t.textContent ?? "";
    expect(text).toContain("BIOLOGICAL PRODUCTS (2 · LEADER BIOA)");
    expect(text).toContain("THEME UNKNOWN");
    expect(t.querySelector('tr[data-s="BIOA"] td[data-col=theme] .th-leader')!.textContent).toBe("LEADER");
    expect(t.querySelector('tr[data-s="BIOL"] td[data-col=theme] .th-lag')!.textContent).toBe("#2");
    expect(t.querySelector('tr[data-s="UNKN"] td[data-col=theme]')!.textContent).toBe("—");

    const q = document.createElement("div");
    q.append(...quoteBody({ on: true, symbol: "BIOL", in_table: true, row: themeData.rows[1], headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(q.textContent).toContain("Theme");
    expect(q.textContent).toContain("Biological Products · #2 of 2 (leader BIOA)");

    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("ABCD", { state: "found" }),
      "/api/scanner": TABLE,
      "/api/tradelog": { rows: [], week: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();
    const byThemeBtn = Array.from(root.querySelectorAll("button")).find((b) => b.textContent === "By theme")!;
    byThemeBtn.click();
    await flush();
    expect(calls.some((c) => c.path === "/api/scanner?sort=theme")).toBe(true);
    root.remove();
  });

  it("partitions By theme into live and dead tiers, and a split stays with its theme", () => {
    const bioLeader = row("BIOA", 1, "5 / 5", "meets_all", {
      theme: { state: "known", key: "2836", label: "Biological Products", role: "leader", rank: 1, size: 3, leader_symbol: "BIOA", leader_score: 96.0, group_score: 96.0 },
    });
    const bioUnadjSplit = row("BIOS", 3, "4 / 5 ?", "one_short", {
      reverse_split: { recent_5d: true, check: true, label: "split, check" },
      theme: { state: "known", key: "2836", label: "Biological Products", role: "laggard", rank: 2, size: 3, leader_symbol: "BIOA", leader_score: 52.0, group_score: 96.0 },
    });
    const bioDead = row("BIOD", 4, "5 / 5", "meets_all", {
      print_stale: true,
      dead: true,
      theme: { state: "known", key: "2836", label: "Biological Products", role: "laggard", rank: 3, size: 3, leader_symbol: "BIOA", leader_score: 41.0, group_score: 96.0 },
    });
    const semiLive = row("SEMI", 2, "4 / 5", "one_short", {
      theme: { state: "known", key: "3674", label: "Semiconductors", role: "solo", rank: 1, size: 1, leader_symbol: "SEMI", leader_score: 74.0, group_score: 74.0 },
    });

    expect(rowTier(bioLeader)).toBe(0);
    expect(rowTier(bioUnadjSplit)).toBe(0);
    expect(rowTier(bioDead)).toBe(1);

    const t = document.createElement("table");
    t.append(...tableBody({ rows: [bioLeader, bioUnadjSplit, bioDead, semiLive] }, "", () => {}, false, true));
    const order = [...t.querySelectorAll("tr[data-s]")].map((tr) => tr.getAttribute("data-s"));
    expect(order).toEqual(["BIOA", "BIOS", "SEMI", "BIOD"]);

    const tLimit2 = document.createElement("table");
    tLimit2.append(...tableBody({ rows: [bioUnadjSplit, bioDead, bioLeader, semiLive] }, "", () => {}, false, true, COLUMNS, 2));
    expect([...tLimit2.querySelectorAll("tr[data-s]")].map((tr) => tr.getAttribute("data-s"))).toEqual(["BIOS", "BIOA"]);
  });
});

describe("Setup columns (1m MACD, VWAP, retest held)", () => {
  it("renders MACD state, VWAP position, and retest held badges on rows and Quote facts", () => {
    expect(COLUMNS.find((c) => c.id === "setup")).toEqual({ id: "setup", label: "SETUP", sort: null, num: false });
    const t = document.createElement("table");
    const heldRow = row("HLD1", 1, "5 / 5", "meets_all", {
      setup: {
        macd: { state: "green", label: "MACD +", macd: 0.142, signal: 0.095, hist: 0.047 },
        vwap: { state: "above", label: "ABOVE VWAP", vwap: 6.12, diff_pct: 4.9 },
        retest: { state: "held", held: true, label: "PMH HELD", level: 6.25, kind: "pm_high", level_tests: 2, red_rejections: 0 },
      },
    });
    const unkRow = row("UNK1", 2, "4 / 5", "one_short", {
      setup: {
        macd: { state: "unknown", label: "MACD ?", why: "need 34 completed 1m bars" },
        vwap: { state: "below", label: "BELOW VWAP", vwap: 5.10, diff_pct: -2.0 },
        retest: { state: "none", held: false, level_tests: 1, red_rejections: 1 },
      },
    });
    t.append(...tableBody({ rows: [heldRow, unkRow] }, "", () => {}));
    const c1 = t.querySelector('tr[data-s="HLD1"] td[data-col=setup]')!;
    expect(c1.textContent).toContain("MACD +");
    expect(c1.textContent).toContain(">VWAP");
    expect(c1.textContent).toContain("PMH HELD");

    const c2 = t.querySelector('tr[data-s="UNK1"] td[data-col=setup]')!;
    expect(c2.textContent).toContain("MACD ?");
    expect(c2.textContent).toContain("<VWAP");
    expect(c2.querySelector(".st-retest")).toBeNull();

    const q = document.createElement("div");
    q.append(...quoteBody({ on: true, symbol: "HLD1", in_table: true, row: heldRow, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(q.textContent).toContain("1m MACD");
    expect(q.textContent).toContain("MACD +");
    expect(q.textContent).toContain("VWAP");
    expect(q.textContent).toContain("ABOVE VWAP");
    expect(q.textContent).toContain("Retest");
    expect(q.textContent).toContain("PMH HELD");
  });
});

describe("Recent IPO card in Quote panel", () => {
  it("renders SEC IPO date, offer price, underwriter, safe SEC link, and explicit unknown fallbacks", () => {
    const qFull = document.createElement("div");
    qFull.append(
      ...quoteBody(
        {
          on: true,
          symbol: "NIPO",
          in_table: true,
          row: TABLE.rows[0],
          headlines: [],
          news: { state: "found" },
          ipo_card: {
            state: "recent_ipo",
            ipo_date: "2026-11-20",
            form: "424B4",
            days_ago: 17,
            offer_price: 5.0,
            offer_shares: 4_000_000,
            underwriter: "Maxim Group LLC",
            vs_offer_pct: 50.0,
            filing_url: "https://www.sec.gov/Archives/edgar/data/1/2/d.htm",
          },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    const card = qFull.querySelector(".ipo-card")!;
    expect(card.textContent).toContain("IPO 17d · 424B4");
    expect(card.textContent).toContain("2026-11-20");
    expect(card.textContent).toContain("$5.00 (+50.0% vs offer)");
    expect(card.textContent).toContain("Maxim Group LLC");
    expect(card.querySelector("a.sec-link")?.getAttribute("href")).toBe("https://www.sec.gov/Archives/edgar/data/1/2/d.htm");

    const qUnk = document.createElement("div");
    qUnk.append(
      ...quoteBody(
        {
          on: true,
          symbol: "UNKI",
          in_table: true,
          row: TABLE.rows[1],
          headlines: [],
          news: { state: "not_checked" },
          ipo_card: {
            state: "unknown",
            why: "SEC filings not read yet",
            ipo_date: "unknown",
            offer_price: "unknown",
            underwriter: "unknown",
          },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    const unkCard = qUnk.querySelector(".ipo-card")!;
    expect(unkCard.textContent).toContain("Recent IPO");
    expect(unkCard.textContent).toContain("unknown");
    expect(unkCard.textContent).toContain("SEC filings not read yet");
  });
});

describe("Daily runaway gap and body-expansion ratio", () => {
  it("renders RUNAWAY GAP badge, volume-gated BODY× column, low-vol note, and Quote facts", () => {
    expect(COLUMNS.find((c) => c.id === "body")).toEqual({ id: "body", label: "BODY×", sort: "body_ratio", num: true });
    expect(SORTS.some(([k]) => k === "body_ratio")).toBe(true);

    const t = document.createElement("table");
    const hi = row("RGAP", 1, "5 / 5", "meets_all", {
      runaway_gap: { flagged: true, state: "flagged", gap_pct: 6.2, gap_atr: 0.6, prior_high: 10.0, today_low: 10.62, volume_ok: true },
      body_expansion: {
        best_ratio: 3.8,
        best_tf: "1m",
        close_confirmed: false,
        direction: "bull",
        volume_ok: true,
        raw_expanded_without_vol: false,
        m1: { ratio: 3.8, volume_ok: true, close_confirmed: false },
        m5: { ratio: 1.9, volume_ok: true, close_confirmed: true },
      },
    });
    const lo = row("LVOL", 2, "4 / 5", "one_short", {
      runaway_gap: { flagged: false, state: "clear", volume_ok: false },
      body_expansion: {
        best_ratio: null,
        volume_ok: false,
        raw_expanded_without_vol: true,
        m1: { ratio: 4.1, volume_ok: false },
      },
    });
    t.append(...tableBody({ rows: [hi, lo] }, "", () => {}));
    const rg = t.querySelector('tr[data-s="RGAP"]')!;
    expect(rg.querySelector(".lb.rgap")!.textContent).toBe("RUNAWAY GAP");
    expect(rg.querySelector("td[data-col=body]")!.textContent).toBe("3.8x");

    const lv = t.querySelector('tr[data-s="LVOL"]')!;
    expect(lv.querySelector(".lb.rgap")).toBeNull();
    expect(lv.querySelector("td[data-col=body]")!.textContent).toBe("low vol");

    const q = document.createElement("div");
    q.append(...quoteBody({ on: true, symbol: "RGAP", in_table: true, row: hi, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(q.textContent).toContain("Runaway gap");
    expect(q.textContent).toContain("YES (+6.2% / 0.60 ATR above prior high)");
    expect(q.textContent).toContain("Body expansion");
    expect(q.textContent).toContain("3.8x");

    const qUnk = document.createElement("div");
    const unkGap = row("UGAP", 3, "4 / 5", "one_short", {
      runaway_gap: { flagged: false, state: "unknown", why: "volume not read yet" },
    });
    qUnk.append(...quoteBody({ on: true, symbol: "UGAP", in_table: true, row: unkGap, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(qUnk.textContent).toContain("unknown (volume not read yet)");
  });
});

describe("China/HK caution, fades AH, and broker restrictions", () => {
  it("renders caution badges on scanner rows and explicit flagged/unknown states in Quote", () => {
    const flaggedRow = row("CNXX", 1, "5 / 5", "meets_all", {
      caution: {
        china_hk: { state: "caution", flagged: true, code: "CN", label: "CN/HK CAUTION", detail: "incorporated in CN", why: "SEC EDGAR country code CN" },
        fades_after_hours: { state: "flagged", flagged: true, faded_days: 2, total_days: 3, worst_fade_pct: -24.5, last_fade_day: "2026-12-03", label: "FADES AH", why: "faded 2 of 3 prior scan days" },
        buy_blocked: { state: "flagged", flagged: true, liquidate_only: true, label: "BUY BLOCKED", reason: "liquidate-only", why: "broker flagged liquidate-only" },
        no_overnight: { state: "flagged", flagged: true, label: "NO OVERNIGHT", why: "broker says overnight trading not offered" },
      },
    });
    const t = document.createElement("table");
    t.append(...tableBody({ rows: [flaggedRow] }, "CNXX", () => {}));
    const tr = t.querySelector('tr[data-s="CNXX"]')!;
    expect(tr.textContent).toContain("CN/HK CAUTION");
    expect(tr.textContent).toContain("FADES AH");
    expect(tr.textContent).toContain("BUY BLOCKED");
    expect(tr.textContent).toContain("NO OVERNIGHT");

    const qFlagged = document.createElement("div");
    qFlagged.append(...quoteBody({ on: true, symbol: "CNXX", in_table: true, row: flaggedRow, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(qFlagged.textContent).toContain("China / HK caution");
    expect(qFlagged.textContent).toContain("YES (CN)");
    expect(qFlagged.textContent).toContain("Fades after hours");
    expect(qFlagged.textContent).toContain("2/3 days");
    expect(qFlagged.textContent).toContain("Buy blocked");
    expect(qFlagged.textContent).toContain("liquidate-only");
    expect(qFlagged.textContent).toContain("Overnight trading");
    expect(qFlagged.textContent).toContain("Not offered");
    expect([...qFlagged.querySelectorAll(".f .warn")].map((x) => x.textContent!.slice(0, 8))).toEqual(["YES (CN)", "YES (2/3", "YES (liq", "Not offe"]);

    const unknownQuote = {
      on: true,
      symbol: "UNKN",
      in_table: false,
      caution: {
        china_hk: { state: "unknown", flagged: false, code: null, label: null, detail: null, why: "country unknown" },
        fades_after_hours: { state: "unknown", flagged: false, faded_days: 0, total_days: 0, worst_fade_pct: null, last_fade_day: null, label: null, why: "no prior scan days in database" },
        buy_blocked: { state: "unknown", flagged: false, liquidate_only: false, label: null, reason: null, why: "broker restriction feed unavailable" },
        no_overnight: { state: "unknown", flagged: false, label: null, why: "broker overnight eligibility feed unavailable" },
      },
      headlines: [],
      news: { state: "found" },
    };
    const qUnknown = document.createElement("div");
    qUnknown.append(...quoteBody(unknownQuote, () => {}, document.createElement("div")));
    expect(qUnknown.textContent).toContain("China / HK caution");
    expect(qUnknown.querySelector(".f .warn")).toBeNull();
    expect(qUnknown.textContent).toContain("unknown — country unknown");
    expect(qUnknown.textContent).toContain("unknown — broker restriction feed unavailable");
    expect(qUnknown.textContent).toContain("unknown — broker overnight eligibility feed unavailable");

    const shortHistoryRow = row("SHRT", 2, "4 / 5", "one_short", {
      caution: {
        china_hk: { state: "clear", flagged: false, code: "US", label: null },
        fades_after_hours: { state: "unknown", flagged: false, faded_days: 1, total_days: 1, worst_fade_pct: -22.0, last_fade_day: "2026-12-03", label: null, why: "not enough history (1)" },
        buy_blocked: { state: "clear", flagged: false, liquidate_only: false, label: null },
        no_overnight: { state: "clear", flagged: false, label: null },
      },
    });
    const tShort = document.createElement("table");
    tShort.append(...tableBody({ rows: [shortHistoryRow] }, "SHRT", () => {}));
    expect(tShort.textContent).not.toContain("FADES AH");
    const qShort = document.createElement("div");
    qShort.append(...quoteBody({ on: true, symbol: "SHRT", in_table: true, row: shortHistoryRow, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(qShort.textContent).toContain("unknown — not enough history (1)");
  });
});

describe("Collapsed rows filter and tag", () => {
  it("hides collapsed rows by default with count, tags COLLAPSED and history unknown, and saves Show collapsed beside Compact", async () => {
    let showCollapsedServer = false;
    const cleanRow = row("CLEAN", 1, "5 / 5", "meets_all", {
      collapsed: { flagged: false, state: "clear", label: null, why: null },
    });
    const unkRow = row("UNKH", 2, "4 / 5 ?", "one_short", {
      collapsed: { flagged: false, state: "unknown", label: "history unknown", why: "history unknown" },
    });
    const wreck52 = row("W52C", 3, "4 / 5", "one_short", {
      collapsed: { flagged: true, state: "collapsed", label: "COLLAPSED", why: "12.5% of 52-week high (< 20%)" },
    });
    const wreck5d = row("DROP5", 4, "3 / 5", "two_or_more", {
      collapsed: { flagged: true, state: "collapsed", label: "COLLAPSED", why: "-62.5% over 5 trading days (down > 50%)" },
    });

    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("CLEAN", { state: "found" }),
      "/api/scanner/settings": (_p: string) => {
        showCollapsedServer = !showCollapsedServer;
        return { saved: true, show_collapsed: showCollapsedServer };
      },
      "/api/scanner": () =>
        showCollapsedServer
          ? { ...TABLE, show_collapsed: true, collapsed_hidden: 0, rows: [cleanRow, unkRow, wreck52, wreck5d] }
          : { ...TABLE, show_collapsed: false, collapsed_hidden: 2, rows: [cleanRow, unkRow] },
      "/api/tradelog": { rows: [], week: {} },
    });

    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();

    const bar = root.querySelector(".list-bar")!;
    expect(bar.textContent).toContain("2 crash bounce hidden");
    const buttons = [...bar.querySelectorAll("button")].map((b) => b.textContent);
    const compactIdx = buttons.indexOf("Compact");
    expect(compactIdx).toBeGreaterThanOrEqual(0);
    expect(buttons[compactIdx + 1]).toBe("Show crash bounce");

    const symsBefore = [...root.querySelectorAll("table.sc-list tr[data-s]")].map((r) => r.getAttribute("data-s"));
    expect(symsBefore).toEqual(["CLEAN", "UNKH"]);
    const unkTr = root.querySelector('tr[data-s="UNKH"]')!;
    expect(unkTr.textContent).toContain("history unknown");
    expect(unkTr.querySelector(".collapsed-tag")).toBeNull();

    const showBtn = [...bar.querySelectorAll("button")].find((b) => b.textContent === "Show crash bounce")!;
    showBtn.click();
    await flush();

    expect(localStorage.getItem("sc.show_collapsed")).toBe("1");
    expect(calls.some((c) => c.path === "/api/scanner/settings" && c.body?.show_collapsed === true)).toBe(true);
    const symsAfter = [...root.querySelectorAll("table.sc-list tr[data-s]")].map((r) => r.getAttribute("data-s"));
    expect(symsAfter).toEqual(["CLEAN", "UNKH", "W52C", "DROP5"]);
    const w52Tag = root.querySelector('tr[data-s="W52C"] .lb.collapsed-tag')!;
    expect(w52Tag.textContent).toBe("CRASH BOUNCE");
    expect(w52Tag.closest(".lb-strip")).toBeNull();
    expect(root.querySelector(".list-bar")!.textContent).not.toContain("crash bounce hidden");

    const q = document.createElement("div");
    q.append(...quoteBody({ on: true, symbol: "W52C", in_table: true, row: wreck52, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(q.textContent).toContain("Crash bounce");
    expect(q.textContent).toContain("CRASH BOUNCE (12.5% of 52-week high (< 20%))");
    root.remove();
  });
});

describe("A stock that may have split", () => {
  it("keeps its % and its place, with the mark split, check", () => {
    const splitRow = row("RVUN", 2, "4 / 5 ?", "one_short", {
      change_pct: 30.0,
      gap_pct: 26.7,
      atr_14: null,
      atr_multiple: null,
      reverse_split: {
        recent_5d: true,
        trading_days_ago: 1,
        date: "2026-12-04",
        confirmed: true,
        adjusted: false,
        check: true,
        label: "split, check",
        source: "SEC submissions",
        detail: "1-for-20 reverse stock split",
      },
      listing: {
        exchange: { state: "known", group: "NASDAQ", label: "NASDAQ", indicative_halts: true, source: "Schwab" },
        country: { state: "known", name: "US", code: "US", foreign: false, high_risk: false, source: "SEC submissions" },
        corporate_actions: {
          state: "checked",
          why: null,
          marks: [{ code: "reverse_split", label: "REV SPLIT", tone: "warn", detail: "1-for-20 reverse stock split", source: "SEC submissions" }],
        },
      },
      score: {
        shown: "4 / 5 ?",
        group: "one_short",
        met: 4,
        checks: [
          ["up", "pass"],
          ["rel_vol", "pass"],
          ["news", "pass"],
          ["price", "pass"],
          ["float", "unknown"],
        ],
      },
      missing: ["float"],
    });
    const normalRow = row("NORM", 1, "3 / 5", "two_or_more", {
      change_pct: 18.5,
      score: {
        shown: "3 / 5",
        group: "two_or_more",
        met: 3,
        checks: [
          ["up", "pass"],
          ["rel_vol", "pass"],
          ["news", "fail"],
          ["price", "pass"],
          ["float", "fail"],
        ],
      },
    });

    const list = [splitRow, normalRow];
    sortScannerRows(list, "met");
    expect(list.map((r) => r.symbol)).toEqual(["RVUN", "NORM"]);

    const t = document.createElement("table");
    t.append(...tableBody({ rows: list }, "", () => {}));
    const tr = t.querySelector('tr[data-s="RVUN"]')!;
    const tag = tr.querySelector(".lb.rev-split-tag")!;
    expect(tag.textContent).toBe("split, check");
    expect(tag.closest(".lb-strip")).toBeNull();
    expect([...tr.querySelectorAll(".lb")].filter((x) => /split/i.test(x.textContent!)).length).toBe(1);
    expect(tr.querySelector("td[data-col=up]")!.textContent).toContain("+30.0%");

    const q = document.createElement("div");
    q.append(...quoteBody({ on: true, symbol: "RVUN", in_table: true, row: splitRow, headlines: [], news: { state: "found" } }, () => {}, document.createElement("div")));
    expect(q.textContent).toContain("split, check · 1-for-20 reverse stock split");
  });
});

describe("Price pillar list filter", () => {
  it("hides rows outside the preset price range by default with count, and saves Show outside price switch", async () => {
    let showOutsideServer = false;
    const inRange = row("INRG", 1, "5 / 5", "meets_all", { price: 6.42, outside_price: false });
    const penny10 = row("PEN10", 2, "4 / 5", "one_short", {
      price: 0.10,
      outside_price: true,
      score: {
        shown: "4 / 5",
        group: "one_short",
        met: 4,
        checks: [
          ["up", "pass"],
          ["rel_vol", "pass"],
          ["news", "pass"],
          ["price", "fail"],
          ["float", "pass"],
        ],
      },
      missing: ["price"],
    });
    const penny31 = row("PEN31", 3, "4 / 5", "one_short", {
      price: 0.31,
      outside_price: true,
      score: {
        shown: "4 / 5",
        group: "one_short",
        met: 4,
        checks: [
          ["up", "pass"],
          ["rel_vol", "pass"],
          ["news", "pass"],
          ["price", "fail"],
          ["float", "pass"],
        ],
      },
      missing: ["price"],
    });

    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("INRG", { state: "found" }),
      "/api/scanner/settings": (_p: string) => {
        showOutsideServer = !showOutsideServer;
        return { saved: true, show_outside_price: showOutsideServer };
      },
      "/api/scanner": () =>
        showOutsideServer
          ? { ...TABLE, show_outside_price: true, outside_price_hidden: 0, rows: [inRange, penny10, penny31] }
          : { ...TABLE, show_outside_price: false, outside_price_hidden: 2, rows: [inRange] },
      "/api/tradelog": { rows: [], week: {} },
    });

    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();

    const bar = root.querySelector(".list-bar")!;
    expect(bar.textContent).toContain("2 outside price hidden");
    const symsBefore = [...root.querySelectorAll("table.sc-list tr[data-s]")].map((r) => r.getAttribute("data-s"));
    expect(symsBefore).toEqual(["INRG"]);

    const btn = [...bar.querySelectorAll("button")].find((b) => b.textContent === "Show outside price")!;
    btn.click();
    await flush();

    expect(localStorage.getItem("sc.show_outside_price")).toBe("1");
    expect(calls.some((c) => c.path === "/api/scanner/settings" && c.body?.show_outside_price === true)).toBe(true);
    const symsAfter = [...root.querySelectorAll("table.sc-list tr[data-s]")].map((r) => r.getAttribute("data-s"));
    expect(symsAfter).toEqual(["INRG", "PEN10", "PEN31"]);
    expect(root.querySelector(".list-bar")!.textContent).not.toContain("outside price hidden");
    root.remove();
  });
});

describe("Dead rows last and Show stale switch", () => {
  it("sorts stale, thin and wide-spread rows below all live rows regardless of MET, applies Top N to live rows first, dims dead rows, and toggles Show stale", async () => {
    const deadStale = row("STAL5", 1, "5 / 5", "meets_all", { print_stale: true, dead: true, score: { shown: "5 / 5", group: "meets_all", met: 5, checks: [] } });
    const deadThin = row("THIN4", 2, "4 / 5", "one_short", { below_floor: true, floor_reason: "thin: $40k today", dead: true, score: { shown: "4 / 5", group: "one_short", met: 4, checks: [] } });
    const deadWide = row("WIDE4", 3, "4 / 5", "one_short", { below_floor: true, floor_reason: "wide spread: 3.5% (limit 1%)", dead: true, score: { shown: "4 / 5", group: "one_short", met: 4, checks: [] } });
    const liveRows = Array.from({ length: 5 }, (_, i) =>
      row(`LIVE${i + 1}`, i + 4, "2 / 5", "two_or_more", {
        change_pct: 25 - i,
        print_stale: false,
        below_floor: false,
        dead: false,
        score: { shown: "2 / 5", group: "two_or_more", met: 2, checks: [] },
      }),
    );

    const mixed = [deadStale, liveRows[0], deadThin, liveRows[1], deadWide, ...liveRows.slice(2)];
    sortScannerRows(mixed, "met");
    expect(mixed.slice(0, 5).map((r) => r.symbol)).toEqual(["LIVE1", "LIVE2", "LIVE3", "LIVE4", "LIVE5"]);
    expect(mixed.slice(5).map((r) => r.symbol)).toEqual(["STAL5", "THIN4", "WIDE4"]);

    const tTop5 = document.createElement("table");
    tTop5.append(...tableBody({ rows: [deadStale, deadThin, ...liveRows] }, "", () => {}, false, false, COLUMNS, 5));
    expect([...tTop5.querySelectorAll("tr[data-s]")].map((r) => r.getAttribute("data-s"))).toEqual([
      "LIVE1",
      "LIVE2",
      "LIVE3",
      "LIVE4",
      "LIVE5",
    ]);

    let showStaleServer = true;
    const calls = answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": QUOTE("LIVE1", { state: "found" }),
      "/api/scanner/settings": (_p: string) => {
        showStaleServer = !showStaleServer;
        return { saved: true, show_stale: showStaleServer };
      },
      "/api/scanner": () =>
        showStaleServer
          ? { ...TABLE, show_stale: true, stale_hidden: 0, rows: [liveRows[0], liveRows[1], deadStale, deadThin, deadWide] }
          : { ...TABLE, show_stale: false, stale_hidden: 3, rows: [liveRows[0], liveRows[1]] },
      "/api/tradelog": { rows: [], week: {} },
    });

    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();

    const bar = root.querySelector(".list-bar")!;
    const staleBtn = [...bar.querySelectorAll("button")].find((b) => b.textContent === "Show stale")!;
    expect(staleBtn.getAttribute("aria-pressed")).toBe("true");
    expect([...root.querySelectorAll("table.sc-list tr[data-s]")].map((r) => r.getAttribute("data-s"))).toEqual([
      "LIVE1",
      "LIVE2",
      "STAL5",
      "THIN4",
      "WIDE4",
    ]);
    expect(root.querySelector('tr[data-s="STAL5"]')!.classList.contains("dead-row")).toBe(true);
    expect(root.querySelector('tr[data-s="THIN4"]')!.classList.contains("dead-row")).toBe(true);

    staleBtn.click();
    await flush();
    expect(localStorage.getItem("sc.show_stale")).toBe("0");
    expect(calls.some((c) => c.path === "/api/scanner/settings" && c.body?.show_stale === false)).toBe(true);
    expect([...root.querySelectorAll("table.sc-list tr[data-s]")].map((r) => r.getAttribute("data-s"))).toEqual(["LIVE1", "LIVE2"]);
    expect(root.querySelector(".list-bar")!.textContent).toContain("3 stale hidden");
    root.remove();
  });
});

describe("News coverage across visible rows", () => {
  it("shows NONE ✕ in the list and the source asked in Quote + news when checked with no headline", () => {
    expect(newsCell({ state: "none_found", source: "Finnhub", asked_at: "2026-12-07T13:35:00Z" })).toEqual({
      text: "NONE ✕",
      kind: "none",
    });
    const q = document.createElement("div");
    q.append(
      ...quoteBody(
        {
          on: true,
          symbol: "S42",
          in_table: true,
          row: row("S42", 10, "4 / 5", "one_short", {
            news: { state: "none_found", source: "Alpaca", asked_at: "2026-12-07T13:35:00Z" },
            news_lane: { lane: "none", label: "No news found", checked: true, why: "asked Alpaca; no headline found" },
          }),
          headlines: [],
          news: { state: "none_found", source: "Alpaca", asked_at: "2026-12-07T13:35:00Z" },
          news_lane: { lane: "none", label: "No news found", checked: true, why: "asked Alpaca; no headline found" },
        },
        () => {},
        document.createElement("div"),
      ),
    );
    expect(q.textContent).toContain("No headline since yesterday's close (asked Alpaca");
    expect(q.textContent).toContain("Look again");
  });
});

describe("Float shares-outstanding ceilings", () => {
  it("renders Finnhub profile2 shares outstanding as a ≤ ceiling and never as known float", () => {
    const cell = floatCell({
      state: "ceiling",
      shares: 14_250_000,
      as_of: "2026-12-07",
      form: "Finnhub profile2",
      source: "Finnhub",
    });
    expect(cell.text.startsWith("≤")).toBe(true);
    expect(cell.title).toContain("shares outstanding (Finnhub profile2, 2026-12-07): the float is at most this");
  });
});

describe("Consolidated scanner cockpit", () => {
  it("places chart above quote details in a sticky right inspector, highlights clicked last-session rows, and toggles bottom tools", async () => {
    answer({
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": (url: string) => {
        const sym = new URL(url, "http://x").searchParams.get("symbol") ?? "ABCD";
        return { ...QUOTE(sym, { state: "found" }), row: row(sym, 1, "4 / 5", "one_short") };
      },
      "/api/scanner": {
        ...TABLE,
        last_session: {
          label: "last session (Fri 7:59 pm)",
          from: ["Alpaca"],
          rows: [
            { symbol: "JUNS", change_pct: 219.7, price: 3.2, volume: null, sources: ["Alpaca"] },
            { symbol: "BDRX", change_pct: 131.2, price: 2.27, volume: null, sources: ["Alpaca"] },
          ],
        },
      },
      "/api/tradelog": { rows: [], week: {} },
      "/api/scanner/checklist": { items: [], ticks: {} },
    });
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    await flush();

    const cockpit = root.querySelector(".sc-cockpit");
    expect(cockpit).not.toBeNull();
    const inspector = root.querySelector(".sc-inspector")!;
    const kids = [...inspector.children];
    const chartIdx = kids.findIndex((el) => el.classList.contains("sc-chart"));
    expect(chartIdx).toBeLessThan(kids.length - 1);

    const lsRow = root.querySelector<HTMLElement>('tr[data-ls="JUNS"]')!;
    lsRow.click();
    await flush();
    expect(root.querySelector('tr[data-ls="JUNS"]')?.classList.contains("sel")).toBe(true);
    expect(root.querySelector(".sc-picked-title")?.textContent).toContain("JUNS");
    expect(root.querySelector(".sc-facts-grid")).not.toBeNull();

    const logBtn = root.querySelector<HTMLButtonElement>('.sc-tools-bar button[data-tool="log"]')!;
    const toolPanels = [...root.querySelectorAll<HTMLElement>(".sc-tools > :not(.sc-tools-bar)")];
    expect(toolPanels.every((p) => p.hidden)).toBe(true);
    logBtn.click();
    expect(toolPanels[0].hidden).toBe(false);
    logBtn.click();
    expect(toolPanels[0].hidden).toBe(true);
    root.remove();
  });
});
