import { afterEach, describe, expect, it, vi } from "vitest";
import { parseCommand } from "../src/command";
import { cancelFromCommand } from "../src/cmdcancel";

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const button = (el: Element, words: string) => [...el.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement | undefined;

const ME = { when: "x", book: "me", mode: "paper", order_ref: "me-20261203-SCHB-BUY", order_type: "LMT", side: "BUY", shares: 5, symbol: "SCHB", limit_price: 25.1, state: "working", src: "r" };
const BOT = { ...ME, book: "bot1", order_ref: "bot1-20261203-QQQM-BUY", symbol: "QQQM" };
const SW = { id: 1004455, instruction: "BUY", quantity: 2, symbol: "SCHB", order_type: "LIMIT", price: 25.05, status: "WORKING", cancelable: true };

function server(answers: Record<string, unknown> = {}) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    calls.push(m === "GET" ? `GET ${path}` : `${m} ${path} ${init.body}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path in answers) return ok(answers[path]);
    if (path === "/api/workspace") return ok({ mode: "paper", orders: [ME, BOT], books: [] });
    if (path === "/api/options/book") return ok({ mode: "paper", orders: [] });
    if (/^\/api\/(alpaca|webull)(\/live)?\/ticket$/.test(path)) return ok({ on: false, orders: [] });
    if (path === "/api/kalshi") return ok({ set: false });
    if (path === "/api/accounts") return ok({ accounts: [] });
    if (path === "/api/schwab/ticket") return ok({ pick: true, accounts: [{ key: "acct-a", masked: "…111" }], account: null });
    if (path === "/api/schwab/ticket?account=acct-a") return ok({ account: { key: "acct-a" }, working: [SW] });
    return ok({ error: "no such endpoint" }, 404);
  });
  return calls;
}
const writes = (calls: string[]) => calls.filter((c) => c.startsWith("POST"));

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  localStorage.clear();
});

describe("the command line's cancel", () => {
  it("reads cancel SCHB, an order's reference, a Schwab id and cancel all; cx stays a symbol (CX is a ticker)", () => {
    expect(parseCommand("cancel schb")).toEqual({ kind: "cancel", target: { by: "symbol", symbol: "SCHB" } });
    expect(parseCommand("cancel me-20261203-SCHB-BUY-2")).toEqual({ kind: "cancel", target: { by: "ref", ref: "me-20261203-SCHB-BUY-2" } });
    expect(parseCommand("cancel 1004455")).toEqual({ kind: "cancel", target: { by: "ref", ref: "1004455" } });
    expect(parseCommand("cancel all")).toEqual({ kind: "cancel", target: { by: "all", which: null } });
    expect(parseCommand("cancel all bots")).toEqual({ kind: "cancel", target: { by: "all", which: "bots" } });
    expect(parseCommand("cancel everything")).toEqual({ kind: "cancel", target: { by: "all", which: "everything" } });
    expect(parseCommand("cancel").kind).toBe("problem");
    expect(parseCommand("cx")).toEqual({ kind: "symbol", symbol: "CX" });
  });

  it("cancel SCHB: your order asks Yes, cancel / No in place; one Yes sends the same cancel as the rows; a Schwab order in SCHB asks Schwab on its own Cancel", async () => {
    localStorage.setItem("schwab.account", "acct-a");
    const calls = server({
      "/api/ticket/cancel": { done: "cancelled", words: "Cancelled." },
      "/api/schwab/ticket/cancel": { question: "Cancel order 1004455 (BUY 2 SCHB LIMIT 25.05) at Schwab?", confirm: "tok-1" },
    });
    const host = document.createElement("div");
    document.body.append(host);
    await cancelFromCommand(host, { by: "symbol", symbol: "SCHB" });
    await settle();
    expect(host.textContent).toContain("Cancel BUY 5 SCHB LIMIT 25.10 · DAY · Interactive Brokers · PAPER?");
    expect(writes(calls)).toEqual([]);
    button(host, "Cancel")!.click();
    await settle();
    expect(host.textContent).toContain("Cancel order 1004455 (BUY 2 SCHB LIMIT 25.05) at Schwab?");
    expect(button(host, "Yes, cancel at Schwab (REAL MONEY)")).toBeTruthy();
    expect(writes(calls)).toEqual(['POST /api/schwab/ticket/cancel {"account":"acct-a","order_id":1004455}']);
    expect(host.textContent).not.toContain("QQQM");
    button(host, "Yes, cancel")!.click();
    await settle();
    expect(writes(calls)[1]).toBe('POST /api/ticket/cancel {"account":"paper","order_ref":"me-20261203-SCHB-BUY"}');
    expect(host.textContent).toContain("CANCEL BUY 5 SCHB LIMIT 25.10 · DAY · PAPER · Cancelled.");
    button(host, "No")!.click();
    expect(writes(calls).length).toBe(2);
  });

  it("Schwab's Yes sends its confirm with Schwab's token, and says Schwab's answer", async () => {
    localStorage.setItem("schwab.account", "acct-a");
    const calls = server({
      "/api/schwab/ticket/cancel": { question: "Cancel order 1004455 at Schwab?", confirm: "tok-1" },
      "/api/schwab/ticket/cancel/confirm": { cancelled: { status: "cancelled", order_id: 1004455 } },
    });
    const host = document.createElement("div");
    await cancelFromCommand(host, { by: "all", which: "schwab" });
    expect(writes(calls)).toEqual([]);
    button(host, "Cancel")!.click();
    await settle();
    button(host, "Yes, cancel at Schwab (REAL MONEY)")!.click();
    await settle();
    expect(writes(calls)).toEqual([
      'POST /api/schwab/ticket/cancel {"account":"acct-a","order_id":1004455}',
      'POST /api/schwab/ticket/cancel/confirm {"account":"acct-a","order_id":1004455,"confirm":"tok-1"}',
    ]);
    expect(host.textContent).toContain("Cancelled order 1004455: read back CANCELED.");
  });

  it("no match is said in plain words; a bot's order is named, never cancelled; cancel all asks which", async () => {
    const calls = server();
    const host = document.createElement("div");
    await cancelFromCommand(host, { by: "symbol", symbol: "GLDM" });
    expect(host.textContent).toContain("No working order of yours for GLDM.");
    await cancelFromCommand(host, { by: "all", which: "bots" });
    expect(host.textContent).toContain("bot1's BUY 5 QQQM (PAPER) is a bot's order: a bot's order is not cancelled from the terminal.");
    expect(button(host, "Cancel")).toBeUndefined();
    await cancelFromCommand(host, { by: "all", which: null });
    for (const w of ["Mine", "Bots", "Schwab", "Everything"]) expect(button(host, w)).toBeTruthy();
    expect(writes(calls)).toEqual([]);
  });

  it("the latest command wins: an older, slower read never replaces a newer one; Close drops a pending read", async () => {
    const held: Array<() => void> = [];
    const GLDM = { ...ME, order_ref: "me-20261203-GLDM-BUY", symbol: "GLDM" };
    vi.stubGlobal("fetch", async (path: string) => {
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (path === "/api/workspace") {
        await new Promise<void>((r) => held.push(r));
        return ok({ mode: "paper", orders: [ME, GLDM], books: [] });
      }
      if (path === "/api/options/book") return ok({ mode: "paper", orders: [] });
      return ok({ account: { key: "acct-a" }, working: [] });
    });
    const host = document.createElement("div");
    document.body.append(host);
    const first = cancelFromCommand(host, { by: "symbol", symbol: "SCHB" });
    const second = cancelFromCommand(host, { by: "symbol", symbol: "GLDM" });
    await settle();
    expect(held.length).toBe(2);
    held[1]();
    await second;
    expect(host.textContent).toContain("Cancel BUY 5 GLDM LIMIT 25.10");
    held[0]();
    await first;
    expect(host.textContent).toContain("Cancel BUY 5 GLDM LIMIT 25.10");
    expect(host.textContent).not.toContain("SCHB LIMIT");
    const third = cancelFromCommand(host, { by: "symbol", symbol: "SCHB" });
    await settle();
    expect(host.textContent).toContain("Finding your working orders");
    (host.querySelector('button[aria-label="Close"]') as HTMLButtonElement).click();
    held[2]();
    await third;
    expect(host.textContent).toBe("");
  });

  it("a Schwab that cannot be read is said for cancel SYMBOL and cancel <Schwab id>, never as no working order", async () => {
    const cases: Array<[unknown, string]> = [
      [{ error: "Schwab did not answer" }, "Schwab's orders could not be read"],
      [{ pick: true, accounts: [] }, "Schwab listed no account, so no Schwab order was read"],
      [{ account: { key: "acct-a" }, problem: "Schwab's sign-in has ended" }, "Schwab's orders could not be read: Schwab's sign-in has ended"],
    ];
    for (const [answer, words] of cases) {
      vi.stubGlobal("fetch", async (path: string) => {
        const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
        if (path === "/api/workspace") return ok({ mode: "paper", orders: [BOT], books: [] });
        if (path === "/api/options/book") return ok({ mode: "paper", orders: [] });
        return ok(answer, (answer as any).error ? 502 : 200);
      });
      for (const target of [{ by: "symbol", symbol: "VTI" }, { by: "ref", ref: "1004455" }] as const) {
        const host = document.createElement("div");
        await cancelFromCommand(host, target);
        expect(host.textContent).toContain(words);
        expect(host.textContent).not.toContain("No working order");
      }
    }
  });
});
