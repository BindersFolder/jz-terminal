import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  delete (window as any).ipc;
  delete (window as any).PublicKeyCredential;
  document.body.innerHTML = "";
});

const tick = async (n = 6) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};
const buf = (s: string) => new TextEncoder().encode(s).buffer;
const BEGIN = { challenge: "Y2g", rp_id: "terminal.example.ts.net", origin: location.origin, user_id: "dQ", exclude: [], handle: "aA", action: "keys_add", timeout_ms: 60000 };
const KEY = { id: 7, name: "Yubi", kind: "security_key", kind_words: "security key", added: "2026-12-02T15:00:00Z", last_used: null, touch_ok_signin: false, touch_ok_approve: false, signed: true, src: "table signin_keys, row id=7" };

function server() {
  const sent: { path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const body = init.body ? JSON.parse(String(init.body)) : null;
    sent.push({ path, body });
    const answer = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
    if (path === "/api/keys") return answer({ keys: [KEY], max: 10, here: location.origin });
    if (path === "/api/keys/add/begin") return answer(BEGIN);
    if (path === "/api/keys/add/finish") return answer({ saved: true, id: 8, name: "Mac", kind_words: "this device", cred_id: "aWQ" });
    if (path === "/api/login/key/begin") return answer({ challenge: "bG9naW4", rp_id: "terminal.example.ts.net", origin: location.origin, handle: "aA", action: "login", timeout_ms: 60000 });
    if (path === "/api/keys/remove") return answer({ words: "Removed." });
    return answer({ ok: true });
  });
  return sent;
}

const button = (root: ParentNode, words: string) => [...root.querySelectorAll("button")].filter((b) => b.textContent === words).pop() as HTMLButtonElement;
const typeIn = (el: Element | null, v: string) => {
  (el as HTMLInputElement).value = v;
};

async function panel() {
  const { keysPanel } = await import("../src/pages/setup");
  const p = keysPanel();
  document.body.append(p);
  await tick();
  return p;
}

describe("the keys' requests are pinned", () => {
  it("add/begin and a passkey's add/finish", async () => {
    (window as any).PublicKeyCredential = function () {};
    const sent = server();
    vi.stubGlobal("navigator", {
      credentials: {
        create: async () => ({
          id: "aWQ",
          response: { clientDataJSON: buf("cd"), attestationObject: buf("at"), getTransports: () => ["usb"] },
          authenticatorAttachment: "cross-platform",
        }),
      },
    });
    const p = await panel();
    typeIn(p.querySelector('[aria-label="Key name"]'), "Mac");
    typeIn(p.querySelector('[aria-label="Screen password to add a key"]'), "pw-123456789");
    button(p, "Add key").click();
    await tick();
    (p.querySelector("button.primary") as HTMLButtonElement).click();
    await tick();
    expect(sent.find((s) => s.path === "/api/keys/add/begin")?.body).toEqual({ name: "Mac", kind: "passkey", password: "pw-123456789" });
    expect(sent.find((s) => s.path === "/api/keys/add/finish")?.body).toEqual({ client_data: "Y2Q", attestation: "YXQ", transports: ["usb"], attachment: "cross-platform" });
  });

  it("the Mac app's add/finish", async () => {
    const sent = server();
    (window as any).ipc = {
      postMessage: (s: string) => {
        const m = JSON.parse(s);
        const reply = m.jzt === "has" ? { ref: m.ref, has: false } : { ref: m.ref, public_key: "cGs", signature: "c2ln" };
        setTimeout(() => (window as any).__jztReply(reply), 0);
      },
    };
    const p = await panel();
    typeIn(p.querySelector('[aria-label="Key name"]'), "App");
    (p.querySelector('[aria-label="Key kind"]') as HTMLSelectElement).value = "mac_app";
    typeIn(p.querySelector('[aria-label="Screen password to add a key"]'), "pw-123456789");
    button(p, "Add key").click();
    await tick();
    (p.querySelector("button.primary") as HTMLButtonElement).click();
    await tick();
    expect(sent.find((s) => s.path === "/api/keys/add/begin")?.body).toEqual({ name: "App", kind: "mac_app", password: "pw-123456789" });
    expect(sent.find((s) => s.path === "/api/keys/add/finish")?.body).toEqual({ public_key: "cGs", signature: "c2ln", challenge: "Y2g" });
  });

  it("remove and switch", async () => {
    (window as any).PublicKeyCredential = function () {};
    const sent = server();
    const p = await panel();
    button(p, "Remove").click();
    typeIn(p.querySelector('[aria-label="Screen password to remove Yubi"]'), "pw-1");
    button(p, "Remove").click();
    await tick();
    expect(sent.find((s) => s.path === "/api/keys/remove")?.body).toEqual({ id: 7, password: "pw-1" });
    const q = await panel();
    button(q, "Touch alone").click();
    const boxes = q.querySelectorAll('input[type="checkbox"]');
    (boxes[0] as HTMLInputElement).checked = true;
    typeIn(q.querySelector('[aria-label="Screen password to change Yubi"]'), "pw-2");
    button(q, "Save").click();
    await tick();
    expect(sent.find((s) => s.path === "/api/keys/switch")?.body).toEqual({ id: 7, signin: true, approve: false, password: "pw-2" });
  });

  it("the login's key and a re-check's tap", async () => {
    (window as any).PublicKeyCredential = function () {};
    const sent = server();
    vi.stubGlobal("navigator", {
      credentials: {
        get: async () => ({ id: "a2V5", response: { clientDataJSON: buf("cd"), authenticatorData: buf("ad"), signature: buf("sg"), userHandle: null } }),
      },
    });
    const { signInButtons, tapButtons } = await import("../src/keys");
    const out = document.createElement("div");
    const w = signInButtons(location.origin, () => {}, out);
    button(w, "Fingerprint or key").click();
    await tick();
    expect(sent.find((s) => s.path === "/api/login/key/begin")?.body).toEqual({});
    expect(sent.find((s) => s.path === "/api/login/key")?.body).toEqual({ key: { id: "a2V5", client_data: "Y2Q", auth_data: "YWQ", signature: "c2c" } });
    const t = tapButtons("schwab_limits", () => {});
    await tick();
    button(t, "Use fingerprint or key").click();
    await tick();
    expect(sent.find((s) => s.path === "/api/keys/tap")?.body).toEqual({ action: "schwab_limits" });
  });
});

const KEY_TAP = { id: "a2V5", client_data: "Y2Q", auth_data: "YWQ", signature: "c2c" };

function answers(by: Record<string, unknown>) {
  const sent: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    sent.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(by)
      .sort((a, b) => b.length - a.length)
      .find((k) => path === k || path.startsWith(`${k}?`));
    const v: any = key ? (typeof by[key] === "function" ? (by[key] as () => unknown)() : by[key]) : { ok: true };
    return new Response(JSON.stringify(v?.status ? v.body : v), { status: v?.status ?? 200 });
  });
  return sent;
}
const posted = (sent: { method: string; path: string; body: any }[], path: string) => sent.filter((s) => s.path === path && s.method === "POST").map((s) => s.body);
const withTap = () => {
  (window as any).PublicKeyCredential = function () {};
  vi.stubGlobal("navigator", {
    credentials: { get: async () => ({ id: "a2V5", response: { clientDataJSON: buf("cd"), authenticatorData: buf("ad"), signature: buf("sg"), userHandle: null } }) },
  });
};
const TAPS = { "/api/keys": { keys: [KEY], max: 10, here: location.origin }, "/api/keys/tap": { challenge: "dGFw", rp_id: "terminal.example.ts.net", origin: location.origin, handle: "aA", action: "x", timeout_ms: 60000 } };

describe("the other re-checks' requests are pinned", () => {
  it("the password change on Setup", async () => {
    const off = { status: 500, body: { error: "not in this test" } };
    const sent = answers({ ...TAPS, "/api/setup/status": { may_send_secrets: true, news_providers: [], logins: {} }, "/api/setup/claude": off, "/api/setup/pack": off, "/api/setup/schwab": off, "/api/schwab/ticket/trading": off, "/api/setup/password/change": { ok: true } });
    const { setup } = await import("../src/pages/setup");
    const root = document.createElement("div");
    document.body.append(root);
    await setup(root);
    await tick();
    typeIn(root.querySelector('[aria-label="Current password"]'), "old-pw-123456");
    typeIn(root.querySelector('[aria-label="New password"]'), "new-pw-1234567");
    typeIn(root.querySelector('[aria-label="New password again"]'), "new-pw-1234567");
    button(root, "Change the password").click();
    await tick();
    expect(posted(sent, "/api/setup/password/change")).toEqual([{ current: "old-pw-123456", new: "new-pw-1234567" }]);
  });

  it("a live book's money on Limits", async () => {
    withTap();
    const book = { strategy: "bot1", per_order: 7500, per_day: 20000, paper: "auto", live: "alerts", live_money: 0, live_mode: "live" };
    const sent = answers({ ...TAPS, "/api/limits": { mode: "paper", books: [book], exclusions: [], allowances: [], changes: [] }, "/api/limits/live": { saved: true, changed: [] } });
    const { limits } = await import("../src/pages/limits");
    const root = document.createElement("div");
    document.body.append(root);
    await limits(root);
    await tick();
    const m = root.querySelector('[aria-label="bot1 live money"]') as HTMLInputElement;
    m.value = "500";
    m.dispatchEvent(new Event("input"));
    typeIn(root.querySelector('[aria-label="bot1 screen password"]'), "pw-3");
    button(root, "Save live").click();
    await tick();
    button(m.parentElement!, "Use fingerprint or key").click();
    await tick();
    expect(posted(sent, "/api/limits/live")).toEqual([
      { strategy: "bot1", autonomy: "alerts", money: 500, password: "pw-3" },
      { strategy: "bot1", autonomy: "alerts", money: 500, key: KEY_TAP },
    ]);
  });

  it("Schwab limits and SCHWAB TRADING on", async () => {
    withTap();
    const sent = answers({ ...TAPS, "/api/schwab/ticket/limits": { limits: { per_order_cents: 50000, per_day: 10, far_pct: 5 }, today_count: 0, ok: true }, "/api/schwab/ticket/trading": { on: false } });
    const { schwabLimits } = await import("../src/pages/limits");
    const { schwabTradingPanel } = await import("../src/pages/schwabticket");
    const box = schwabLimits();
    document.body.append(box);
    await tick();
    typeIn(box.querySelector('input[type="password"]'), "pw-4");
    button(box, "Save").click();
    await tick();
    button(box, "Use fingerprint or key").click();
    await tick();
    expect(posted(sent, "/api/schwab/ticket/limits")).toEqual([
      { per_order_dollars: 500, per_day: 10, far_pct: 5, password: "pw-4" },
      { per_order_dollars: 500, per_day: 10, far_pct: 5, key: KEY_TAP },
    ]);
    const p = schwabTradingPanel();
    document.body.append(p);
    await tick();
    typeIn(p.querySelector('input[type="password"]'), "pw-5");
    button(p, "Turn on").click();
    await tick();
    button(p, "Use fingerprint or key").click();
    await tick();
    expect(posted(sent, "/api/schwab/ticket/trading")).toEqual([
      { on: true, password: "pw-5" },
      { on: true, key: KEY_TAP },
    ]);
  });

  it("Schwab sign out while SCHWAB TRADING is on", async () => {
    withTap();
    let n = 0;
    const NOT_SET = { state: "signed_in", words: "signed in", client: "saved", callback: "https://127.0.0.1:8770/cb", callbacks: ["https://127.0.0.1:8770/cb"], last: null, may_send_secrets: true, src: "schwab/" };
    const sent = answers({ ...TAPS, "/api/setup/schwab": NOT_SET, "/api/setup/schwab/signout": () => (n++ === 0 ? { password: true, confirm: "Type the screen password." } : { status: 403, body: { error: "wrong password" } }) });
    const { schwabPanel } = await import("../src/pages/schwab");
    const root = schwabPanel();
    document.body.append(root);
    await tick();
    button(root, "Sign out").click();
    await tick();
    typeIn(root.querySelector('[aria-label="Screen password"]'), "pw-6");
    ([...root.querySelectorAll("button.danger")].find((b) => b.textContent === "Sign out") as HTMLButtonElement).click();
    await tick();
    button(root, "Use fingerprint or key").click();
    await tick();
    expect(posted(sent, "/api/setup/schwab/signout")).toEqual([{}, { password: "pw-6" }, { key: KEY_TAP }]);
  });

  it("Kalshi Live on", async () => {
    withTap();
    const VIEW = { set: true, site: "live", live_on: false, balance: "$1", positions: [], orders: [], limits: { per_order_cents: 1000, total_cents: 5000, daily_loss_cents: 2000 }, mine: [], stops: [], read_at: "2026-11-28T20:00:00Z" };
    const sent = answers({ ...TAPS, "/api/kalshi/prices": { quotes: {}, index: {} }, "/api/kalshi": VIEW, "/api/kalshi/live": { saved: true } });
    const { kalshiPage } = await import("../src/kalshi");
    const root = document.createElement("div");
    document.body.append(root);
    await kalshiPage(root);
    await tick();
    typeIn(root.querySelector('input[aria-label="Screen password"]'), "pw-7");
    button(root, "Turn on").click();
    await tick();
    button(root, "Use fingerprint or key").click();
    await tick();
    expect(posted(sent, "/api/kalshi/live")).toEqual([
      { site: "live", on: true, password: "pw-7" },
      { site: "live", on: true, key: KEY_TAP },
    ]);
  });

  it("Disconnect on Setup", async () => {
    withTap();
    let n = 0;
    const sent = answers({ ...TAPS, "/api/setup/disconnect": () => (n++ === 0 ? { confirm: "Disconnect Kalshi Live?", password: true } : { status: 403, body: { error: "wrong password" } }) });
    const { loginBox } = await import("../src/logins");
    const box = loginBox({ name: "kalshi_live", state: "connected", since: "2026-11-30T15:00:00Z", checked: "2026-11-30T15:00:00Z" }, { done: () => {} });
    document.body.append(box);
    button(box, "DISCONNECT").click();
    await tick();
    typeIn(box.querySelector('input[aria-label="Screen password"]'), "pw-8");
    button(box, "Disconnect").click();
    await tick();
    button(box, "Use fingerprint or key").click();
    await tick();
    expect(posted(sent, "/api/setup/disconnect")).toEqual([
      { login: "kalshi_live" },
      { login: "kalshi_live", confirm: true, password: "pw-8" },
      { login: "kalshi_live", confirm: true, key: KEY_TAP },
    ]);
  });

  it("Reconcile on live: Match broker, Buy difference, Set cash and Undo", async () => {
    withTap();
    const LOOK = {
      account: "live", symbol: "GLDM", read_at: "2026-12-01T15:00:00Z", account_holds: 0, own: 0, broker: 0, broker_src: "b", own_src: "o",
      books: [{ strategy: "bot1", shares: 69, avg_price: 71.5, src: "p1" }], books_total: 69, difference: 69, proposal: { bot1: 0 }, blocked: [], last_close: { date: "2026-11-30", close: 70, src: "bars" }, halted: ["bot1"], real_money: true, other_kinds: "",
    };
    const sent = answers({
      ...TAPS,
      "/api/reconcile/look": LOOK,
      "/api/reconcile/order/preview": { preview_id: "p1", side: "BUY", shares: 69, limit: 70.5, words: "BUY 69 GLDM" },
      "/api/reconcile/books": { status: 403, body: { error: "wrong password" } },
      "/api/reconcile/order/send": { status: 403, body: { error: "wrong password" } },
      "/api/reconcile/cash": { status: 403, body: { error: "wrong password" } },
      "/api/reconcile/undo": { status: 403, body: { error: "wrong password" } },
    });
    const { fundPanel, bookTools } = await import("../src/pages/reconcile");
    const f = fundPanel({ account: "live", symbol: "GLDM", text: "GLDM differs", halted: ["bot1"], books: [], src: "t", can_act: true, order_closed: null }, () => {});
    document.body.append(f);
    button(f, "Look").click();
    await tick();
    const both = async (root: ParentNode, label: string, pw: string) => {
      button(root, label).click();
      typeIn(root.querySelector('input[type="password"]'), pw);
      button(root, "Confirm").click();
      await tick();
      button(root, label)?.click();
      await tick();
      button(root, "Use fingerprint or key").click();
      await tick();
      button(root, "Cancel")?.click();
    };
    await both(f, "Match broker", "pw-9");
    const books = { account: "live", symbol: "GLDM", shares: { bot1: 0 }, cash: "none" };
    expect(posted(sent, "/api/reconcile/books")).toEqual([
      { ...books, password: "pw-9" },
      { ...books, key: KEY_TAP },
    ]);
    button(f, "Buy difference").click();
    await tick();
    await both(f, "Send BUY 69", "pw-10");
    const order = { account: "live", symbol: "GLDM", preview_id: "p1", side: "BUY", shares: 69, limit: 70.5 };
    expect(posted(sent, "/api/reconcile/order/send")).toEqual([
      { ...order, password: "pw-10" },
      { ...order, key: KEY_TAP },
    ]);
    const t = bookTools({ mode: "live", strategy: "me", undo: { batch: 3, words: ["me live: no GLDM"], src: "x" } }, () => {});
    document.body.append(t);
    button(t, "Set cash").click();
    typeIn(t.querySelector('[aria-label="Amount"]'), "25");
    await both(t, "Save", "pw-11");
    const cash = { account: "live", strategy: "me", how: "add", amount: 25, reason: "deposit" };
    expect(posted(sent, "/api/reconcile/cash")).toEqual([
      { ...cash, password: "pw-11" },
      { ...cash, key: KEY_TAP },
    ]);
    await both(t, "Undo", "pw-12");
    expect(posted(sent, "/api/reconcile/undo")).toEqual([
      { account: "live", strategy: "me", password: "pw-12" },
      { account: "live", strategy: "me", key: KEY_TAP },
    ]);
  });
});
