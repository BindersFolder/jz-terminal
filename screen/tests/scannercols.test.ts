import { afterEach, describe, expect, it, vi } from "vitest";
import { COLUMNS, colPrefs, saveColPrefs, visibleCols, moveCol, headerRow, columnsMenu, tableBody, sortFor, scannerPage, rowsChoice, sourceBadges, lastSessionBox, top3Rows, top3Box, subLists, countryFilter, soundsBox, chimes, dailyBox, showCatalystCard, closeCatalystCard } from "../src/pages/scanner";

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
});

const r = (sym: string, i: number) => ({ symbol: sym, rank: i, change_pct: 50 - i, price: 5, relvol: 6, volume: 1e6, news: { state: "none_found" }, score: { shown: "4 / 5", group: "one_short", met: 4, checks: [] }, missing: ["news catalyst"], found_by: ["Alpaca movers", "Schwab sweep"] });

describe("the scanner's columns", () => {
  it("default order: SYMBOL, MET, the five pillars in Jeszie's order, then the rest", () => {
    expect(COLUMNS.slice(0, 8).map((c) => c.label)).toEqual(["SYMBOL", "MET", "SETUP %", "1 UP", "2 REL VOL", "3 PRICE", "4 FLOAT", "5 NEWS"]);
    expect(COLUMNS.find((c) => c.id === "met")!.sort).toBe("met");
  });

  it("a moved or hidden column is kept per preset, and Reset brings the default back", () => {
    let p = colPrefs("MY OWN");
    p = moveCol(p, "news", "met");
    expect(p.order.slice(0, 3)).toEqual(["symbol", "news", "met"]);
    p = moveCol(p, "symbol", "float");
    expect(p.order.indexOf("symbol")).toBe(p.order.indexOf("float") + 1);
    saveColPrefs("MY OWN", { ...p, hidden: ["gap", "symbol"] });
    const back = colPrefs("MY OWN");
    expect(back.order).toEqual(p.order);
    expect(back.hidden).toEqual(["gap"]);
    expect(visibleCols(back).map((c) => c.id)).not.toContain("gap");
    expect(colPrefs("5 PILLARS").order).toEqual(COLUMNS.map((c) => c.id));
    const changes: any[] = [];
    const m = columnsMenu(back, (n) => changes.push(n));
    const gap = m.querySelector<HTMLInputElement>('input[data-col="gap"]')!;
    expect(gap.checked).toBe(false);
    expect(m.querySelector('input[data-col="symbol"]')).toBeNull();
    gap.checked = true;
    gap.dispatchEvent(new Event("change"));
    expect(changes[0].hidden).toEqual([]);
    [...m.querySelectorAll("button")].find((b) => b.textContent === "Reset")!.click();
    expect(changes[1]).toBeNull();
  });

  it("MET sorts; NEWS flips newest and oldest; a header dropped on another moves it", () => {
    const sent: string[] = [];
    const moved: string[][] = [];
    const tr = headerRow("met", (k) => sent.push(k), COLUMNS, (a, b) => moved.push([a, b]));
    expect(tr.querySelector("button.hd.on")!.getAttribute("data-sort")).toBe("met");
    tr.querySelector<HTMLElement>('button[data-sort="news"]')!.click();
    expect(sent).toEqual(["news_new"]);
    expect(sortFor(COLUMNS.find((c) => c.id === "news")!, "news_new")).toBe("news_old");
    const old = headerRow("news_old", () => {}, COLUMNS);
    expect(old.querySelector('button[data-sort="news"]')!.textContent).toContain("▲");
    const drop = new Event("drop", { cancelable: true });
    Object.defineProperty(drop, "dataTransfer", { value: { getData: () => "news" } });
    tr.querySelector('th[data-col="up"]')!.dispatchEvent(drop);
    expect(moved).toEqual([["news", "up"]]);
    expect((tr.querySelector('th[data-col="up"]') as HTMLElement).draggable).toBe(true);
  });

  it("aria-sort follows the arrow: NEWS oldest-first and PRICE are ascending", () => {
    const sortOf = (sort: string, col: string) => headerRow(sort, () => {}, COLUMNS).querySelector(`th[data-col="${col}"]`)!.getAttribute("aria-sort");
    expect(sortOf("news_old", "news")).toBe("ascending");
    expect(sortOf("news_new", "news")).toBe("descending");
    expect(sortOf("price", "price")).toBe("ascending");
    expect(sortOf("met", "met")).toBe("descending");
    expect(sortOf("met", "news")).toBe("none");
  });

  it("the Columns menu applies a box to the current order, not the order it was drawn with", () => {
    let live = colPrefs("MY OWN");
    const saved: any[] = [];
    const m = columnsMenu(live, (n) => saved.push(n), () => live);
    live = moveCol(live, "news", "met");
    m.querySelector<HTMLInputElement>('input[data-col="gap"]')!.checked = false;
    m.querySelector<HTMLInputElement>('input[data-col="gap"]')!.dispatchEvent(new Event("change"));
    expect(saved[0].order).toEqual(live.order);
    expect(saved[0].hidden).toEqual(["gap"]);
  });

  it("cells follow the columns given, and the list can be cut to the top N", () => {
    const d = { rows: Array.from({ length: 12 }, (_, i) => r(`S${i}`, i + 1)) };
    const t = document.createElement("table");
    const cols = visibleCols({ order: ["price", "symbol", "met"], hidden: [] } as any);
    t.append(...tableBody(d, "", () => {}, false, false, cols, 10));
    const rows = t.querySelectorAll("tr[data-s]");
    expect(rows.length).toBe(10);
    expect([...rows[0].querySelectorAll("td")].map((c) => (c as HTMLElement).dataset.col)).toEqual(["price", "symbol", "met"]);
    expect(rows[0].querySelector(".src-alpaca")!.textContent).toBe("ALPACA");
    expect(rows[0].querySelector(".src-schwab")!.getAttribute("title")).toBe("Found by Schwab sweep");
    expect(sourceBadges([])).toBeNull();
    expect(sourceBadges(["IBKR scan"])).toBeNull();
    expect(sourceBadges(["Webull gainers"])!.querySelector(".src-webull")!.textContent).toBe("WEBULL");
  });

  it("the page shows the top 10, Compact tightens rows, Filters folds the form", async () => {
    const answers: Record<string, unknown> = {
      "/api/scanner/alerts": { on: true, kinds: [], alerts: [] },
      "/api/scanner/quote": { on: true, symbol: "", headlines: [] },
      "/api/scanner": { on: true, preset: "5 PILLARS", sort: "met", thresholds: { up_min_pct: 10, relvol_min: 5, price_min: 2, price_max: 20, float_max: 2e7 }, relvol_days: 50, news_hours: 24, rows: Array.from({ length: 25 }, (_, i) => r(`S${i}`, i + 1)) },
      "/api/tradelog": { rows: [], week: {} },
    };
    vi.stubGlobal("fetch", async (path: string) => {
      const key = Object.keys(answers).sort((a, b) => b.length - a.length).find((k) => path.startsWith(k));
      return new Response(JSON.stringify(key ? answers[key] : {}), { status: key ? 200 : 404 });
    });
    expect(rowsChoice()).toBe(10);
    const root = document.createElement("div");
    document.body.append(root);
    await scannerPage(root);
    for (let i = 0; i < 6; i++) await new Promise((res) => setTimeout(res, 0));
    const list = root.querySelector("table.sc-list")!;
    expect(list.querySelectorAll("tr[data-s]").length).toBe(10);
    expect(root.querySelector(".list-bar")!.textContent).toContain("10 of 25");
    const pick = root.querySelector<HTMLSelectElement>('select[aria-label="Rows shown"]')!;
    pick.value = "0";
    pick.dispatchEvent(new Event("change"));
    expect(root.querySelectorAll("table.sc-list tr[data-s]").length).toBe(25);
    expect(localStorage.getItem("sc.rows")).toBe("0");
    const compact = [...root.querySelectorAll("button")].find((b) => b.textContent === "Compact")!;
    compact.click();
    expect(root.querySelector("table.sc-list")!.parentElement!.classList.contains("compact")).toBe(true);
    const form = root.querySelector(".pillar-form")!.parentElement as HTMLElement;
    expect(form.hidden).toBe(true);
    [...root.querySelectorAll("button")].find((b) => b.textContent === "Filters")!.click();
    expect(form.hidden).toBe(false);
    expect(form.contains(root.querySelector(".lane-bar"))).toBe(false);
    root.remove();
  });

  it("the last session's list says when it is from and picks a row", () => {
    const picked: string[] = [];
    const box = lastSessionBox({ label: "last session (Fri 8:00 pm)", from: ["Alpaca movers"], rows: [{ symbol: "FDVS", change_pct: 169, price: 4.79, volume: null, sources: ["Alpaca movers"] }] }, (s) => picked.push(s))!;
    expect(box.textContent).toContain("last session (Fri 8:00 pm)");
    expect(box.textContent).toContain("+169.0%");
    box.querySelector<HTMLElement>('tr[data-ls="FDVS"]')!.click();
    expect(picked).toEqual(["FDVS"]);
    expect(lastSessionBox({ rows: [] }, () => {})).toBeNull();
  });
});

describe("scanner v2 columns, Top 3, sub-lists and the country filter", () => {
  const cols = () => COLUMNS;
  const base = (sym: string, extra: any = {}) => ({ ...r(sym, 0), ...extra });

  it("SETUP %, INDUSTRY and COUNTRY cells say what is read and ? until it is", () => {
    const d = {
      rows: [
        base("AAA", { setup_pct: { pct: 72, how: "3 met, rel vol 3.0x of 5x" }, industry: "Pharmaceutical Preparations", listing: { country: { state: "known", code: "IL", name: "Israel", foreign: true, foreign_filer: true } } }),
        base("BBB", { listing: { country: { state: "unknown", why: "not read" } } }),
      ],
    };
    const t = tableBody(d, "", () => {}, false, false, cols());
    const doc = document.createElement("table");
    doc.append(...t);
    const a = doc.querySelector('tr[data-s="AAA"]')!;
    const b = doc.querySelector('tr[data-s="BBB"]')!;
    const ix = (id: string) => COLUMNS.findIndex((c) => c.id === id);
    expect(a.children[ix("setup_pct")].textContent).toBe("72%");
    expect(a.children[ix("industry")].textContent).toBe("Pharmaceutical Preparations");
    expect(a.children[ix("country")].textContent).toBe("🇮🇱 ILF");
    expect(a.children[ix("country")].querySelector(".ff")).not.toBeNull();
    expect(b.children[ix("setup_pct")].textContent).toBe("—");
    expect(b.children[ix("industry")].textContent).toBe("?");
    expect(b.children[ix("country")].textContent).toBe("?");
  });

  it("the catalyst cell shows the kind, a hover or tap card with the headline as text, and a link only for a web address", () => {
    const cat = { state: "found", kind: "OFFERING", headline: "<b>Files S-3</b>", source: "SEC", at: "2026-12-11T14:00:00Z", link: "javascript:alert(1)" };
    const d = { rows: [base("CCC", { catalyst: cat }), base("DDD", { catalyst: { state: "none", kind: "none" } }), base("EEE", { catalyst: { ...cat, kind: "FDA", link: "https://www.sec.gov/x" } })] };
    const tb = document.createElement("table");
    tb.append(...tableBody(d, "", () => {}, false, false, cols()));
    document.body.append(tb);
    const ix = COLUMNS.findIndex((c) => c.id === "catalyst");
    const c = tb.querySelector('tr[data-s="CCC"]')!.children[ix] as HTMLElement;
    expect(c.textContent).toBe("OFFERING");
    expect(tb.querySelector('tr[data-s="DDD"]')!.children[ix].textContent).toBe("none");
    c.dispatchEvent(new MouseEvent("mouseenter"));
    const card = document.querySelector<HTMLElement>(".cat-card")!;
    expect(card.hidden).toBe(false);
    expect(card.textContent).toContain("<b>Files S-3</b>");
    expect(card.querySelector("b")).toBeNull();
    expect(card.querySelector("a")).toBeNull();
    vi.useFakeTimers();
    c.dispatchEvent(new MouseEvent("mouseleave"));
    vi.advanceTimersByTime(500);
    vi.useRealTimers();
    expect(card.hidden).toBe(true);
    const e = tb.querySelector('tr[data-s="EEE"]')!.children[ix] as HTMLElement;
    const picked: string[] = [];
    tb.addEventListener("click", () => picked.push("row"));
    e.click();
    expect(card.hidden).toBe(false);
    const a = card.querySelector("a")!;
    expect(a.getAttribute("href")).toBe("https://www.sec.gov/x");
    expect(a.getAttribute("rel")).toBe("noopener noreferrer");
    expect(picked).toEqual([]);
    e.click();
    expect(card.hidden).toBe(true);
    document.body.replaceChildren();
  });

  it("Top 3 skips crash bounces and gives the day's high, VWAP, pre-market high and the open", () => {
    const rows = [
      base("CRB", { collapsed: { flagged: true } }),
      base("T1", { high: 5.5, open: 4.1, pm_high: 5.2, pm_levels_valid: true, setup: { vwap: { vwap: 4.9 } } }),
      base("T2"),
      base("T3"),
      base("T4"),
    ];
    expect(top3Rows(rows).map((x) => x.symbol)).toEqual(["T1", "T2", "T3"]);
    const picked: string[] = [];
    const box = top3Box(rows, (s) => picked.push(s))!;
    const t1 = box.querySelector('[data-top="T1"]')!;
    expect(t1.textContent).toContain("HIGH $5.50");
    expect(t1.textContent).toContain("VWAP $4.90");
    expect(t1.textContent).toContain("PM HIGH $5.20");
    expect(t1.textContent).toContain("OPEN $4.10");
    expect(box.textContent).not.toContain("CRB");
    expect(box.textContent?.toLowerCase()).not.toMatch(/\bbuy\b|\bsell\b/);
    t1.querySelector("button")!.click();
    expect(picked).toEqual(["T1"]);
    expect(top3Box([base("X", { collapsed: { flagged: true } })], () => {})).toBeNull();
  });

  it("OUTSIDE THE PILLARS and DROPPED fold, count and name each reason", () => {
    const d = {
      outside_pillars: [{ symbol: "BIG", change_pct: 22, price: 48, catalyst: { state: "found", kind: "MERGER", headline: "h", source: "s", at: null } }],
      dropped: [{ symbol: "THN", change_pct: 31, price: 2, reasons: ["thin", "spread"] }],
    };
    const picked: string[] = [];
    const [out, drop] = subLists(d, (s) => picked.push(s));
    expect(out.querySelector("summary")!.textContent).toBe("OUTSIDE THE PILLARS (1)");
    expect(drop.querySelector("summary")!.textContent).toBe("DROPPED (1)");
    expect(out.textContent).toContain("MERGER");
    expect(drop.textContent).toContain("thin, spread");
    (drop.querySelector('tr[data-s="THN"]') as HTMLElement).click();
    expect(picked).toEqual(["THN"]);
    (drop as HTMLDetailsElement).open = true;
    drop.dispatchEvent(new Event("toggle"));
    expect(localStorage.getItem("sc.fold.dropped")).toBe("1");
    const [o2, d2] = subLists({}, () => {});
    expect(o2.querySelector("summary")!.textContent).toBe("OUTSIDE THE PILLARS (0)");
    expect(d2.querySelector("summary")!.textContent).toBe("DROPPED (0)");
  });

  it("the country filter starts with nothing ticked and saves the ticked codes", () => {
    const d = { rows: [base("A", { listing: { country: { state: "known", code: "CN", name: "China" } } }), base("B", { listing: { country: { state: "known", code: "US", name: "United States" } } })], hide_countries: ["IL"] };
    const saved: string[][] = [];
    const f = countryFilter(d, (c) => saved.push(c));
    const boxes = [...f.querySelectorAll<HTMLInputElement>("input[data-ctry]")];
    expect(boxes.map((b) => b.dataset.ctry)).toEqual(["CN", "IL", "US"]);
    expect(boxes.filter((b) => b.checked).map((b) => b.dataset.ctry)).toEqual(["IL"]);
    boxes[0].checked = true;
    boxes[0].dispatchEvent(new Event("change"));
    expect(saved).toEqual([["CN", "IL"]]);
    const none = countryFilter({ rows: [] }, () => {});
    expect(none.querySelectorAll("input").length).toBe(0);
    expect(none.textContent).toContain("no countries read yet");
  });

  it("a column added later lands after its default neighbour in a saved order", () => {
    const old = COLUMNS.map((c) => c.id).filter((id) => !["setup_pct", "catalyst", "industry", "country"].includes(id));
    saveColPrefs("MY OWN", { order: ["met", "symbol", ...old.filter((id) => id !== "met" && id !== "symbol")], hidden: [] });
    const p = colPrefs("MY OWN");
    expect(p.order.indexOf("setup_pct")).toBe(p.order.indexOf("met") + 1);
    expect(p.order.indexOf("catalyst")).toBe(p.order.indexOf("news") + 1);
    expect(p.order.slice(p.order.indexOf("catalyst"), p.order.indexOf("catalyst") + 3)).toEqual(["catalyst", "industry", "country"]);
  });

  it("a sound picked in the Sounds box is not played while the scanner is muted", () => {
    const played: string[] = [];
    vi.spyOn(chimes, "play").mockImplementation((k) => (played.push(k), true));
    let on = false;
    const box = soundsBox([{ key: "news", words: "NEWS" }], () => on);
    const sel = box.querySelector<HTMLSelectElement>("select")!;
    sel.value = "ding";
    sel.dispatchEvent(new Event("change"));
    expect(played).toEqual([]);
    on = true;
    sel.value = "alarm";
    sel.dispatchEvent(new Event("change"));
    expect(played).toEqual(["alarm"]);
  });
});

describe("the daily list and the catalyst card", () => {
  it("the daily box shows the list and its switches, and each switch saves its flip", () => {
    const saved: any[] = [];
    const d = { daily: { name: "Scanner Dec 11", count: 2, list: true, alert: true, telegram: false, line: 4, lines: [3, 4, 5], keep_days: 10, keep_days_max: 30, words: "", copy: { words: "copied 2" } } };
    const box = dailyBox(d, (b) => saved.push(b));
    expect(box.textContent).toContain("Scanner Dec 11 · 2");
    expect(box.textContent).toContain("Webull: copied 2");
    const btn = (k: string) => box.querySelector<HTMLButtonElement>(`[data-daily="${k}"]`)!;
    expect(btn("daily_list").getAttribute("aria-pressed")).toBe("true");
    expect(btn("daily_telegram").getAttribute("aria-pressed")).toBe("false");
    btn("daily_alert").click();
    btn("daily_telegram").click();
    const sel = box.querySelector<HTMLSelectElement>("select")!;
    expect(sel.value).toBe("4");
    sel.value = "5";
    sel.dispatchEvent(new Event("change"));
    expect(saved).toEqual([{ daily_alert: false }, { daily_telegram: true }, { daily_line: 5 }]);
    expect(dailyBox({}, () => {}).textContent).toBe("");
  });

  it("the catalyst card closes on a tap outside, on a redraw and on close", () => {
    const cell = document.createElement("td");
    document.body.append(cell);
    const c = { kind: "FDA", headline: "approval", source: "SEC", state: "found" };
    const card = showCatalystCard(c, cell);
    expect(card.hidden).toBe(false);
    card.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    expect(card.hidden).toBe(false);
    document.body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    expect(card.hidden).toBe(true);
    showCatalystCard(c, cell);
    tableBody({ rows: [] }, "", () => {});
    expect(card.hidden).toBe(true);
    showCatalystCard(c, cell);
    closeCatalystCard();
    expect(card.isConnected).toBe(false);
    cell.remove();
  });

  it("the catalyst card stays open through a redraw while the pointer is on it", () => {
    vi.useFakeTimers();
    try {
      const c = { kind: "FDA", headline: "approval", source: "SEC", state: "found" };
      const tbody = document.createElement("tbody");
      tbody.append(...tableBody({ rows: [{ ...r("ABCD", 1), catalyst: c }] }, "", () => {}));
      document.body.append(tbody);
      const td = tbody.querySelector<HTMLElement>("td.cat")!;
      td.dispatchEvent(new Event("mouseenter"));
      const card = document.querySelector<HTMLElement>(".cat-card")!;
      expect(card.hidden).toBe(false);
      td.dispatchEvent(new Event("mouseleave"));
      card.dispatchEvent(new Event("mouseenter"));
      vi.advanceTimersByTime(500);
      expect(card.hidden).toBe(false);
      tableBody({ rows: [] }, "", () => {});
      expect(card.hidden).toBe(false);
      card.dispatchEvent(new Event("mouseleave"));
      expect(card.hidden).toBe(true);
      td.dispatchEvent(new Event("mouseenter"));
      td.dispatchEvent(new Event("mouseleave"));
      expect(card.hidden).toBe(false);
      vi.advanceTimersByTime(500);
      expect(card.hidden).toBe(true);
      tbody.remove();
      closeCatalystCard();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the scanner table's redraw", () => {
  it("an unchanged row keeps its row; a changed, picked or re-columned row is built again", () => {
    const pick = () => {};
    const copy = (x: any) => JSON.parse(JSON.stringify(x));
    const d = { rows: Array.from({ length: 300 }, (_, i) => r(`S${i}`, i + 1)) };
    const t0 = performance.now();
    const first = tableBody(d, "", pick);
    const t1 = performance.now();
    const again = tableBody(copy(d), "", pick);
    const t2 = performance.now();
    console.log(`SCANNER ROWS MEASURE rows=300 first_ms=${(t1 - t0).toFixed(1)} redraw_unchanged_ms=${(t2 - t1).toFixed(1)}`);
    expect(again.length).toBe(300);
    expect(again.every((tr, i) => tr === first[i])).toBe(true);
    const changed = copy(d);
    changed.rows[5].price = 6;
    const third = tableBody(changed, "", pick);
    expect(third[5]).not.toBe(first[5]);
    expect(third[5].textContent).not.toBe(first[5].textContent);
    expect(third[4]).toBe(first[4]);
    const picked = tableBody(changed, "S7", pick);
    expect(picked[7]).not.toBe(third[7]);
    expect(picked[7].classList.contains("sel")).toBe(true);
    expect(picked[8]).toBe(third[8]);
    expect(tableBody(changed, "S7", pick, false, false, COLUMNS.slice(0, 5))[8]).not.toBe(picked[8]);
    expect(tableBody(changed, "S7", () => {})[9]).not.toBe(picked[9]);
  });

  it("a row whose news age moves on is built again", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-07T15:10:00Z"));
      const pick = () => {};
      const d = { rows: [{ ...r("NEWS", 1), news: { state: "found", at: "2026-12-07T15:00:00Z", source: "SEC" } }] };
      const a = tableBody(d, "", pick);
      expect(a[0].textContent).toContain("10m ago");
      expect(tableBody(d, "", pick)[0]).toBe(a[0]);
      vi.setSystemTime(new Date("2026-12-07T15:11:00Z"));
      const b = tableBody(d, "", pick);
      expect(b[0]).not.toBe(a[0]);
      expect(b[0].textContent).toContain("11m ago");
    } finally {
      vi.useRealTimers();
    }
  });
});
