import { afterEach, describe, expect, it, vi } from "vitest";
import { limits } from "../src/pages/limits";
import { desk } from "../src/pages/desk";
import { fills } from "../src/pages/fills";
import { newsPanel, setup, paperAccountPanel, kalshiPanel } from "../src/pages/setup";
import { kalshiWords, kalshiPage } from "../src/kalshi";
import { nyClose } from "../src/kview";
import { isPick, pickOf } from "./kpick";
import { instructionPanel, settingsFold } from "../src/pages/strategies";

function answer(by: Record<string, unknown>) {
  const calls: { method: string; path: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(String(init.body)) : null });
    if (isPick(path) && "/api/kalshi/market" in by) return new Response(JSON.stringify(await pickOf(by, path)), { status: 200 });
    const key = Object.keys(by).find((k) => path.startsWith(k));
    const v = key ? by[key] : { error: "no such endpoint" };
    return new Response(JSON.stringify(typeof v === "function" ? v(path) : v), { status: key ? 200 : 404 });
  });
  return calls;
}

const settle = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => vi.unstubAllGlobals());

const LIMITS = {
  mode: "paper",
  approve_ready: false,
  approve_words: "Approve is not ready.",
  settings_src: "table limit_settings",
  file_notes: ["config/system.yaml says bot1 $9 per order; in effect: $7500"],
  books: [
    { strategy: "bot1", per_order: 7500, per_day: 20000, limits_src: "table limit_settings, row key=limits.bot1", paper: "auto", live: "alerts", autonomy_src: "a", live_src: "l" },
  ],
  me_money: 5000,
  me_money_src: "table books",
  exclusions: [{ name: "Companies I keep out", tickers: ["MSFT"], on: true }],
  exclusions_src: "config/exclusions.yaml",
  allowances: [
    { id: 4, strategy: "me", symbol: "MSFT", created_at: "2026-11-27T23:00:00Z", expires_at: "2026-11-30T21:00:00Z", state: "open" },
    { id: 3, strategy: "bot1", symbol: "MSFT", created_at: "2026-11-27T22:00:00Z", expires_at: "2026-11-30T21:00:00Z", state: "taken back" },
  ],
  changes: [],
};

describe("Limits page", () => {
  it("shows approve but it cannot be picked; open allowances show their end and can be taken back", async () => {
    const calls = answer({ "/api/limits": LIMITS, "/api/exclusions/allow/revoke": { saved: true } });
    const root = document.createElement("div");
    await limits(root);
    const approve = [...root.querySelectorAll("option")].find((o) => o.value === "approve") as HTMLOptionElement;
    expect(approve.disabled).toBe(true);
    expect(approve.textContent).toContain("coming");
    expect(root.textContent).toContain("in effect: $7500");
    expect(root.textContent).toContain("open until");
    expect(root.textContent).toContain("taken back");
    const back = [...root.querySelectorAll("button")].filter((b) => b.textContent === "Take back");
    expect(back.length).toBe(1);
    back[0].click();
    await settle();
    expect(calls.some((c) => c.path === "/api/exclusions/allow/revoke" && (c.body as any).id === 4)).toBe(true);
  });

  it("a live book's money: the password box shows once the money is changed and goes with Save live", async () => {
    const live = { ...LIMITS, books: [{ ...LIMITS.books[0], live_money: 0, live_mode: "live" }] };
    const calls = answer({ "/api/limits/live": { saved: true, changed: ["bot1 live money $0.00 to $500.00"] }, "/api/limits": live });
    const root = document.createElement("div");
    await limits(root);
    const pw = root.querySelector('input[aria-label="bot1 screen password"]') as HTMLInputElement;
    const m = root.querySelector('input[aria-label="bot1 live money"]') as HTMLInputElement;
    const save = [...root.querySelectorAll("button")].find((b) => b.textContent === "Save live") as HTMLButtonElement;
    expect(pw.hidden).toBe(true);
    save.click();
    await settle();
    expect((calls.at(-1)!.body as any).password).toBeUndefined();
    m.value = "500";
    m.dispatchEvent(new Event("input"));
    expect(pw.hidden).toBe(false);
    pw.value = "secret";
    save.click();
    await settle();
    expect(calls.at(-1)!.body).toEqual({ strategy: "bot1", autonomy: "alerts", money: 500, password: "secret" });
    expect(pw.value).toBe("");
  });
});

describe("Desk", () => {
  it("says a full disk, bars that cannot be read and a book below zero out loud", async () => {
    answer({
      "/api/desk": {
        mode: "paper",
        pause: false,
        refused: {},
        halts: [],
        books: [{ strategy: "me", money: 5000, cash: -12, borrowed: 12, overdraft: 12, overdraft_words: "Cash is $12.00 below zero.", src: "s", positions: [], working: [] }],
        plans: [],
        disk: { free_gb: 0.1, state: "full", src: "free space" },
        bars_problem: { since: "2026-11-30T21:20:00Z", detail: "GLD: 162", words: "Nothing is decided on old bars.", src: "table host_state" },
        settings_notes: ["config/exclusions.yaml cannot be read; the last copy is in use"],
        connection: { ok: true, account: "DU…520", src: "x" },
      },
    });
    const root = document.createElement("div");
    await desk(root);
    const t = root.textContent ?? "";
    expect(t).toContain("0.1 GB free");
    expect(t).toContain("Daily bars cannot be read");
    expect(t).toContain("Nothing is decided on old bars");
    expect(t).toContain("last copy is in use");
    expect(t).toContain("below zero");
  });
});

describe("Missed fill", () => {
  it("lists fills booked by hand with a take-back that needs a reason", async () => {
    const calls = answer({
      "/api/fills/candidates": {
        orders: [],
        halts: [],
        halts_src: "table halts",
        by_hand: [{ exec_id: "manual-x", order_ref: "me-20261130-GLDM-BUY", side: "BUY", shares: 3, symbol: "GLDM", price: 72.16, src: "table fills, row id=1" }],
        taken_back: [],
      },
      "/api/fills/manual/take-back": { exec_id: "manual-x" },
    });
    const root = document.createElement("div");
    await fills(root);
    expect(root.querySelector('input[name="again"]')!.parentElement!.textContent).toBe(" Second fill, like one already booked");
    const btn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Take back") as HTMLButtonElement;
    btn.click();
    await settle();
    expect(calls.some((c) => c.path.includes("take-back"))).toBe(false);
    expect(root.textContent).toContain("Say why");
    (root.querySelector('input[aria-label="Why it was wrong"]') as HTMLInputElement).value = "wrong order";
    btn.click();
    await settle();
    const sent = calls.find((c) => c.path.includes("take-back"));
    expect(sent?.body).toEqual({ exec_id: "manual-x", why: "wrong order", mode: "paper" });
  });
});

describe("Setup: news providers", () => {
  it("lists every provider the Gateway gave, each with a switch that posts only that code", async () => {
    const list = [
      { code: "BRFG", name: "Briefing.com General Market Columns", on: true, state: "ok", items: 2, src: "no row code=BRFG in table news_switches" },
      { code: "DJ-N", name: "Dow Jones Global Equity Trader", on: true, state: "ok", items: 5, src: "no row code=DJ-N in table news_switches" },
    ];
    const calls = answer({ "/api/setup/news": { saved: true, news_providers: [list[0], { ...list[1], on: false, state: "down", detail: "switched off on Setup; not read" }] } });
    const root = newsPanel(list);
    expect(root.textContent).toContain("DJ-N");
    expect(root.textContent).toContain("Dow Jones Global Equity Trader");
    const btns = [...root.querySelectorAll("button")].filter((b) => b.textContent === "ON");
    expect(btns.length).toBe(2);
    btns[1].click();
    await settle();
    await settle();
    expect(calls).toEqual([{ method: "POST", path: "/api/setup/news", body: { code: "DJ-N", on: false } }]);
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "OFF")).toBe(true);
  });
});

import { watchesPage, ideasPage } from "../src/pages/watches";
describe("Watches and Ideas", () => {
  it("lists a watch with its state and history; act cannot be picked", async () => {
    answer({ "/api/watches": { watches: [{ watch: { id: 3, owner: "claude", label: "GLDM below $71.00", state: "cannot check", state_detail: "no last price", action: "notify", expires_at: "2026-12-30T15:00:00Z", cooldown_mins: 240, muted: false }, events: [{ at: "2026-11-30T15:00:00Z", what: "cannot check", seen: "", why: "no last price" }], src: "table watches, row id=3" }] } });
    const root = document.createElement("div");
    await watchesPage(root);
    await settle();
    expect(root.textContent).toContain("GLDM below $71.00");
    expect(root.textContent).toContain("ASKJ");
    expect(root.textContent).toContain("cannot check: no last price");
    const act = [...root.querySelectorAll("option")].find((o) => o.value === "act") as HTMLOptionElement;
    expect(act.disabled).toBe(true);
  });
  it("Ideas: a proposed instruction is confirmed with one tap; others only dismissed", async () => {
    const calls = answer({
      "/api/ideas/7/confirm": { saved: true },
      "/api/ideas": { ideas: [
        { id: 7, source: "claude", kind: "instruction", symbol: "", title: "ASKJ proposes: bot1 skip entries", why: "CPI", evidence: "{}", status: "new", created_at: "2026-11-30T15:00:00Z" },
        { id: 8, source: "watch", kind: "finding", symbol: "GLDM", title: "Watch 3", why: "below", evidence: "{}", status: "new", created_at: "2026-11-30T15:00:00Z" },
      ] },
    });
    const root = document.createElement("div");
    await ideasPage(root);
    await settle();
    const confirms = [...root.querySelectorAll("button")].filter((b) => b.textContent === "Confirm");
    expect(confirms.length).toBe(1);
    expect(root.textContent).toContain("ASKJ's proposal");
    confirms[0].click();
    await settle();
    expect(calls.some((c) => c.path === "/api/ideas/7/confirm" && c.method === "POST")).toBe(true);
  });
  it("Ideas: a paper proposal for a bot now live asks again with Confirm LIVE", async () => {
    const calls = answer({
      "/api/ideas/7/confirm": { saved: false, ask_live: true, words: "bot1 is live now; this was proposed while it was paper." },
      "/api/ideas": { ideas: [
        { id: 7, source: "claude", kind: "instruction", symbol: "", title: "ASKJ proposes: bot1 skip entries", why: "CPI", evidence: "{}", status: "new", created_at: "2026-11-30T15:00:00Z" },
      ] },
    });
    const root = document.createElement("div");
    await ideasPage(root);
    await settle();
    const confirm = [...root.querySelectorAll("button")].find((b) => b.textContent === "Confirm") as HTMLButtonElement;
    confirm.click();
    await settle();
    expect(root.textContent).toContain("proposed while it was paper");
    expect(confirm.textContent).toBe("Confirm LIVE");
    confirm.click();
    await settle();
    const posts = calls.filter((c) => c.path === "/api/ideas/7/confirm");
    expect(posts.map((c) => c.body)).toEqual([{}, { live: true }]);
  });
});

describe("Strategies: the settings as plain rows", () => {
  const bot1 = () => ({
    bot1: {
      core: { engine: "QQQ", safe: "GLD", line_days: 200 },
      funding: "on_top",
      slot: 0.2,
      margin_rate: 0.055,
      size_rule: false,
      ai_layer: false,
      cash: "BIL",
      trade_as: { GLD: "GLDM", QQQ: "QQQM" },
      starting_money: 5000,
      live_money: 0,
      cost: { slippage: 0.0003, per_share: 0.005, min_per_order: 1.0, max_share_of_trade: 0.01 },
      sleeves: [
        { name: "XLC dip-buy", ticker: "XLC", family: "DIP-BUY", enabled: true, exit_above_avg_days: 5, line_days: 200, max_days: 10, rsi_below: 10, stop: 0.08 },
        { name: "XLY dip-buy", ticker: "XLY", family: "DIP-BUY", enabled: true, exit_above_avg_days: 5, line_days: 200, max_days: 10, rsi_below: 10, stop: 0.08 },
      ],
    },
  });
  const rows = (el: HTMLElement) => [...el.querySelectorAll("ul.srows > li")].map((li) => li.textContent);

  it("words each thing bot1 does from its settings, each number with its setting's name", () => {
    Object.defineProperty(window, "innerWidth", { value: 375, configurable: true });
    const el = settingsFold("bot1", bot1(), 5);
    const r = rows(el);
    expect(r).toEqual([
      "Core: holds QQQM (for QQQ) while QQQ closes above its 200-day average, else GLDM (for GLD); switched at the next open, in whole shares, and set back to its target when it drifts more than 5 points from its target weight at a close.",
      "XLC dip-buy: buys XLC at the next open after a close with its 2-day RSI below 10 while it closes above its 200-day average.",
      "XLC dip-buy: sells at the next open after a close above its 5-day average, or after its 10th close in the trade, whichever comes first; a stop 8% below the entry price sits at the broker from the entry day; stops work 9:30-4:00 only.",
      "XLY dip-buy: buys XLY at the next open after a close with its 2-day RSI below 10 while it closes above its 200-day average.",
      "XLY dip-buy: sells at the next open after a close above its 5-day average, or after its 10th close in the trade, whichever comes first; a stop 8% below the entry price sits at the broker from the entry day; stops work 9:30-4:00 only.",
      "Each sleeve trade uses a slot of 20% of the book's equity at its signal close (size rule off: never halved). A trade whose slot cannot buy one whole share is skipped, and that sleeve waits for its signal to end before a new trade.",
      "Sleeve trades are bought on top of the core with borrowed money at 5.5% a year (on_top). The core never borrows, but may leave the sleeves' loan in place.",
      "Starting money in the backtest: $5,000. The running bot sizes from its own book's equity, not from this.",
      "Costs assumed on every trade: slippage of 0.03% of the traded value, plus $0.005 a share, at least $1.00 and at most 1% of the trade's value.",
      "AI layer: off.",
      "Cash fund for the AI layer's cash calls: BIL.",
      "live_money: 0",
    ]);
    const srcs = [...el.querySelectorAll("ul.srows [data-src]")].map((b) => b.getAttribute("data-src"));
    for (const k of ["bot1.core.line_days", "bot1.slot", "bot1.margin_rate", "bot1.cost.slippage", "bot1.sleeves[0].stop", "bot1.sleeves[1].rsi_below", "bot1.trade_as.QQQ", "bot1.starting_money", "bot1.live_money"])
      expect(srcs, k).toContain(`config/system.yaml, ${k}`);
    const inner = el.querySelector("details.sjson") as HTMLDetailsElement;
    expect(inner.querySelector("summary")!.textContent).toBe("As the bot reads it");
    expect(JSON.parse(inner.querySelector("pre")!.textContent!)).toEqual(bot1());
    expect(el.querySelector("p.dim.small")!.textContent).toContain("Steer it with an instruction, ASKJ or Limits");
    expect(el.textContent).not.toContain("Research desk");
    expect(el.querySelector("table")).toBeNull();
    expect(el.querySelector("[style]")).toBeNull();
  });

  it("shows a setting it has no words for, a sleeve switched off, and markup as text", () => {
    const s = bot1();
    (s.bot1.sleeves[1] as any).enabled = false;
    (s.bot1 as any).new_knob = 3;
    (s.bot1.sleeves[0] as any).name = "<img src=x onerror=alert(1)>";
    const el = settingsFold("bot1", s);
    const r = rows(el);
    expect(r).toContain("new_knob: 3");
    expect(r).toContain("XLY dip-buy: switched off (enabled: false); it trades nothing.");
    expect(r).toContain("XLY dip-buy exit_above_avg_days: 5");
    expect(el.querySelector("ul.srows img")).toBeNull();
    expect(r.some((x) => x!.startsWith("<img src=x onerror=alert(1)>: buys XLC"))).toBe(true);
  });

  it("words bot1_ai's layer, and shows the other strategies' settings as name and value", () => {
    const el = settingsFold("bot1_ai", { ...bot1(), bot1_ai: { rules: "bot1", ai_layer: true } }, 5);
    const r = rows(el);
    expect(rows(settingsFold("bot1", bot1(), 7.5))[0]).toContain("drifts more than 7.5 points");
    expect(rows(settingsFold("bot1", bot1()))[0]).toContain("drifts more than its drift limit");
    expect(r).toContain("Trades the rules of bot1, in its own book.");
    expect(r.filter((x) => x!.startsWith("AI layer"))).toHaveLength(1);
    expect(r.find((x) => x!.startsWith("AI layer: on."))).toBeTruthy();
    const srcs = [...el.querySelectorAll("ul.srows [data-src]")].map((b) => b.getAttribute("data-src"));
    expect(srcs).toContain("crates/strategies/src/account.rs, DRIFT_POINTS");
    const me = settingsFold("me", { me: "manual trades from the order ticket" });
    expect(rows(me)).toEqual(["me: manual trades from the order ticket"]);
    expect(me.querySelector("p.dim.small")).toBeNull();
  });
});

describe("Directing a bot", () => {
  it("picks no kind by itself, previews exactly what it holds back, and Give sends only what was previewed", async () => {
    const calls = answer({
      "/api/instructions/preview": { words: "bot1: no new entries at the 2026-11-30 open (exits and stops go)", changes: "At the 2026-11-30 open it holds back BUY 69 GLDM.", held_back: ["BUY 69 GLDM"] },
      "/api/instructions": { saved: true, id: 7, words: "bot1: no new entries" },
    });
    const root = instructionPanel("bot1", [], []);
    const kind = root.querySelector("select") as HTMLSelectElement;
    const give = [...root.querySelectorAll("button")].find((b) => b.textContent === "Give") as HTMLButtonElement;
    expect(kind.value).toBe("");
    expect(give.disabled).toBe(true);
    give.click();
    await settle();
    expect(calls.length).toBe(0);
    kind.value = "skip_entries";
    kind.dispatchEvent(new Event("change"));
    await settle();
    await settle();
    expect(root.textContent).toContain("holds back BUY 69 GLDM");
    expect(give.disabled).toBe(false);
    give.click();
    await settle();
    const sent = calls.filter((c) => c.path === "/api/instructions");
    expect(sent.length).toBe(1);
    expect((sent[0].body as any).kind).toBe("skip_entries");
    expect((sent[0].body as any).symbol).toBe("");
  });
});

import { modeSwitch } from "../src/live";

describe("The live switch (the live step)", () => {
  it("going live without a kept login opens the setup form; the form never shows the password again", async () => {
    const calls = answer({
      "/api/strategies/mode": { saved: false, need_login: true },
      "/api/live/login": { saved: true, login_set: true },
    });
    const root = modeSwitch("bot1", "paper", "no row", false);
    const live = [...root.querySelectorAll("button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement;
    live.click();
    await settle();
    await settle();
    const pass = root.querySelector('input[type="password"]') as HTMLInputElement;
    const user = root.querySelector('input[aria-label="IBKR username"]') as HTMLInputElement;
    expect(pass && user).toBeTruthy();
    user.value = "someone";
    pass.value = "a secret";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await settle();
    expect(calls.some((c) => c.path === "/api/live/login")).toBe(true);
    expect(pass.value).toBe("");
    expect(user.value).toBe("");
    expect(root.textContent).not.toContain("a secret");
    expect(pass.getAttribute("autocomplete")).toBe("new-password");
    expect(user.getAttribute("autocomplete")).toBe("off");
  });

  it("a tap shows what will happen and switches only on CONFIRM, with the preview's token", async () => {
    const calls: any[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      const body = init.body ? JSON.parse(String(init.body)) : null;
      calls.push({ path, body });
      const data = body?.confirm
        ? { saved: true, words: "bot1: live, live autonomy alerts", preview: ["bot1 goes live on alerts"] }
        : { saved: false, confirm: "abc123", preview: ["It waits: its paper book holds 69 GLDM.", "At the next pre-open run (8:35 am) it sells all of it"], src: "tables" };
      return new Response(JSON.stringify(data), { status: 200 });
    });
    const root = modeSwitch("bot1", "paper", "no row", true);
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "LIVE") as HTMLButtonElement).click();
    await settle();
    expect(root.textContent).toContain("holds 69 GLDM");
    expect(calls.length).toBe(1);
    expect(calls[0].body.confirm).toBeUndefined();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "CONFIRM LIVE") as HTMLButtonElement).click();
    await settle();
    expect(calls.length).toBe(2);
    expect(calls[1].body.confirm).toBe("abc123");
    expect(root.textContent).toContain("bot1: live");
  });
});

describe("A switch that waits", () => {
  it("says it plainly and Cancel ends it", async () => {
    const calls: any[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      calls.push({ path, body: init.body ? JSON.parse(String(init.body)) : null });
      return new Response(JSON.stringify({ saved: true, words: "bot1: the switch to live is cancelled; it stays paper" }), { status: 200 });
    });
    const root = modeSwitch("bot1", "paper", "no row", true, { to: "live", words: "Switching to live after it sells 69 GLDM at the next open", src: "table mode_switches" });
    expect(root.textContent).toContain("Switching to live after it sells 69 GLDM at the next open.");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Cancel switch") as HTMLButtonElement).click();
    await settle();
    expect(calls[0].path).toBe("/api/strategies/switch-cancel");
    expect(calls[0].body).toEqual({ strategy: "bot1" });
    expect(root.textContent).toContain("stays paper");
    expect(root.textContent).not.toContain("Switching to live after");
  });
});

describe("The live setup form leaves nothing behind", () => {
  it("empties both boxes when sent, even when the login is refused", async () => {
    const sent: string[] = [];
    vi.stubGlobal("fetch", async (_: string, init: RequestInit) => {
      sent.push(String(init.body));
      return new Response(JSON.stringify({ error: "not a login's shape" }), { status: 400 });
    });
    const { liveForm } = await import("../src/live");
    const f = liveForm(() => {});
    const user = f.querySelector('input[aria-label="IBKR username"]') as HTMLInputElement;
    const pass = f.querySelector('input[type="password"]') as HTMLInputElement;
    user.value = "someone";
    pass.value = "a secret";
    f.dispatchEvent(new Event("submit"));
    expect(pass.value).toBe("");
    expect(user.value).toBe("");
    await settle();
    expect(sent).toHaveLength(1);
    expect(JSON.parse(sent[0])).toEqual({ username: "someone", password: "a secret" });
    expect(f.textContent).toContain("not a login's shape");
    for (const i of Array.from(f.querySelectorAll("input"))) expect((i as HTMLInputElement).value).toBe("");
    expect(f.outerHTML).not.toContain("a secret");
    expect(f.outerHTML).not.toContain("someone");
    expect(pass.getAttribute("autocomplete")).toBe("new-password");
    expect(user.getAttribute("autocomplete")).toBe("off");
  });
});

describe("A live book on alerts that differs", () => {
  it("offers My trade, marked as differing, not halted", async () => {
    const { haltLine } = await import("../src/live");
    const row = haltLine({ strategy: "bot1", symbol: "GLDM", detail: "GLDM: the books hold 69", alerts: true }, document.createElement("div"));
    expect(row.textContent).toContain("LIVE DIFFERS bot1");
    expect(row.textContent).not.toContain("HALT");
    expect(row.querySelector("button")?.textContent).toBe("My trade");
  });
});

describe("A reply's ? in plain words", () => {
  it("says cost, the model's plain name, and outside services only when used", async () => {
    const { gearWords, gearTag, modelName } = await import("../src/claude");
    expect(modelName("claude-sonnet-5-5")).toBe("Sonnet 5.5");
    expect(modelName("claude-fable-5-2")).toBe("Fable 5.2");
    expect(modelName("claude-opus-5")).toBe("Opus 5");
    expect(gearWords({ model: "claude-sonnet-5-5", cost_usd: 0.0412, web_searches: 3 })).toBe("$0.04 · Sonnet 5.5 · 3 web searches");
    expect(gearWords({ model: "claude-opus-5-5", cost_usd: 0.12 })).toBe("$0.12 · Opus 5.5");
    expect(gearWords({ model: "claude-opus-5-5", cost_usd: 0.3, bigdata_units: 1.5, browser_seconds: 90 })).toBe("$0.30 · Opus 5.5 · 1.5 Bigdata.com query units · 1.5 browser minutes");
    expect(gearWords({ model: "claude-opus-5-5", cost_usd: 0.3, bigdata_not_given: 1, bigdata_research_thousands: 2.5 })).toBe(
      "$0.30 · Opus 5.5 · 1 Bigdata.com call: cost not given by Bigdata · 2.5 thousand research tokens (before credits)",
    );
    expect(gearWords({ model: "claude-opus-5-5", cost_usd: 0.3, bigdata_credits: 10.4, bigdata_model_tokens: 1650 })).toBe("$0.30 · Opus 5.5 · 10.4 Bigdata.com credits · 1,650 research model tokens, not priced");
    const tag = gearTag({ gear: "quick", model: "claude-opus-5-5", cost_usd: 0.02, cache_read: 12000, cache_write: 400, uncached: 50, output: 300 } as any)!;
    const tip = tag.querySelector(".hint-tip")!.textContent ?? "";
    expect(tip).toBe("$0.02 · Opus 5.5");
    expect(tip).not.toMatch(/cache|token|uncached|output|table/i);
  });
});

describe("Setup: key forms", () => {
  const STATUS = {
    telegram_bot_token: "set",
    telegram_chat_id: "set",
    may_send_secrets: true,
    paper_account: "DU1234520",
    paper_account_src: "IBKR Gateway",
    paper_account_pinned: "not set",
    news_providers: [],
    bigdata_key: "set",
    browserbase_key: "not set",
    browserbase_project: "not set",
    tested: { telegram: "ok", bigdata: "failed", browserbase: null },
    logins: {
      telegram: { name: "telegram", state: "connected", since: "2026-11-30T15:00:00Z", checked: "2026-12-01T14:00:00Z" },
      bigdata: { name: "bigdata", state: "saved", why: "Bigdata.com answered HTTP 401" },
      browserbase: { name: "browserbase", state: "not_set" },
      paper_pin: { name: "paper_pin", state: "not_set" },
    },
  };
  const sectionOf = (root: HTMLElement, title: string) =>
    [...root.querySelectorAll("section, .panel")].find((p) => p.querySelector("h2")?.textContent?.startsWith(title)) as HTMLElement;
  const boxOf = (root: HTMLElement, cls: string) => root.querySelector(`.login-box.${cls}`) as HTMLElement;

  it("tells the three states apart by a word and a colour, and a connected box takes no typing", async () => {
    answer({ "/api/setup/status": STATUS });
    const root = document.createElement("div");
    await setup(root);
    await settle();
    const tg = boxOf(sectionOf(root, "Telegram"), "connected");
    expect(tg.querySelector(".login-state.connected")!.textContent).toBe("CONNECTED");
    expect(tg.textContent).toContain("since");
    expect(tg.textContent).toContain("last checked");
    expect(tg.querySelector("input, textarea, form")).toBeNull();
    expect([...tg.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Test message", "DISCONNECT"]);
    const vendors = sectionOf(root, "Bigdata.com");
    const bd = boxOf(vendors, "saved");
    expect(bd.querySelector(".login-state.saved")!.textContent).toBe("SAVED · NOT CONFIRMED");
    expect(bd.textContent).toContain("HTTP 401");
    expect(bd.querySelector('input[aria-label="Bigdata.com API key"]')).not.toBeNull();
    expect([...bd.querySelectorAll("button")].some((b) => b.textContent === "DISCONNECT")).toBe(true);
    const bb = boxOf(sectionOf(root, "Browserbase"), "not-set");
    expect(bb.querySelector(".login-state.not-set")!.textContent).toBe("NOT SET");
    expect(bb.querySelector('input[aria-label="Browserbase API key"]')).not.toBeNull();
    expect([...bb.querySelectorAll("button")].some((b) => b.textContent === "DISCONNECT")).toBe(false);
    for (const t of ["Telegram", "Bigdata.com", "Kalshi", "IBKR paper account"]) expect(sectionOf(root, t).textContent).toContain("DISCONNECT");
  });

  it("Disconnect says what goes first, asks the password only where needed, and draws the box again", async () => {
    let status: any = STATUS;
    const calls: any[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      const body = init.body ? JSON.parse(String(init.body)) : null;
      calls.push({ path, body });
      if (path.startsWith("/api/setup/status")) return new Response(JSON.stringify(status), { status: 200 });
      if (path.startsWith("/api/setup/disconnect")) {
        if (!body.confirm) return new Response(JSON.stringify({ confirm: "Disconnect Telegram? Removed: TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID, from .env.", password: false }), { status: 200 });
        status = { ...STATUS, telegram_bot_token: "not set", telegram_chat_id: "not set", telegram_usable: false, logins: { ...STATUS.logins, telegram: { name: "telegram", state: "not_set" } } };
        return new Response(JSON.stringify({ done: true }), { status: 200 });
      }
      return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    });
    const seen: unknown[] = [];
    window.addEventListener("station:telegram", (e) => seen.push((e as CustomEvent).detail));
    const root = document.createElement("div");
    await setup(root);
    await settle();
    const tg = sectionOf(root, "Telegram");
    ([...tg.querySelectorAll("button")].find((b) => b.textContent === "DISCONNECT") as HTMLButtonElement).click();
    await settle();
    expect(tg.textContent).toContain("Removed: TELEGRAM_BOT_TOKEN");
    expect(tg.querySelector('input[aria-label="Screen password"]')).toBeNull();
    expect(calls.filter((c) => c.path === "/api/setup/disconnect")).toHaveLength(1);
    ([...tg.querySelectorAll("button")].find((b) => b.textContent === "Disconnect") as HTMLButtonElement).click();
    await settle();
    await settle();
    await settle();
    expect(calls.filter((c) => c.path === "/api/setup/disconnect")[1].body).toEqual({ login: "telegram", confirm: true });
    expect(tg.querySelector(".login-state.not-set")).not.toBeNull();
    expect(tg.querySelector('input[aria-label="Bot token"]')).not.toBeNull();
    expect(seen).toContain(false);
  });

  it("a password asked is sent once and emptied", async () => {
    const calls = answer({
      "/api/setup/disconnect": (p: string) => (p ? { confirm: "Disconnect Kalshi Live?", password: true } : {}),
      "/api/setup/status": STATUS,
    });
    const { loginBox } = await import("../src/logins");
    const box = loginBox({ name: "kalshi_live", state: "connected", since: "2026-11-30T15:00:00Z", checked: "2026-11-30T15:00:00Z" }, { done: () => {} });
    ([...box.querySelectorAll("button")].find((b) => b.textContent === "DISCONNECT") as HTMLButtonElement).click();
    await settle();
    const pw = box.querySelector('input[aria-label="Screen password"]') as HTMLInputElement;
    expect(pw).not.toBeNull();
    pw.value = "a made up password 5";
    ([...box.querySelectorAll("button")].find((b) => b.textContent === "Disconnect") as HTMLButtonElement).click();
    expect(pw.value).toBe("");
    await settle();
    expect(calls.filter((c) => c.path === "/api/setup/disconnect")[1].body).toEqual({ login: "kalshi_live", confirm: true, password: "a made up password 5" });
  });
});

describe("Setup: IBKR paper account", () => {
  it("pins the account the Gateway reported after one confirm, then says pinned", async () => {
    const calls: any[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      const body = init.body ? JSON.parse(String(init.body)) : null;
      calls.push({ path, body });
      const out = body?.confirm ? { saved: true, pinned: "DU…520" } : { confirm: "Pin DU…520? It is checked at the next 8:00 start." };
      return new Response(JSON.stringify(out), { status: 200 });
    });
    const root = paperAccountPanel({ paper_account: "DU1234520", paper_account_src: "IBKR Gateway", paper_account_pinned: "not set", may_send_secrets: true });
    const pin = [...root.querySelectorAll("button")].find((b) => b.textContent === "Pin") as HTMLButtonElement;
    expect(root.querySelector("input")).toBeNull();
    pin.click();
    await settle();
    expect(calls[0].body).toEqual({ account: "DU1234520" });
    expect(root.textContent).toContain("next 8:00 start");
    expect(root.querySelector(".login-state")!.textContent).toBe("NOT SET");
    const ok = [...root.querySelectorAll("button")].find((b) => b.textContent === "Confirm") as HTMLButtonElement;
    ok.click();
    await settle();
    expect(calls[1].body).toEqual({ account: "DU1234520", confirm: true });
    expect(root.textContent).toContain("Pinned.");
    expect(calls.some((c) => c.path === "/api/setup/status")).toBe(true);
  });

  it("once pinned and reported, is CONNECTED with DISCONNECT in place of Unpin and Pin", () => {
    const root = paperAccountPanel({ paper_account: "DU1234520", paper_account_pinned: "set", may_send_secrets: true, logins: { paper_pin: { name: "paper_pin", state: "connected", since: "2026-11-30T13:00:00Z", checked: "2026-12-01T13:00:00Z" } } });
    const words = [...root.querySelectorAll("button")].map((b) => b.textContent);
    expect(words).toContain("DISCONNECT");
    expect(words).not.toContain("Pin");
    expect(words).not.toContain("Unpin");
    expect(root.querySelector(".login-state.connected")).not.toBeNull();
  });

  it("offers no Pin for an account that is not DU", () => {
    const other = paperAccountPanel({ paper_account: "U7654321", paper_account_pinned: "not set", may_send_secrets: true });
    expect([...other.querySelectorAll("button")].some((b) => b.textContent === "Pin")).toBe(false);
  });
});

describe("Setup: Kalshi", () => {
  const SET_OK = { site: "demo", set: true, demo_set: true, live_set: false, state: "ok", detail: "It works. Balance $10.00 (Demo)" };
  it("a connected site's box is locked, the other site's stays its own, and Test sits with the site in use", () => {
    const root = kalshiPanel({
      kalshi: SET_OK,
      may_send_secrets: true,
      logins: { kalshi_demo: { name: "kalshi_demo", state: "connected", since: "2026-11-30T13:00:00Z", checked: "2026-12-01T13:00:00Z" }, kalshi_live: { name: "kalshi_live", state: "not_set" } },
    });
    const [demo, live] = [...root.querySelectorAll(".k-site")] as HTMLElement[];
    expect(demo.querySelector("form, input, textarea")).toBeNull();
    expect([...demo.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Test", "DISCONNECT"]);
    expect(live.querySelector('input[aria-label="Live key ID"]')).not.toBeNull();
    expect([...live.querySelectorAll("button")].some((b) => b.textContent === "Test")).toBe(false);
    expect(live.textContent).toContain("Use Live first");
  });

  it("sends the site, key ID and pasted key once, empties every box, and never keeps them", async () => {
    const calls = answer({ "/api/setup/kalshi": { saved: true, kalshi: { ...SET_OK, state: "untested" } } });
    const root = kalshiPanel({ kalshi: { site: "demo", set: false, state: "off" }, may_send_secrets: true });
    const form = root.querySelector("form") as HTMLFormElement;
    expect(form.hidden).toBe(false);
    expect(form.getAttribute("autocomplete")).toBe("off");
    const id = form.querySelector('input[aria-label="Demo key ID"]') as HTMLInputElement;
    const pem = form.querySelector("textarea") as HTMLTextAreaElement;
    expect(id.type).toBe("password");
    expect(id.getAttribute("autocomplete")).toBe("off");
    expect(pem.getAttribute("autocomplete")).toBe("off");
    expect((form.querySelector('input[type="file"]') as HTMLInputElement).accept).toContain(".pem");
    id.value = "key-id-1234-5678";
    pem.value = "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----";
    form.dispatchEvent(new Event("submit"));
    expect(id.value).toBe("");
    expect(pem.value).toBe("");
    await settle();
    const sent = calls.filter((c) => c.path === "/api/setup/kalshi");
    expect(sent).toHaveLength(1);
    expect(sent[0].body).toEqual({ site: "demo", key_id: "key-id-1234-5678", private_key: "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----" });
    expect(root.textContent).toContain("Saved");
  });

  it("a picked key file is read and sent once, and nothing of it is kept", async () => {
    const calls = answer({ "/api/setup/kalshi": { saved: true, kalshi: { ...SET_OK, state: "untested" } } });
    const root = kalshiPanel({ kalshi: { site: "demo", set: false, state: "off" }, may_send_secrets: true });
    const form = root.querySelector("form") as HTMLFormElement;
    const file = form.querySelector('input[type="file"]') as HTMLInputElement;
    const pemText = "-----BEGIN PRIVATE KEY-----\npicked\n-----END PRIVATE KEY-----";
    Object.defineProperty(file, "files", { configurable: true, value: [{ size: pemText.length, text: async () => pemText }] });
    file.dispatchEvent(new Event("change"));
    await settle();
    expect(root.textContent).toContain("file read");
    (form.querySelector('input[aria-label="Demo key ID"]') as HTMLInputElement).value = "key-id-1234-5678";
    form.dispatchEvent(new Event("submit"));
    await settle();
    const sent = calls.filter((c) => c.path === "/api/setup/kalshi");
    expect(sent).toHaveLength(1);
    expect((sent[0].body as any).private_key).toBe(pemText);
    expect(root.textContent).not.toContain("file read");
    form.dispatchEvent(new Event("submit"));
    await settle();
    expect((calls.filter((c) => c.path === "/api/setup/kalshi")[1].body as any).private_key).toBe("");
    Object.defineProperty(file, "files", { configurable: true, value: [{ size: 99999, text: async () => "x" }] });
    file.dispatchEvent(new Event("change"));
    await settle();
    expect(root.textContent).toContain("too big to be a private key");
  });

  it("offers the other site only when its key is there", () => {
    const one = kalshiPanel({ kalshi: SET_OK, may_send_secrets: true });
    expect([...one.querySelectorAll("button")].some((b) => b.textContent === "Use Live")).toBe(false);
    const both = kalshiPanel({ kalshi: { ...SET_OK, live_set: true }, may_send_secrets: true });
    expect([...both.querySelectorAll("button")].some((b) => b.textContent === "Use Live")).toBe(true);
  });

  it("the top bar says demo, LIVE in red, off, not tested, or which site failed and why", () => {
    expect(kalshiWords(SET_OK).text).toBe("● demo");
    const live = kalshiWords({ ...SET_OK, site: "live", tested_at: "2026-11-29T01:15:00Z" });
    expect(live.text).toBe("● LIVE");
    expect(live.cls).toBe("live-mark");
    expect(live.title).toBe("tested 8:15 pm");
    expect(kalshiWords({ state: "off" }).text).toBe("○ off");
    expect(kalshiWords({ state: "untested" }).text).toBe("○ not tested");
    const f = kalshiWords({ state: "failed", site: "demo", reason: "Kalshi does not know this key ID on the Demo site" });
    expect(f.text.startsWith("! Demo: Kalshi does not know")).toBe(true);
    expect(f.title).toBe("Demo: Kalshi does not know this key ID on the Demo site");
  });

  const VIEW = {
    set: true,
    site: "demo",
    live_on: true,
    balance: "$1,234.56",
    balance_src: "Kalshi Demo site, GET /portfolio/balance",
    at_risk: "$4.50",
    today: "$0.00",
    today_cents: 0,
    positions: [{ ticker: "KXFED-26DEC-T4.00", name: "Fed above 4%", side: "YES", count: 10, avg_cents: 45, now_cents: 50, pl_cents: 50, exposure_cents: 450 }],
    positions_src: "p",
    orders: [{ order_id: "o1", ticker: "KXFED-26DEC-T4.00", words: "BUY NO 2 @ 40¢", left: 2 }],
    orders_src: "o",
    limits: { per_order_cents: 1000, total_cents: 5000, daily_loss_cents: 2000 },
    mine: [],
    stops: [],
    read_at: "2026-11-28T20:00:00Z",
  };

  it("the Kalshi page reads once when opened and again only on Refresh; prices are only read", async () => {
    const calls = answer({ "/api/kalshi/prices": { connected: false, quotes: {}, index: {} }, "/api/kalshi": VIEW });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    expect(root.textContent).toContain("DEMO");
    expect(root.textContent).toContain("$1,234.56");
    expect(root.textContent).toContain("Fed above 4%");
    expect(root.textContent).toContain("▲ $0.50");
    expect(root.textContent).toContain("BUY NO 2 @ 40¢");
    expect(root.textContent).toContain("Demo: trading is always on.");
    expect(calls.filter((c) => c.path === "/api/kalshi")).toHaveLength(1);
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Refresh") as HTMLButtonElement).click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/kalshi")).toHaveLength(2);
    expect(calls.every((c) => c.method === "GET")).toBe(true);
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Send (demo)")).toBe(true);
    root.remove();
  });

  it("cash shows in total and per exchange behind a tap; a market with no cash on its exchange says so; Move cash confirms with both balances", async () => {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/search": { markets: [{ ticker: "KXTENNIS", name: "Tennis match", yes_bid: 50, yes_ask: 52, exchange_index: 3, no_cash: true }] },
      "/api/kalshi/market": { ticker: "KXTENNIS", name: "Tennis match", yes_bid: 50, yes_ask: 52, no_bid: 48, no_ask: 50, exchange_index: 3, no_cash: true, site: "demo", read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi/move": { ok: true, confirm: "Move $5.00 from exchange 0 to exchange 3. Exchange 0: $1,234.56 now, $1,229.56 after. Exchange 3: $0.00 now, $5.00 after." },
      "/api/kalshi": { ...VIEW, positions: [], orders: [], cash_by_index: [{ index: 0, cash: "$1,234.56", cents: 123456 }, { index: 3, cash: "$0.00", cents: 0 }], cash_by_index_src: "b" },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    const host = btn("Move cash").closest("div[hidden]") as HTMLElement | null;
    expect(host).not.toBeNull();
    btn("Exchanges").click();
    expect((btn("Move cash").closest("div.k-fields")?.parentElement as HTMLElement).hidden).toBe(false);
    expect(root.textContent).toContain("Exchange 0 $1,234.56 · Exchange 3 $0.00");
    const q = root.querySelector('input[aria-label="Find a market by words or ticker"]') as HTMLInputElement;
    q.value = "tennis";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    expect(root.querySelector("tr[data-ticker=KXTENNIS]")?.textContent).toContain("No cash on this market's exchange: move some");
    btn("Tennis match").click();
    await settle();
    await settle();
    expect(root.querySelectorAll(".note.warn").length).toBe(2);
    (root.querySelector('input[aria-label="Amount $"]') as HTMLInputElement).value = "5";
    (root.querySelector('select[aria-label="To exchange"]') as HTMLSelectElement).value = "3";
    btn("Move cash").click();
    await settle();
    expect(root.textContent).toContain("Exchange 0: $1,234.56 now, $1,229.56 after. Exchange 3: $0.00 now, $5.00 after.");
    expect(calls.filter((c) => c.path === "/api/kalshi/move" && (c.body as any).confirm === true)).toHaveLength(0);
    btn("Confirm").click();
    await settle();
    const sent = calls.filter((c) => c.path === "/api/kalshi/move").map((c) => c.body);
    expect(sent[1]).toEqual({ site: "demo", from: 0, to: 3, amount: 5, confirm: true });
  });

  it("on Live the strip and Send are marked LIVE in red, and turning it on takes the screen password", async () => {
    const calls = answer({ "/api/kalshi/prices": { quotes: {}, index: {} }, "/api/kalshi/live": { saved: true }, "/api/kalshi": { ...VIEW, site: "live", live_on: false } });
    const root = document.createElement("div");
    await kalshiPage(root);
    const send = [...root.querySelectorAll("button")].find((b) => b.textContent === "Send (LIVE)") as HTMLButtonElement;
    expect(send.className).toBe("send-live");
    expect(root.querySelector(".k-strip .live-mark")?.textContent).toBe("LIVE");
    expect(root.textContent).toContain("Live trading: off.");
    (root.querySelector('input[aria-label="Screen password"]') as HTMLInputElement).value = "my long phrase";
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Turn on") as HTMLButtonElement).click();
    await settle();
    const on = calls.find((c) => c.path === "/api/kalshi/live");
    expect(on?.body).toEqual({ site: "live", on: true, password: "my long phrase" });
    expect((root.querySelector('input[aria-label="Screen password"]') as HTMLInputElement | null)?.value ?? "").toBe("");
  });

  it("Send says the refusal the server gives, and a Preview shows cost, fee, the most to lose and what each limit leaves", async () => {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/market": { ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi/preview": { ok: true, preview: { words: "BUY 10 YES KXFED resting at 63¢", opening: true, cost_cents: 630, fee_cents: 17, most_loss_cents: 647, pays_cents: 1000, per_order_left_cents: 353, total_left_cents: 4353, daily_left_cents: 2000 }, src: "s" },
      "/api/kalshi/send": { ok: false, refused: "this order could lose $12.93, more than your $10.00 per order" },
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const q = root.querySelector('input[aria-label="Find a market by words or ticker"]') as HTMLInputElement;
    expect(q).not.toBeNull();
    answer({
      "/api/kalshi/search": { markets: [{ ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, last: 62, volume_24h: 900 }] },
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/market": { ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi/preview": { ok: true, preview: { words: "BUY 10 YES KXFED resting at 63¢", opening: true, cost_cents: 630, fee_cents: 17, most_loss_cents: 647, pays_cents: 1000, per_order_left_cents: 353, total_left_cents: 4353, daily_left_cents: 2000 }, src: "s" },
      "/api/kalshi/send": { ok: false, refused: "this order could lose $12.93, more than your $10.00 per order" },
    });
    q.value = "fed";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Fed cuts") as HTMLButtonElement).click();
    await settle();
    await settle();
    expect((root.querySelector('input[aria-label="Limit ¢"]') as HTMLInputElement).value).toBe("63");
    (root.querySelector('input[aria-label="Count"]') as HTMLInputElement).value = "10";
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Preview") as HTMLButtonElement).click();
    await settle();
    await settle();
    expect(root.textContent).toContain("Cost $6.30 · fee about $0.17 · most you can lose about $6.47 · pays $10.00 if right");
    expect(root.textContent).toContain("$3.53 per order");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Send (demo)") as HTMLButtonElement).click();
    await settle();
    await settle();
    expect(root.textContent).toContain("more than your $10.00 per order");
    expect(calls.length).toBeGreaterThan(0);
  });

  it("a Preview marks what is left of today's loss as a least while a sale just made is counted at the most it could have lost", async () => {
    let unlisted = 198;
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/market": { ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi/search": { markets: [{ ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63 }] },
      "/api/kalshi/preview": () => ({ ok: true, preview: { words: "BUY 1 YES KXFED resting at 50¢", opening: true, cost_cents: 50, fee_cents: 2, most_loss_cents: 52, pays_cents: 100, per_order_left_cents: 948, total_left_cents: 4948, daily_left_cents: 2000 - unlisted, unlisted_sales_cents: unlisted }, src: "s" }),
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const q = root.querySelector('input[aria-label="Find a market by words or ticker"]') as HTMLInputElement;
    q.value = "fed";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Fed cuts") as HTMLButtonElement).click();
    await settle();
    await settle();
    const preview = [...root.querySelectorAll("button")].find((b) => b.textContent === "Preview") as HTMLButtonElement;
    preview.click();
    await settle();
    await settle();
    expect(root.querySelector(".pv")?.textContent).toContain("· at least $18.02 of today's loss (a sale just made is counted at the most it could have lost, $1.98, until Kalshi lists it)");
    unlisted = 0;
    preview.click();
    await settle();
    await settle();
    expect(root.querySelector(".pv")?.textContent).toContain("· $20.00 of today's loss");
    expect(root.querySelector(".pv")?.textContent).not.toContain("at least");
  });

  it("every write names the site the page shows, and a site changed elsewhere redraws the page for it", async () => {
    let now = "demo";
    const calls: { path: string; body: any }[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      calls.push({ path, body: init.body ? JSON.parse(String(init.body)) : null });
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (path.startsWith("/api/kalshi/prices")) return ok({ quotes: {}, index: {}, site_in_use: now });
      if (path.startsWith("/api/kalshi/site")) return ok({ site: now, set: true, state: "ok" });
      if (path === "/api/kalshi") return ok({ ...VIEW, site: now });
      if (now === "live" && init.body && JSON.parse(String(init.body)).site !== "live")
        return new Response(JSON.stringify({ error: "This page shows Demo; the site in use is now Live. Reload." }), { status: 409 });
      return ok({ ok: true, plan: ["cancel KXFED BUY NO 2 @ 40¢"], sent: [] });
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
    btn("Cancel all").click();
    await settle();
    expect(calls.find((c) => c.path === "/api/kalshi/cancel-all")?.body).toEqual({ site: "demo", confirm: false });
    let told: any = null;
    window.addEventListener("station:kalshi", (e) => (told = (e as CustomEvent).detail));
    now = "live";
    btn("Confirm").click();
    await settle();
    expect(root.textContent).toContain("This page shows Demo; the site in use is now Live. Reload.");
    await new Promise((r) => setTimeout(r, 2100));
    await settle();
    await settle();
    expect(root.querySelector(".k-strip .live-mark")?.textContent).toBe("LIVE");
    expect(root.textContent).toContain("The site in use is now Live.");
    expect(btn("Send (LIVE)")).toBeTruthy();
    expect(told?.site).toBe("live");
    for (const c of calls.filter((c) => c.body && c.path.startsWith("/api/kalshi"))) expect(c.body.site).toMatch(/demo|live/);
    const reads = () => calls.filter((c) => c.path === "/api/kalshi").length;
    const before = reads();
    await new Promise((r) => setTimeout(r, 2200));
    expect(reads()).toBe(before);
    root.remove();
  });

  it("a Cancel all list confirms for the site and account it was read for, and a read for another site takes it away", async () => {
    let view: any = VIEW;
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/cancel-all": { ok: true, plan: ["cancel KXA BUY NO 2 @ 40¢"], site: "demo", account: "user:abc" },
      "/api/kalshi": () => view,
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => (b.textContent ?? "").startsWith(t)) as HTMLButtonElement | undefined;
    btn("Cancel all")!.click();
    await settle();
    btn("Confirm")!.click();
    await settle();
    const sent = calls.filter((c) => c.path === "/api/kalshi/cancel-all").map((c) => c.body as any);
    expect(sent[1]).toEqual({ site: "demo", account: "user:abc", confirm: true });
    btn("Cancel all")!.click();
    await settle();
    expect(btn("Confirm")).toBeDefined();
    view = { ...VIEW, site: "live", live_on: false };
    btn("Refresh")!.click();
    await settle();
    await settle();
    expect(root.querySelector(".k-strip .live-mark")?.textContent).toBe("LIVE");
    expect(btn("Confirm")).toBeUndefined();
  });

  it("a first read that fails shows the site the server says, never DEMO by default", async () => {
    vi.stubGlobal("fetch", async (path: string) => {
      const ok = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status });
      if (path.startsWith("/api/kalshi/prices")) return ok({ quotes: {}, index: {}, site_in_use: "live" });
      if (path === "/api/kalshi/site") return ok({ site: "live", state: "ok" });
      return ok({ error: "Kalshi's Live site did not answer (Io)" }, 502);
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    expect(root.textContent).toContain("Not read: Kalshi's Live site did not answer (Io)");
    expect(root.querySelector(".k-strip .live-mark")?.textContent).toBe("LIVE");
    expect(root.querySelector(".k-strip .demo-mark")).toBeNull();
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Send (LIVE)")).toBe(true);
    root.remove();
  });

  it("says which earlier job Cancel all, Sell everything or a stop is waiting for, with its age", async () => {
    let prices: any = { quotes: {}, index: {}, busy: { job: "Send", secs: 42 }, waiting: ["Cancel all", "a look at the stops", "Preview"] };
    answer({ "/api/kalshi/prices": () => prices, "/api/kalshi": VIEW });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    await settle();
    await settle();
    expect(root.querySelector(".note.warn")?.textContent).toBe("Cancel all, a look at the stops: waiting for an earlier job (Send, 42 s)");
    prices = { quotes: {}, index: {}, waiting: [] };
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Refresh") as HTMLButtonElement).click();
    await settle();
    await settle();
    await settle();
    expect(root.querySelector(".note.warn")).toBeNull();
    root.remove();
  });

  it("says what Kalshi's reads do not show yet after a write", async () => {
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/cancel-all": { ok: true, plan: ["cancel KXA BUY NO 2 @ 40¢"], site: "demo", account: "user:1", sent: [{ ok: true, unfilled: 0, words: "KXA BUY NO 2 @ 40¢: cancelled" }], not_seen: ["KXA BUY NO 2 @ 40¢: cancelled: Kalshi's resting orders still list it"] },
      "/api/kalshi": VIEW,
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => (b.textContent ?? "").startsWith(t)) as HTMLButtonElement;
    btn("Cancel all").click();
    await settle();
    btn("Confirm").click();
    await settle();
    await settle();
    expect([...root.querySelectorAll(".note.warn")].map((n) => n.textContent)).toEqual(["Kalshi's reads do not show this yet (not seen yet; Refresh in a moment): KXA BUY NO 2 @ 40¢: cancelled: Kalshi's resting orders still list it"]);
  });

  it("Sell everything and Close say what filled and what did not, never a bare Done", async () => {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/sell-everything": { ok: true, plan: ["SELL 10 YES KXFED-26DEC-T4.00 now at 48¢ or better"], hold: [{ ticker: "KXFED-26DEC-T4.00", worst_cents: 48 }], sent: [
        { ok: true, unfilled: 0, words: "KXA BUY NO 2 @ 40¢: cancelled" },
        { ok: true, filled: 0, unfilled: 10, words: "SELL 10 YES KXFED-26DEC-T4.00 now at 48¢ or better: nothing filled at that price" },
      ] },
      "/api/kalshi/close": { ok: true, confirm: "SELL 10 YES KXFED-26DEC-T4.00 now at 48¢ or better", worst_cents: 48, sent: [{ ok: true, filled: 3, unfilled: 7, words: "SELL 10 YES KXFED-26DEC-T4.00 now at 48¢ or better: 3 of 10 filled, 7 not filled at that price" }] },
      "/api/kalshi": VIEW,
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => (b.textContent ?? "").startsWith(t)) as HTMLButtonElement;
    (root.querySelector('input[aria-label="Slippage ¢ for Sell everything"]') as HTMLInputElement).value = "2";
    btn("Sell everything").click();
    await settle();
    btn("Confirm").click();
    await settle();
    await settle();
    const bad = [...root.querySelectorAll(".note.bad")].map((n) => n.textContent);
    expect(bad).toEqual(["Not done (still held or listed): SELL 10 YES KXFED-26DEC-T4.00 now at 48¢ or better: nothing filled at that price"]);
    expect([...root.querySelectorAll(".note.good")].map((n) => n.textContent)).toEqual(["Done: KXA BUY NO 2 @ 40¢: cancelled"]);
    btn("Close").click();
    await settle();
    btn("Confirm:").click();
    await settle();
    await settle();
    expect(root.textContent).toContain("Not done (still held or listed): SELL 10 YES KXFED-26DEC-T4.00 now at 48¢ or better: 3 of 10 filled, 7 not filled at that price");
    const sells = calls.filter((c) => c.path === "/api/kalshi/sell-everything").map((c) => c.body as any);
    expect(sells[1]).toEqual({ site: "demo", account: "", slippage_cents: 2, hold: [{ ticker: "KXFED-26DEC-T4.00", worst_cents: 48 }], confirm: true });
    const closes = calls.filter((c) => c.path === "/api/kalshi/close").map((c) => c.body as any);
    expect(closes[1]).toEqual({ site: "demo", ticker: "KXFED-26DEC-T4.00", worst_cents: 48, confirm: true });
  });

  it("says when the stops are not being checked, and which Kalshi job is in the way", async () => {
    vi.stubGlobal("fetch", async (path: string) => {
      const ok = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status });
      if (path.startsWith("/api/kalshi/prices")) return ok({ quotes: {}, index: {} });
      if (path === "/api/kalshi")
        return ok({ ...VIEW, stops: [{ id: 3, ticker: "KXFED", side: "yes", count: 2, stop_cents: 30, how: "at market", status: "armed", detail: "" }], stops_trouble: { since: "2026-11-28T20:00:00Z", why: "Kalshi's Demo site did not answer (Io)" } });
      return ok({ error: "Kalshi is still busy with Sell everything (started 95 seconds ago); nothing else is sent until it ends. Try again in a moment." }, 503);
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    expect(root.querySelector(".note.bad")?.textContent).toBe("Not checked since 3:00:00 pm: Kalshi's Demo site did not answer (Io)");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Cancel all") as HTMLButtonElement).click();
    await settle();
    expect(root.textContent).toContain("Kalshi is still busy with Sell everything (started 95 seconds ago)");
  });

  it("says stops that are not watched even when none shows for the account in use", async () => {
    answer({ "/api/kalshi/prices": { quotes: {}, index: {} }, "/api/kalshi": { ...VIEW, stops: [], stops_trouble: { since: "2026-11-28T20:00:00Z", why: "stops on KXFED belong to another Kalshi account than the key in use reads: NOT watched" } } });
    const root = document.createElement("div");
    await kalshiPage(root);
    expect(root.querySelector(".note.bad")?.textContent).toBe("Not checked since 3:00:00 pm: stops on KXFED belong to another Kalshi account than the key in use reads: NOT watched");
  });

  it("Sell everything lists a fill not seen yet and offers its Confirm, never Nothing to do", async () => {
    const line = "KXFED: not seen yet: your fill there is not among Kalshi's positions yet, so it cannot be sold now; ask again in a moment";
    answer({ "/api/kalshi/prices": { quotes: {}, index: {} }, "/api/kalshi/sell-everything": { ok: true, plan: [line], hold: [], site: "demo", account: "user:1" }, "/api/kalshi": { ...VIEW, positions: [], orders: [] } });
    const root = document.createElement("div");
    await kalshiPage(root);
    const btn = (t: string) => [...root.querySelectorAll("button")].find((b) => (b.textContent ?? "").startsWith(t)) as HTMLButtonElement;
    (root.querySelector('input[aria-label="Slippage ¢ for Sell everything"]') as HTMLInputElement).value = "2";
    btn("Sell everything").click();
    await settle();
    expect(root.querySelector(".pv")?.textContent).toBe(line);
    expect(btn("Confirm")).toBeTruthy();
    expect(root.textContent).not.toContain("Nothing to do.");
  });

  it("says an own order that could not be checked, and what this program ended by itself", async () => {
    const notes = ["could not check one of this program's orders (KXFED BUY 1 YES at 1¢, made 14 minutes ago): Kalshi had a problem on its side (HTTP 503); try again later"];
    const ended = ["KXFED BUY 1 YES: not at Kalshi: its read by id answered 404 on two looks a minute apart; it is ended here and no longer counted", "stop on KXFED YES 2 at 30¢, at market: ended, nothing held now"];
    answer({ "/api/kalshi/prices": { quotes: {}, index: {} }, "/api/kalshi": { ...VIEW, notes, ended, ended_src: "e" } });
    const root = document.createElement("div");
    await kalshiPage(root);
    expect([...root.querySelectorAll(".note.warn")].map((n) => n.textContent)).toEqual([...notes, ...ended]);
    expect(root.querySelector('.note.warn [data-src="e"]')?.textContent).toBe(ended[0]);
  });

  it("a stop on the ticket is at market unless at my price is picked, which starts 2¢ under the stop", async () => {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/market": { ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi/search": { markets: [{ ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63 }] },
      "/api/kalshi/preview": { ok: false, refused: "x" },
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const box = (l: string) => root.querySelector(`input[aria-label="${l}"]`) as HTMLInputElement;
    expect(box("Stop slippage ¢")).toBeNull();
    const pressed = () => [...root.querySelectorAll('.seg button[aria-pressed="true"]')].map((b) => b.textContent);
    const kind = (name: string) => [...root.querySelectorAll(".seg button")].find((b) => b.textContent === name) as HTMLButtonElement;
    const type = (l: string, v: string) => {
      box(l).value = v;
      box(l).dispatchEvent(new Event("input"));
    };
    expect(kind("AT MARKET").closest("p")!.hidden).toBe(true);
    expect(box("Sell no lower than ¢").closest("label")!.hidden).toBe(true);
    const q = box("Find a market by words or ticker");
    q.value = "fed";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Fed cuts") as HTMLButtonElement).click();
    await settle();
    await settle();
    const preview = [...root.querySelectorAll("button")].find((b) => b.textContent === "Preview") as HTMLButtonElement;
    preview.click();
    await settle();
    const sent = () => calls.filter((c) => c.path === "/api/kalshi/preview").map((c) => (c.body as any).ticket);
    expect(sent()[0].stop_cents).toBeUndefined();
    expect(sent()[0].stop_kind).toBeUndefined();
    expect(sent()[0].stop_slippage_cents).toBeUndefined();
    type("Stop ¢", "40");
    expect(kind("AT MARKET").closest("p")!.hidden).toBe(false);
    expect(pressed()).toContain("AT MARKET");
    expect(box("Sell no lower than ¢").closest("label")!.hidden).toBe(true);
    preview.click();
    await settle();
    expect(sent()[1]).toMatchObject({ stop_cents: 40, stop_kind: "market" });
    expect("stop_floor_cents" in sent()[1]).toBe(false);
    kind("AT MY PRICE").click();
    expect(box("Sell no lower than ¢").closest("label")!.hidden).toBe(false);
    expect(box("Sell no lower than ¢").value).toBe("38");
    expect([...root.querySelectorAll("span")].find((s) => s.textContent === " May not sell in a fast fall.")!.hidden).toBe(false);
    preview.click();
    await settle();
    expect(sent()[2]).toMatchObject({ stop_cents: 40, stop_kind: "price", stop_floor_cents: 38 });
    type("Stop ¢", "50");
    expect(box("Sell no lower than ¢").value).toBe("48");
    type("Sell no lower than ¢", "45");
    type("Stop ¢", "52");
    preview.click();
    await settle();
    expect(sent()[3]).toMatchObject({ stop_cents: 52, stop_kind: "price", stop_floor_cents: 45 });
    type("Sell no lower than ¢", "");
    preview.click();
    await settle();
    expect(sent().length).toBe(4);
    expect(root.querySelector(".note.bad")?.textContent).toBe("Sell no lower than: whole cents.");
  });

  it("the ticket keeps the long words about watched stops behind a ?, with one short line only for at my price", async () => {
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/market": { ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi/search": { markets: [{ ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63 }] },
      "/api/kalshi/preview": { ok: true, preview: { words: "BUY 1 YES KXFED now at up to 63¢; stop 40¢, at market", opening: true, cost_cents: 63, fee_cents: 2, most_loss_cents: 65, pays_cents: 100, per_order_left_cents: 935, total_left_cents: 4935, daily_left_cents: 2000 }, src: "s" },
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const box = (l: string) => root.querySelector(`input[aria-label="${l}"]`) as HTMLInputElement;
    const button = (name: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement;
    const inView = () => {
      const copy = button("Preview").closest("section")!.cloneNode(true) as HTMLElement;
      copy.querySelectorAll(".hint, [hidden]").forEach((e) => e.remove());
      return copy.textContent ?? "";
    };
    const q = box("Find a market by words or ticker");
    q.value = "fed";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    button("Fed cuts").click();
    await settle();
    await settle();
    box("Stop ¢").value = "40";
    box("Stop ¢").dispatchEvent(new Event("input"));
    const how = button("AT MARKET").closest("p")!;
    expect(how.hidden).toBe(false);
    expect(how.querySelector(".hint .hint-tip")?.textContent).toContain("A watched stop: kept by this program");
    expect(how.querySelector(".hint button")?.getAttribute("aria-label")).toBe("Explain watched stops");
    expect(inView()).not.toContain("A watched stop:");
    expect(inView()).not.toContain("May not sell in a fast fall.");
    expect(inView()).toContain("A watched stop works only while the terminal is running.");
    button("Preview").click();
    await settle();
    await settle();
    expect(inView()).toContain("stop 40¢, at market");
    expect(inView()).not.toContain("A watched stop:");
    button("AT MY PRICE").click();
    expect(inView()).toContain("May not sell in a fast fall.");
    expect(inView()).not.toContain("A watched stop:");
  });

  it("the ticket names the instrument: the event and the outcome, when it closes and the ticker; Preview and Send name the outcome", async () => {
    const market = { ticker: "KXNBAAST-26NOV29MIACLE-RC4", event_ticker: "KXNBAAST-26NOV29MIACLE", name: "Ryan Conwell: 4+", outcome: "Ryan Conwell: 4+", close_time: "2026-11-30T03:00:00Z", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" };
    let event: string | null = "MIA Heat vs CLE Cavaliers: Assists";
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/market": market,
      "/api/kalshi/event": () => (event ? { event_ticker: market.event_ticker, title: event, site: "demo" } : { error: "Kalshi answered 404" }),
      "/api/kalshi/search": { markets: [{ ticker: market.ticker, name: market.name, yes_bid: 61, yes_ask: 63 }] },
      "/api/kalshi/preview": { ok: true, instrument: "Ryan Conwell: 4+", preview: { words: "BUY 1 YES KXNBAAST-26NOV29MIACLE-RC4 at 63¢", opening: true, cost_cents: 63, fee_cents: 2, most_loss_cents: 65, pays_cents: 100, per_order_left_cents: 935, total_left_cents: 4935, daily_left_cents: 2000 }, src: "s" },
      "/api/kalshi/send": { ok: true, instrument: "Ryan Conwell: 4+", sent: { ok: true, words: "BUY 1 YES KXNBAAST-26NOV29MIACLE-RC4 at 63¢: resting" } },
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const box = (l: string) => root.querySelector(`input[aria-label="${l}"]`) as HTMLInputElement;
    const button = (name: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement;
    const inst = () => root.querySelector(".k-inst") as HTMLElement;
    const lines = () => [...inst().children].map((c) => [c.className, c.textContent]);
    const closes = `${Date.parse(market.close_time) > Date.now() ? "Closes" : "Closed"} ${nyClose(market.close_time)} NY · KXNBAAST-26NOV29MIACLE-RC4`;
    expect(nyClose(market.close_time, Date.parse("2026-11-29T12:00:00Z"))).toBe("Sun 10:00 pm");
    expect(inst().textContent).toBe("Pick a market");
    expect(inst().parentElement!.firstElementChild?.nextElementSibling).toBe(inst());
    const q = box("Find a market by words or ticker");
    q.value = "conwell";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    button("Ryan Conwell: 4+").click();
    await settle();
    await settle();
    expect(lines()).toEqual([
      ["k-name", "Ryan Conwell: 4+"],
      ["k-sub", "MIA Heat vs CLE Cavaliers: Assists"],
      ["dim", closes],
    ]);
    button("Preview").click();
    await settle();
    await settle();
    expect(root.querySelector(".pv")?.textContent).toContain("Ryan Conwell: 4+ · BUY 1 YES KXNBAAST-26NOV29MIACLE-RC4 at 63¢");
    button("Send (demo)").click();
    await settle();
    await settle();
    expect(root.textContent).toContain("Ryan Conwell: 4+ · BUY 1 YES KXNBAAST-26NOV29MIACLE-RC4 at 63¢: resting");
    event = null;
    button("Ryan Conwell: 4+").click();
    await settle();
    await settle();
    expect(lines()).toEqual([
      ["k-name", "Ryan Conwell: 4+"],
      ["dim", closes],
    ]);
  });

  it("a page served by an older build than the one answering is told to reload, and its ticket names its build", async () => {
    const meta = document.createElement("meta");
    meta.setAttribute("name", "station-build");
    meta.setAttribute("content", "old-build");
    document.head.appendChild(meta);
    let build = "old-build";
    const calls = answer({
      "/api/kalshi/prices": () => ({ quotes: {}, index: {}, site_in_use: "demo", build }),
      "/api/kalshi/market": { ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi/search": { markets: [{ ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63 }] },
      "/api/kalshi/preview": { ok: false, refused: "x" },
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    await kalshiPage(root);
    const box = (l: string) => root.querySelector(`input[aria-label="${l}"]`) as HTMLInputElement;
    const button = (name: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement;
    const q = box("Find a market by words or ticker");
    q.value = "fed";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    button("Fed cuts").click();
    await settle();
    await settle();
    expect(root.textContent).not.toContain("Reload this page");
    button("Preview").click();
    await settle();
    await settle();
    expect((calls.find((c) => c.path === "/api/kalshi/preview")?.body as any).page).toBe("old-build");
    build = "new-build";
    button("Fed cuts").click();
    await settle();
    await settle();
    expect(root.textContent).toContain("Reload this page: the program was updated");
    root.remove();
    meta.remove();
  });

  it("every new stop starts at market, its price following the stop: after a Send, another market, a cleared stop", async () => {
    const calls = answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/market": (p: string) => ({ ticker: p.includes("KXCPI") ? "KXCPI" : "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63, no_bid: 37, no_ask: 39, last: 62, site: "demo", read_at: "2026-11-28T20:00:00Z" }),
      "/api/kalshi/search": { markets: [{ ticker: "KXFED", name: "Fed cuts", yes_bid: 61, yes_ask: 63 }, { ticker: "KXCPI", name: "CPI up", yes_bid: 61, yes_ask: 63 }] },
      "/api/kalshi/preview": { ok: false, refused: "x" },
      "/api/kalshi/send": { ok: true, sent: { ok: true, words: "sent" } },
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const box = (l: string) => root.querySelector(`input[aria-label="${l}"]`) as HTMLInputElement;
    const pressed = () => [...root.querySelectorAll('.seg button[aria-pressed="true"]')].map((b) => b.textContent);
    const button = (name: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement;
    const type = (l: string, v: string) => {
      box(l).value = v;
      box(l).dispatchEvent(new Event("input"));
    };
    const floor = () => box("Sell no lower than ¢");
    const atMarket = () => {
      expect(pressed()).toContain("AT MARKET");
      expect(pressed()).not.toContain("AT MY PRICE");
      expect(floor().closest("label")!.hidden).toBe(true);
    };
    const q = box("Find a market by words or ticker");
    q.value = "fed";
    q.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    await settle();
    button("Fed cuts").click();
    await settle();
    await settle();
    type("Stop ¢", "40");
    button("AT MY PRICE").click();
    type("Sell no lower than ¢", "36");
    button("Send (demo)").click();
    await settle();
    await settle();
    expect(calls.filter((c) => c.path === "/api/kalshi/send").map((c) => (c.body as any).ticket)[0]).toMatchObject({ stop_cents: 40, stop_kind: "price", stop_floor_cents: 36 });
    atMarket();
    button("AT MY PRICE").click();
    expect(floor().value).toBe("38");
    type("Sell no lower than ¢", "30");
    button("CPI up").click();
    await settle();
    await settle();
    atMarket();
    expect(box("Stop ¢").value).toBe("");
    button("AT MY PRICE").click();
    expect(floor().value).toBe("");
    type("Sell no lower than ¢", "33");
    type("Stop ¢", "");
    type("Stop ¢", "50");
    atMarket();
    button("Preview").click();
    await settle();
    const previewed = calls.filter((c) => c.path === "/api/kalshi/preview").map((c) => (c.body as any).ticket)[0];
    expect(previewed).toMatchObject({ ticker: "KXCPI", stop_cents: 50, stop_kind: "market" });
    expect("stop_floor_cents" in previewed).toBe(false);
    button("AT MY PRICE").click();
    expect(floor().value).toBe("48");
  });

  it("a working stop's line names its kind", async () => {
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi": {
        ...VIEW,
        stops: [
          { id: 3, ticker: "KXFED", side: "yes", count: 2, stop_cents: 40, how: "at market", status: "armed", detail: "" },
          { id: 4, ticker: "KXCPI", side: "no", count: 1, stop_cents: 40, how: "no lower than 36¢", status: "armed", detail: "" },
        ],
      },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const text = root.textContent ?? "";
    expect(text).toContain("KXFED · name not read YES 2 at 40¢, at market: armed");
    expect(text).toContain("KXCPI · name not read NO 1 at 40¢, no lower than 36¢: armed");
  });

  it("turning Live off says the Live stops still armed with their markets, and Disarm all takes them away", async () => {
    const armed = ["KXFED YES 4 at 40¢, at market", "KXCPI NO 1 at 30¢, no lower than 26¢"];
    let view: any = { ...VIEW, site: "live", live_on: true };
    const calls: { path: string; body: unknown }[] = [];
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (init?.body) calls.push({ path, body: JSON.parse(String(init.body)) });
      if (path.startsWith("/api/kalshi/prices")) return ok({ quotes: {}, index: {} });
      if (path === "/api/kalshi/live") {
        view = { ...view, live_on: false, live_armed_off: armed };
        return ok({ saved: true, live_on: false, armed });
      }
      if (path === "/api/kalshi/stops/disarm") {
        const b = JSON.parse(String(init?.body ?? "{}"));
        if (!b.confirm) return ok({ confirm: "Disarm 2 Live stops?", ids: [7, 8], stops: armed });
        view = { ...view, live_armed_off: [] };
        return ok({ disarmed: 1, taken: [armed[0]], left: [`${armed[1]} (at its sale this moment)`] });
      }
      return ok(view);
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Turn off") as HTMLButtonElement).click();
    await settle();
    const line = "Live trading is off, and these Live stops are still armed: they sell if hit. KXFED YES 4 at 40¢, at market · KXCPI NO 1 at 30¢, no lower than 26¢";
    expect(root.textContent).toContain(line);
    const disarm = [...root.querySelectorAll("button")].find((b) => b.textContent === "Disarm all") as HTMLButtonElement;
    disarm.click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/kalshi/stops/disarm")).toHaveLength(1);
    expect(root.textContent).toContain("Disarm 2 Live stops?");
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Disarm") as HTMLButtonElement).click();
    await settle();
    expect(calls.at(-1)).toEqual({ path: "/api/kalshi/stops/disarm", body: { confirm: true, ids: [7, 8] } });
    expect(root.textContent).not.toContain(line);
    expect(root.textContent).toContain("Taken away: KXFED YES 4 at 40¢, at market");
    expect(root.textContent).toContain("Left armed: KXCPI NO 1 at 30¢, no lower than 26¢ (at its sale this moment)");
  });

  it("a stop that needs you is said in red, with its Cancel", async () => {
    const detail = "NEEDS YOU: its sale's answer was not clear, and two minutes on Kalshi's reads neither confirm nor rule out that it sold";
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi": { ...VIEW, stops: [{ id: 3, ticker: "KXFED", side: "yes", count: 2, stop_cents: 40, how: "at market", status: "armed", needs_you: true, detail }] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const line = [...root.querySelectorAll("p.bad")].find((p) => (p.textContent ?? "").includes("KXFED · name not read YES 2"));
    expect(line?.textContent).toContain(`KXFED · name not read YES 2 at 40¢, at market: needs you (${detail})`);
    expect([...(line?.querySelectorAll("button") ?? [])].map((b) => b.textContent)).toEqual(["Cancel"]);
  });

  it("a hit stop that keeps trying says how many times and why, in red, with its Cancel", async () => {
    const detail = "trying to sell (12 tries): SELL 2 YES KXFED now at 1¢ or better: not sent: Kalshi says too many requests; try again in a minute";
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi": { ...VIEW, stops: [{ id: 3, ticker: "KXFED", side: "yes", count: 2, stop_cents: 40, how: "at market", status: "armed", trying: true, detail }] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const line = [...root.querySelectorAll("p.bad")].find((p) => (p.textContent ?? "").includes("KXFED · name not read YES 2"));
    expect(line?.textContent).toContain(`KXFED · name not read YES 2 at 40¢, at market: ${detail}`);
    expect([...(line?.querySelectorAll("button") ?? [])].map((b) => b.textContent)).toEqual(["Cancel"]);
  });

  it("Close after a sale not known yet says why and counts down to when it sells", async () => {
    const why = "a sale there is not known yet (its answer was not clear), so nothing more is sold for two minutes after it was sent";
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi": {
        ...VIEW,
        positions: [
          { ticker: "KXFED", side: "YES", count: 2, avg_cents: 50, now_cents: 40, exposure_cents: 100, close_at: new Date(Date.now() + 75_000).toISOString(), close_why: why },
          { ticker: "KXCPI", side: "YES", count: 1, avg_cents: 50, now_cents: 40, exposure_cents: 50 },
        ],
      },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const row = root.querySelector('tr[data-ticker="KXFED"]') as HTMLElement;
    const closeOf = (t: string) =>
      [...root.querySelectorAll(`tr[data-ticker="${t}"] button`)].find((x) => (x.textContent ?? "").startsWith("Close")) as HTMLButtonElement;
    const b = closeOf("KXFED");
    expect(b.disabled).toBe(true);
    expect(b.textContent).toMatch(/^Close in 7[45]s$/);
    expect(row.textContent).toContain(why);
    const other = closeOf("KXCPI");
    expect([other.disabled, other.textContent]).toEqual([false, "Close"]);
  });

  it("a stop that fired stays listed for a day with what it sold, or that its price is not read yet", async () => {
    const stop = { side: "yes", count: 2, stop_cents: 40, how: "at market", status: "fired", detail: "fired: SELL 2 YES KXFED now at 1¢ or better: 2 filled" };
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi": {
        ...VIEW,
        stops: [
          { ...stop, id: 5, ticker: "KXFED", recent: true, sold: "sold 2 at 38¢: lost $0.50 against its buy at 63¢, before fees" },
          { ...stop, id: 6, ticker: "KXCPI", recent: true, sold: "sold 2; price not read yet" },
          { ...stop, id: 7, ticker: "KXOLD", recent: false, sold: "sold 2 at 20¢: lost $0.86 against its buy at 63¢, before fees" },
        ],
      },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    const lines = [...root.querySelectorAll("p")].map((p) => (p.textContent ?? "").trim()).filter((t) => t.includes(": fired"));
    expect(lines).toEqual([
      "KXFED · name not read YES 2 at 40¢, at market: fired (fired: SELL 2 YES KXFED now at 1¢ or better: 2 filled); sold 2 at 38¢: lost $0.50 against its buy at 63¢, before fees",
      "KXCPI · name not read YES 2 at 40¢, at market: fired (fired: SELL 2 YES KXFED now at 1¢ or better: 2 filled); sold 2; price not read yet",
    ]);
  });

  it("the ticket's PERPS tab reads perps markets, margin balances and positions, and sends nothing", async () => {
    const PERPS = {
      site: "demo",
      enabled: true,
      not_on: null,
      markets: [
        { ticker: "KXBTCPERP", title: "Bitcoin", open: true, price: 1.2345, bid: 1.23, ask: 1.24, leverage: 10, funding: { rate: 0.0001, next: "2026-11-30T05:00:00Z" } },
        { ticker: "KXGOLDPERP", title: "Gold", open: false, price: 40, bid: null, ask: null, leverage: 5 },
      ],
      markets_total: 143,
      markets_src: "m",
      balances: { settled_funds: 100, subaccounts: [{ subaccount: 64, kind: "isolated", equity: 120.5, available: 80, initial_margin: 30, maintenance_margin: 15, position_value: 300, resting_orders_margin: 0 }] },
      balances_src: "b",
      positions: [{ ticker: "KXBTCPERP", subaccount: 64, kind: "isolated", position: -3, entry: 1.3, mark: 1.235, unrealized: 0.195, liquidation: 1.9 }],
      positions_src: "p",
      read_at: "2026-11-28T20:00:00Z",
    };
    const calls = answer({ "/api/kalshi/prices": { quotes: {}, index: {} }, "/api/kalshi/perps": PERPS, "/api/kalshi": { ...VIEW, positions: [], orders: [] } });
    const root = document.createElement("div");
    await kalshiPage(root);
    const tab = [...root.querySelectorAll("button")].find((b) => b.textContent === "PERPS") as HTMLButtonElement;
    const preview = [...root.querySelectorAll("button")].find((b) => b.textContent === "Preview") as HTMLButtonElement;
    expect(preview.closest("div[hidden]")).toBeNull();
    tab.click();
    await settle();
    await settle();
    expect(preview.closest("div[hidden]")).not.toBeNull();
    const body = root.querySelector(".k-perps") as HTMLElement;
    expect((body.parentElement as HTMLElement).hidden).toBe(false);
    const row = (t: string) => [...(body.querySelector(`tr[data-perp="${t}"]`) as HTMLElement).querySelectorAll("td")].map((c) => c.textContent);
    expect(row("KXBTCPERP")).toEqual(["●Bitcoin Perpetual10.0xKXBTCPERP", "$1.2345", "+0.0100%"]);
    const named = body.querySelector('tr[data-perp="KXBTCPERP"] td') as HTMLElement;
    expect([...named.children].map((c) => [c.className, c.textContent])).toEqual([["w k-pm-top", "●Bitcoin Perpetual10.0x"], ["dim small", "KXBTCPERP"]]);
    expect(body.querySelector('[data-k="perps-site"]')?.textContent).toBe("Perps · DEMO");
    expect(row("KXGOLDPERP")).toEqual(["○Gold Perpetual5.0xKXGOLDPERP", "$40.00", "—"]);
    expect(body.textContent).toContain("Settled funds $100.00");
    expect(body.textContent).toContain("64 isolated$120.50$80.00$30.00$15.00$300.00$0.00");
    expect(body.textContent).toContain("KXBTCPERP · 64 isolatedshort 3$1.30$1.235▲ $0.195$1.90");
    expect(body.textContent).toContain("2 of 143 markets · as of");
    const btns = [...body.parentElement!.querySelectorAll("button")].filter((b) => !b.hasAttribute("data-src")).map((b) => b.textContent);
    expect(btns).toEqual(expect.arrayContaining(["Refresh", "?", "All", "Open only", "Bitcoin Perpetual", "Gold Perpetual", "Positions (1)", "Margin & Balances", "Funding History", "Contract Specs"]));
    expect(calls.every((c) => c.method === "GET")).toBe(true);
  });

  it("the PERPS tab says in one line when the account has no perps", async () => {
    answer({
      "/api/kalshi/prices": { quotes: {}, index: {} },
      "/api/kalshi/perps": { site: "demo", enabled: false, not_on: "Perps are not turned on for this Kalshi account (Demo)", markets: [{ ticker: "KXBTCPERP", title: "Bitcoin", open: true, price: 1.2345, bid: 1.23, ask: 1.24, leverage: 10 }], markets_total: 1, balances: null, positions: [], read_at: "2026-11-28T20:00:00Z" },
      "/api/kalshi": { ...VIEW, positions: [], orders: [] },
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "PERPS") as HTMLButtonElement).click();
    await settle();
    await settle();
    const body = root.querySelector(".k-perps") as HTMLElement;
    expect(body.querySelector("p.dim")?.textContent).toBe("Perps are not turned on for this Kalshi account (Demo)");
    expect(body.textContent).not.toContain("Settled funds");
    expect(body.querySelectorAll("tr[data-perp]").length).toBe(1);
  });

  it("the PERPS tab says its own site and a failed five-second read, reads again for another site, and keeps one chain of reads", async () => {
    const market = { ticker: "KXBTCPERP", title: "Bitcoin", open: true, price: 1.2345, bid: 1.23, ask: 1.24, leverage: 10 };
    let view: any = { site: "demo", enabled: true, markets: [market], markets_total: 1, balances: null, positions: [], read_at: "2026-11-28T20:00:00Z" };
    let prices: any = { site: "demo", markets: [{ ...market, price: 2 }], read_at: "2026-11-28T20:00:05Z" };
    let status = 200;
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string) => {
      calls.push(path);
      const ok = (v: unknown, s = 200) => new Response(JSON.stringify(v), { status: s });
      if (path.startsWith("/api/kalshi/prices")) return ok({ quotes: {}, index: {}, site_in_use: "demo" });
      if (path === "/api/kalshi/perps/prices") return ok(prices, status);
      if (path === "/api/kalshi/perps") return ok(view);
      return ok({ ...VIEW, positions: [], orders: [] });
    });
    const root = document.createElement("div");
    document.body.appendChild(root);
    vi.useFakeTimers();
    try {
      await kalshiPage(root);
      const btn = (t: string, within: ParentNode = root) => [...within.querySelectorAll("button")].find((b) => b.textContent === t) as HTMLButtonElement;
      btn("PERPS").click();
      await vi.advanceTimersByTimeAsync(0);
      const body = root.querySelector(".k-perps") as HTMLElement;
      const tab = body.parentElement as HTMLElement;
      const text = (k: string) => body.querySelector(`[data-k="${k}"]`)?.textContent;
      const reads = (p: string) => calls.filter((c) => c === p).length;
      expect(text("perps-site")).toBe("Perps · DEMO");
      expect(text("price")).toBe("$1.2345");
      await vi.advanceTimersByTimeAsync(5000);
      expect(text("price")).toBe("$2.00");
      status = 502;
      prices = { error: "Kalshi's Demo site did not answer (Io)" };
      await vi.advanceTimersByTimeAsync(5000);
      expect(tab.querySelector(".note.bad")?.textContent).toBe("Prices not read: Kalshi's Demo site did not answer (Io)");
      expect(text("price")).toBe("$2.00");
      status = 200;
      prices = { site: "live", markets: [{ ...market, price: 9 }], read_at: "2026-11-28T20:00:15Z" };
      view = { ...view, site: "live", markets: [{ ...market, price: 8 }] };
      await vi.advanceTimersByTimeAsync(5000);
      expect(tab.querySelector(".note.bad")).toBeNull();
      expect(text("perps-site")).toBe("Perps · LIVE");
      expect(text("price")).toBe("$8.00");
      expect(reads("/api/kalshi/perps")).toBe(2);
      btn("Refresh", tab).click();
      await vi.advanceTimersByTimeAsync(0);
      btn("Refresh", tab).click();
      await vi.advanceTimersByTimeAsync(0);
      const before = reads("/api/kalshi/perps/prices");
      await vi.advanceTimersByTimeAsync(10000);
      expect(reads("/api/kalshi/perps/prices")).toBe(before + 2);
      btn("PREDICTIONS").click();
      await vi.advanceTimersByTimeAsync(20000);
      expect(reads("/api/kalshi/perps/prices")).toBe(before + 2);
    } finally {
      vi.useRealTimers();
      root.remove();
    }
  });

  it("a failed read leaves every panel in place, and the next Refresh fills them", async () => {
    let fail = true;
    vi.stubGlobal("fetch", async (path: string) => {
      if (path.startsWith("/api/kalshi/prices")) return new Response(JSON.stringify({ quotes: {}, index: {} }), { status: 200 });
      if (fail) return new Response(JSON.stringify({ error: "Kalshi's Demo site did not answer (Io)" }), { status: 502 });
      return new Response(JSON.stringify(VIEW), { status: 200 });
    });
    const root = document.createElement("div");
    await kalshiPage(root);
    expect(root.textContent).toContain("Not read: Kalshi's Demo site did not answer");
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Sell everything")).toBe(true);
    fail = false;
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Refresh") as HTMLButtonElement).click();
    await settle();
    await settle();
    expect(root.textContent).not.toContain("Not read");
    expect(root.textContent).toContain("Fed above 4%");
  });
});
