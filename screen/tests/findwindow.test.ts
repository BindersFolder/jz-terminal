import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { findPage } from "../src/pages/findwindow";
import { setBusFactory } from "../src/windows";

const T0 = 1_700_000_000_000;
const alert = (id: number, symbol: string) => {
  const latest = {
    id, timestamp_ms: T0 + id * 60_000, symbol, price: 4.87, volume: 1_200_000, float_shares: 3_500_000, relative_volume_daily: 6.2, relative_volume_5m_pct: 400, gap_pct: 18.5, change_from_close_pct: 12.3,
    strategy: "low_float_high_rel_vol", strategy_name: "Low Float - High Rel Vol", row_color: "#23FF0A", matched_strategies: ["low_float_high_rel_vol"], news_freshness: "none",
  };
  return { group_id: id, latest, burst_count: 1, burst_span_secs: 0, children: [latest] };
};
const API: Record<string, unknown> = {
  "/api/scanner/hod": { on: true, stats: { tracked_symbols: 3, alert_rows: 2 }, alerts: [alert(2, "QMVR"), alert(1, "ZLTX")], scanners: { top_losers: [{ symbol: "KDWX", price: 15.2, change_pct: -1.8 }] }, ranked_meta: [{ kind: "top_losers", name: "Top Losers", primary_metric: "Change %" }], jz_by_symbol: {} },
  "/api/watchlists": { lists: [{ id: 1, name: "Morning", items: [{ symbol: "ZLTX", kind: "stock" }, { symbol: "BRNQ", kind: "stock" }] }, { id: 2, name: "Swing", items: [] }] },
  "/api/webull/quotes": { quotes: [{ symbol: "ZLTX", last: 2.31, close: 1.04, change_ratio: 1.2212 }] },
  "/api/clock": { phase: "regular" },
  "/api/halts": { as_of: null, rows: [], stale: false },
};
const wait = (ms = 0) => new Promise((r) => setTimeout(r, ms));

let shared: any[] = [];
let more: HTMLElement;
let root: HTMLElement;
beforeEach(async () => {
  shared = [];
  localStorage.clear();
  history.replaceState(null, "", "/w/find?link=1");
  setBusFactory(() => ({ post: (m: any) => void shared.push(m), on: () => () => {} }));
  vi.stubGlobal("fetch", async (u: string) => new Response(JSON.stringify(API[String(u).split("?")[0]] ?? {}), { status: 200 }));
  root = document.createElement("main");
  more = document.createElement("div");
  document.body.append(root, more);
  findPage(root, { more: (...p) => more.append(...p) });
  await wait(30);
});
afterEach(() => {
  document.body.replaceChildren();
  vi.unstubAllGlobals();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

const button = (el: ParentNode, words: string) => [...el.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === words)!;
const watched = () => [...root.querySelectorAll<HTMLElement>(".wl-row.on")].map((r) => r.querySelector(".sym")!.textContent);
const heads = () => [...root.querySelectorAll(".fold > .more-btn")].map((b) => b.textContent);

describe("the Find window", () => {
  it("is the watchlist over the alerts, with one short row over each", () => {
    expect(heads()).toEqual(["Morning ▾", "Alerts ▾", "Strategies ▾"]);
    expect([...root.querySelectorAll(".wl-row")].map((r) => r.querySelector(".sym")!.textContent)).toEqual(["ZLTX", "BRNQ"]);
    expect([...root.querySelectorAll(".hod-row strong.sym")].map((e) => e.textContent)).toEqual(["QMVR", "ZLTX"]);
    for (const words of ["Every alert", "Sound ON", "Save CSV", "Replay CSV", "LINK 1", "alerts"]) expect(more.textContent).toContain(words);
  });

  it("a symbol picked in either part is lit in both and goes to the linked windows, with no drawer here", () => {
    button(root, "ZLTX").click();
    expect(shared).toContainEqual(expect.objectContaining({ link: "1", symbol: "ZLTX" }));
    expect(watched()).toEqual(["ZLTX"]);
    expect(root.querySelector(".hod-row.sel strong.sym")!.textContent).toBe("ZLTX");
    (root.querySelector(".hod-row") as HTMLElement).click();
    expect(shared).toContainEqual(expect.objectContaining({ link: "1", symbol: "QMVR" }));
    expect(watched()).toEqual([]);
    expect(new URLSearchParams(location.search).get("symbol")).toBe("QMVR");
    expect(root.querySelector<HTMLElement>(".hod-drawer")!.hidden).toBe(true);
  });

  it("the ranked lists are behind \"Alerts ▾\", which then has the list's name; JZ 5-Pillars is a page of its own", async () => {
    button(root, "Top Losers").click();
    await wait();
    expect(heads()[1]).toBe("Top Losers ▾");
    expect(root.querySelector(".hod-card")!.textContent).toContain("KDWX");
    button(root, "HOD Momentum").click();
    await wait();
    expect(heads()[1]).toBe("Alerts ▾");
    expect(root.querySelectorAll(".hod-row")).toHaveLength(2);
    expect(root.querySelector('a[href="/scanner?tab=classic"]')!.textContent).toBe("JZ 5-Pillars");
  });

  it("says in a word when a strategy is off, the sound is muted or it is not linked", async () => {
    const odd = () => more.querySelector<HTMLElement>("[data-odd]")!.dataset.odd;
    expect(odd()).toBe("");
    root.querySelector<HTMLButtonElement>(".hod-strat-pill")!.click();
    more.querySelectorAll<HTMLButtonElement>("button").forEach((b) => b.textContent!.includes("Sound ON") && b.click());
    await wait();
    expect(heads()[2]).toBe("Strategies ▾10 of 11 on");
    expect(odd()).toBe("Muted");
    more.querySelector<HTMLButtonElement>('.link-ctl-wrap [aria-haspopup="menu"]')!.click();
    button(document.querySelector(".wp-link-pop")!, "None").click();
    expect(odd()).toBe("Muted, Not linked");
    button(root, "ZLTX").click();
    expect(root.querySelector<HTMLElement>(".hod-drawer")!.hidden, "with no window to show it in, Find shows it itself").toBe(false);
  });

  it("the form and each row's × come with \"+ Add\"", () => {
    const form = root.querySelector<HTMLFormElement>("form.wl-add")!;
    expect(form.hidden).toBe(true);
    button(root, "+ Add").click();
    expect(form.hidden).toBe(false);
    button(root, "Done").click();
    expect(form.hidden).toBe(true);
  });
});
