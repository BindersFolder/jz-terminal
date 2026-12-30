import { afterEach, describe, expect, it, vi } from "vitest";
const said = vi.hoisted(() => [] as [string, string][]);
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void said.push([key, words]) }));
import { paintOptions } from "../src/optionrows";
import { nyIso, missedBody } from "../src/optionhand";

type Call = { method: string; path: string; body: any };

function answer(by: Record<string, any>): Call[] {
  const calls: Call[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(String(init.body)) : null });
    const v = by[path];
    const got = typeof v === "function" ? v() : v;
    if (got === undefined) return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    return new Response(JSON.stringify(got?.status ? got.body : got), { status: got?.status ?? 200 });
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
};
afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

const BOOK = {
  where: "Interactive Brokers · PAPER · your own book",
  value: 0,
  cost: 0,
  src: "table option_positions",
  positions: [],
  orders: [],
  halts: [{ words: "Options halted: SPY 18 Dec 26 600 CALL: IBKR holds 3, the book 2" }],
};

const offer = (act: string, label: string, args: object, extra: object = {}) => ({
  act,
  label,
  title: label,
  preview: `/api/options/hand/${act}/preview`,
  confirm: `/api/options/hand/${act}/confirm`,
  args,
  ...extra,
});

const HAND = {
  mode: "paper",
  halts: [
    { id: 1, words: "Options halted: SPY 18 Dec 26 600 CALL: IBKR holds 3, the book 2", src: "table option_halts, row id=1", offers: [offer("my-trade", "My trade", { con_id: 7 }), offer("missed-fill", "Missed fill", { order_ref: "meopt-20261202-1-BUY" }, { order: { order_ref: "meopt-20261202-1-BUY", side: "BUY", limit: 3.1, contracts: 2, day: "2026-12-02" } })], instead: null },
    { id: 2, words: "Options halted: contract 9", src: "table option_halts, row id=2", offers: [], instead: "This halt names no contract the book knows: look at IBKR's app and tell the guide what it shows before anything else." },
  ],
  undo: null,
  take_backs: [],
  gone_buys: [{ order_ref: "meopt-20261201-1-BUY", words: "meopt-20261201-1-BUY: BUY TO OPEN 1 SPY · gone at IBKR", src: "s", offers: [], instead: 'This option has expired: "This order did not fill" is not offered for it.' }],
};

const SHOWN = {
  ok: true,
  confirm_id: "c0ffee",
  act: "my-trade",
  mode: "paper",
  live: false,
  need_proof: false,
  proof_action: "reconcile:books:option-c0ffee",
  confirm_path: "/api/options/hand/my-trade/confirm",
  shown: { title: "My trade (option)", lines: ["SPY 18 Dec 26 600 CALL: the difference is your own trade in IBKR's app, outside the book.", "Yours 0 -> 1. The book stays at 2."], counts: { words: "IBKR's paper account holds 3; the book 2; yours 0", src: "IBKR's positions read now" } },
};

const button = (root: HTMLElement, words: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement | undefined;

async function books(by: Record<string, any>) {
  const calls = answer({ "/api/options/book": BOOK, "/api/options/hand": HAND, ...by });
  const host = document.createElement("div");
  document.body.append(host);
  await paintOptions(host, { hand: true });
  return { calls, host };
}

describe("the option halts on Books", () => {
  it("puts each halt's buttons beside it, and words where none fits", async () => {
    const { host } = await books({});
    const halts = host.querySelectorAll(".hand-halt");
    expect(halts.length).toBe(2);
    expect(button(halts[0] as HTMLElement, "My trade")).toBeTruthy();
    expect(button(halts[0] as HTMLElement, "Missed fill")).toBeTruthy();
    expect(halts[1].querySelectorAll("button:not(.num)").length).toBe(0);
    expect(halts[1].textContent).toContain("tell the guide what it shows");
    const gone = host.querySelector(".hand-gone")!;
    expect(gone.querySelectorAll("button:not(.num)").length).toBe(0);
    expect(gone.textContent).toContain("is not offered for it");
    expect(host.textContent!.split("IBKR holds 3, the book 2").length - 1).toBe(1);
  });

  it("keeps the halts in words only elsewhere (no hand read)", async () => {
    const calls = answer({ "/api/options/book": BOOK });
    const host = document.createElement("div");
    await paintOptions(host);
    expect(calls.some((c) => c.path === "/api/options/hand")).toBe(false);
    expect(host.querySelectorAll("button:not(.num)").length).toBe(0);
    expect(host.textContent).toContain("IBKR holds 3, the book 2");
  });

  it("shows the server's confirm, sends only its id, then reads again before saying", async () => {
    const { calls, host } = await books({
      "/api/options/hand/my-trade/preview": SHOWN,
      "/api/options/hand/my-trade/confirm": { ok: true, said: "SPY 18 Dec 26 600 CALL: yours 0 -> 1", mode: "paper" },
    });
    button(host, "My trade")!.click();
    await settle();
    const pv = calls.find((c) => c.path.endsWith("/my-trade/preview"))!;
    expect(pv.body).toEqual({ con_id: 7 });
    const box = host.querySelector(".hand-confirm") as HTMLElement;
    expect(box.textContent).toContain("Yours 0 -> 1");
    expect(box.textContent).toContain("holds 3; the book 2; yours 0");
    expect(box.querySelector('input[type="password"]')).toBeNull();
    const before = calls.length;
    button(box, "Confirm")!.click();
    await settle();
    const sent = calls.find((c) => c.path.endsWith("/my-trade/confirm"))!;
    expect(sent.body).toEqual({ confirm_id: "c0ffee" });
    const after = calls.slice(before).map((c) => c.path);
    expect(after.indexOf("/api/options/book")).toBeGreaterThan(after.indexOf("/api/options/hand/my-trade/confirm"));
    expect(after).toContain("/api/options/hand");
    expect(host.textContent).toContain("yours 0 -> 1");
  });

  it("reads the fills again before saying a refusal", async () => {
    const { calls, host } = await books({
      "/api/options/hand/my-trade/preview": { ok: false, said: "Not now: the bots' morning runs (8:00 to 9:45 am New York). Try again after 9:45; nothing changed." },
    });
    const reads = calls.filter((c) => c.path === "/api/options/book").length;
    button(host, "My trade")!.click();
    await settle();
    expect(calls.filter((c) => c.path === "/api/options/book").length).toBe(reads + 1);
    expect(host.textContent).toContain("Not now");
    expect(host.querySelector(".hand-confirm")).toBeNull();
  });

  it("asks the proof on live and keeps the confirm on a wrong password", async () => {
    let n = 0;
    const { calls, host } = await books({
      "/api/options/hand/my-trade/preview": { ...SHOWN, live: true, mode: "live", need_proof: true },
      "/api/options/hand/my-trade/confirm": () => (n++ === 0 ? { status: 403, body: { error: "Not the password: 4 tries left" } } : { ok: true, said: "done" }),
    });
    button(host, "My trade")!.click();
    await settle();
    const box = host.querySelector(".hand-confirm") as HTMLElement;
    expect(box.textContent).toContain("LIVE");
    const pw = box.querySelector('input[type="password"]') as HTMLInputElement;
    pw.value = "a wrong one";
    button(box, "Confirm")!.click();
    await settle();
    expect(calls.find((c) => c.path.endsWith("/confirm"))!.body).toEqual({ confirm_id: "c0ffee", password: "a wrong one" });
    expect(pw.value).toBe("");
    expect(host.querySelector(".hand-confirm")).toBe(box);
    expect(box.textContent).toContain("4 tries left");
  });

  it("shows both versions side by side", async () => {
    const swap = {
      ...SHOWN,
      act: "swap",
      confirm_path: "/api/options/hand/swap/confirm",
      shown: {
        title: "Swap",
        lines: ["Cash +$5.00."],
        versions: {
          hand: { id: "manual-r-1", contracts: 1, price: 3, commission: 0.65, src: "a" },
          ibkr: { id: "0096.01", contracts: 1, price: 2.95, commission: 0.65, time: "2026-12-02T15:00:00Z", src: "b" },
        },
      },
    };
    const hand = { ...HAND, halts: [{ ...HAND.halts[0], offers: [offer("swap", "Swap", { hand_id: "manual-r-1", exec_id: "0096.01" })] }] };
    const { host } = await books({ "/api/options/hand": hand, "/api/options/hand/swap/preview": swap });
    button(host, "Swap")!.click();
    await settle();
    const t = host.querySelector("table.hand-versions")!;
    expect(t.textContent).toContain("Booked by hand");
    expect(t.textContent).toContain("IBKR's execution");
    expect(t.textContent).toContain("manual-r-1");
    expect(t.textContent).toContain("0096.01");
    expect(t.textContent).toContain("2026-12-02T15:00:00Z");
  });

  it("asks Missed fill's numbers before its Preview", async () => {
    const { calls, host } = await books({ "/api/options/hand/missed-fill/preview": { ...SHOWN, act: "missed-fill" } });
    button(host, "Missed fill")!.click();
    await settle();
    const set = (name: string, v: string) => ((host.querySelector(`[aria-label="${name}"]`) as HTMLInputElement).value = v);
    set("Price", "3.00");
    set("Commission", "0.65");
    set("Time", "10:00");
    button(host, "Preview")!.click();
    await settle();
    expect(calls.find((c) => c.path.endsWith("/missed-fill/preview"))!.body).toEqual({
      order_ref: "meopt-20261202-1-BUY",
      contracts: 2,
      price: 3,
      commission: 0.65,
      filled_at: "2026-12-02T15:00:00Z",
    });
  });

  it("says once when what puts a halt right cannot be read; the halt itself stays", async () => {
    const { host } = await books({ "/api/options/hand": { status: 500, body: { error: "store: busy" } } });
    expect(said).toContainEqual(["options.halt-help", "What puts a halt in options right could not be read: store: busy"]);
    expect(host.textContent).not.toContain("could not be read");
    expect(host.textContent).toContain("IBKR holds 3, the book 2");
  });
});

describe("Missed fill's numbers", () => {
  it("reads New York's time on the order's day", () => {
    expect(nyIso("2026-12-02", "10:00")).toBe("2026-12-02T15:00:00Z");
    expect(nyIso("2026-07-01", "9:31")).toBe("2026-07-01T13:31:00Z");
    expect(nyIso("2026-12-02", "25:00")).toBeNull();
  });

  it("refuses what is not a fill", () => {
    const o = { order_ref: "r", day: "2026-12-02" };
    const f = { contracts: "1", price: "3", commission: "0.65", time: "10:00", exec_id: "" };
    expect(missedBody(o, { ...f, contracts: "1.5" })).toMatch(/whole number/);
    expect(missedBody(o, { ...f, price: "" })).toMatch(/Price/);
    expect(missedBody(o, { ...f, time: "ten" })).toMatch(/Time/);
    expect(missedBody(o, { ...f, exec_id: " 0001.01 " })).toMatchObject({ exec_id: "0001.01" });
  });
});
