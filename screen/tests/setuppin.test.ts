import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  delete (window as any).PublicKeyCredential;
  document.body.innerHTML = "";
  localStorage.clear();
  history.replaceState(null, "", "/");
});

const tick = async (n = 8) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

const PROVIDERS = [
  { code: "BRFG", name: "Briefing.com General Market Columns", kind: "ibkr", on: true, state: "ok", items: 2, src: "no row code=BRFG in table news_switches" },
  { code: "BIGDATA", name: "Bigdata.com", kind: "bigdata", on: false, state: "down", detail: "switched off on Setup; not read", items: 0, credits_today: 1.5, credits_month: 20, query_units_month: 0, credits_src: "table vendor_usage", src: "no row code=BIGDATA in table news_switches: off until switched on" },
  { code: "FINNHUB", name: "Finnhub", kind: "finnhub", on: true, state: "down", detail: "Finnhub refused the key (HTTP 401); asked again at 3:10 pm", items: 0, src: "table news_switches, row code=FINNHUB" },
  { code: "SEC", name: "The SEC's EDGAR filings", kind: "sec", on: false, state: "down", detail: "off", items: 0, src: "no row code=SEC in table news_switches: off until switched on" },
];

const STATUS = {
  may_send_secrets: true,
  telegram_bot_token: "not set",
  telegram_chat_id: "not set",
  telegram_usable: false,
  paper_account: "DU1234520",
  paper_account_src: "the Gateway's account list",
  kalshi: { set: true, site: "demo", demo_set: true, live_set: true },
  bigdata_key: "set",
  browserbase_key: "not set",
  browserbase_project: "not set",
  finnhub_key: "not set",
  sec_email: "r•••@e•.org",
  news_providers: PROVIDERS,
  logins: {
    telegram: { name: "telegram", state: "not_set" },
    bigdata: { name: "bigdata", state: "saved", why: "Test has not been run since it was saved" },
    finnhub: { name: "finnhub", state: "not_set" },
    browserbase: { name: "browserbase", state: "not_set" },
    kalshi_demo: { name: "kalshi_demo", state: "not_set" },
    kalshi_live: { name: "kalshi_live", state: "not_set" },
    schwab: { name: "schwab", state: "not_set" },
    paper_pin: { name: "paper_pin", state: "not_set" },
  },
};

const CLAUDE = {
  models: ["model-a", "model-b"],
  efforts: ["low", "high"],
  settings: { quick_model: "model-a", quick_effort: "low", deep_model: "model-b", deep_effort: "high", daily_budget: 5, daily_limit: 10, monthly_credit: 100, research_limit: 0, pack_tokens: 60000, web_on: true, web_allowed: [], web_blocked: [] },
  cap_max: 100,
  spent_today: 1,
  month_spent: 2,
  web_uses: 5,
  src: { daily_budget: "table claude_settings" },
};

const PACK = { built_at: "2026-12-02T10:00:00Z", tokens: 1000, size: 60000, src: "table pack", why: "evening run", holds: "books,orders", left_out: "" };

type Sent = { method: string; path: string; body: any };
function server(more: Record<string, (body: any) => unknown> = {}) {
  const sent: Sent[] = [];
  const routes: Record<string, (body: any) => unknown> = {
    "/api/setup/status": () => STATUS,
    "/api/keys": () => ({ keys: [], max: 10, here: location.origin }),
    "/api/setup/claude": (b) => (b ? { saved: true, changed: true } : CLAUDE),
    "/api/setup/ticket-guards": (b) =>
      b
        ? { saved: true, ...b }
        : { stop_required: true, no_avg_down: true, default_risk_dollars: null, default_stop_offset: "0.20", src: "table ticket_guards, row id=1" },
    "/api/setup/ticket-guards/morning-check": () => ({ morning_check_day: "2026-12-04" }),
    "/api/setup/pack/rebuild": () => ({ built: true }),
    "/api/setup/pack": () => PACK,
    "/api/news/scoreboard": () => ({ sources: [] }),
    "/api/setup/schwab": () => ({ status: 500, body: { error: "not in this test" } }),
    "/api/schwab/ticket/trading": () => ({ status: 500, body: { error: "not in this test" } }),
    "/api/setup/news": (b) => ({ saved: true, news_providers: PROVIDERS.map((p) => (p.code === b.code ? { ...p, on: b.on } : p)) }),
    "/api/setup/telegram/test": () => ({ sent: true, detail: "Sent." }),
    "/api/setup/telegram": () => ({ saved: true }),
    "/api/setup/vendor/test": () => ({ ok: true, detail: "It works." }),
    "/api/setup/vendor": () => ({ saved: true }),
    "/api/setup/sec-email/remove": () => ({ saved: true }),
    "/api/setup/sec-email": () => ({ saved: true, sec_email: "n•••@e•.org" }),
    "/api/setup/kalshi/test": () => ({ ok: true, detail: "Kalshi answered." }),
    "/api/setup/kalshi/site": (b) => ({ kalshi: { ...STATUS.kalshi, site: b.site } }),
    "/api/setup/kalshi/event-cap": (b) =>
      b ? { saved: true, ...b } : { site: "demo", on: false, max_cents: 5000, src: "defaults" },
    "/api/setup/kalshi": (b) => ({ kalshi: { ...STATUS.kalshi, [`${b.site}_set`]: true } }),
    "/api/setup/paper-account/pin": (b) => (b.confirm ? { saved: true } : { confirm: "Pin DU…520?" }),
    "/api/setup/disconnect": (b) => (b.confirm ? { done: true } : { confirm: "Disconnect Bigdata.com?", password: false }),
    "/api/setup/password/change": () => ({ ok: true }),
    ...more,
  };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    sent.push({ method, path, body });
    const key = Object.keys(routes)
      .filter((k) => path === k || path.startsWith(`${k}?`))
      .sort((a, b) => b.length - a.length)[0];
    const v: any = key ? routes[key](body) : { status: 404, body: { error: "no such endpoint" } };
    if (v && typeof v === "object" && "status" in v && "body" in v) return new Response(JSON.stringify(v.body), { status: v.status });
    return new Response(JSON.stringify(v), { status: 200 });
  });
  return sent;
}

async function page() {
  (window as any).PublicKeyCredential = function () {};
  const sent = server();
  const { setup } = await import("../src/pages/setup");
  const root = document.createElement("div");
  document.body.append(root);
  await setup(root);
  await tick();
  return { root, sent };
}

const posts = (sent: Sent[]) => sent.filter((s) => s.method === "POST").map(({ path, body }) => ({ path, body }));
const lastPost = (sent: Sent[]) => posts(sent).pop();
const byLabel = (root: ParentNode, label: string) => root.querySelector(`[aria-label="${label}"]`) as HTMLInputElement;
const buttonIn = (el: Element, words: string) => [...el.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
const boxOf = (el: Element) => el.closest(".login-box") as HTMLElement;
const submit = async (el: Element) => {
  (el.closest("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
  await tick();
};
const press = async (b: HTMLButtonElement) => {
  b.click();
  await tick();
};

describe("Setup's reads when the page opens", () => {
  it("are these, each the number of times it was", async () => {
    const { sent } = await page();
    const gets = sent.filter((s) => s.method === "GET").map((s) => s.path).sort();
    expect(gets).toEqual(["/api/accounts", "/api/alpaca/live/exits", "/api/alpaca/live/trading", "/api/alpaca/trading", "/api/crypto/trading", "/api/crypto/trading", "/api/keys", "/api/keys", "/api/moomoo/live/trading", "/api/moomoo/status", "/api/moomoo/trade-key", "/api/news/scoreboard", "/api/scanner", "/api/schwab/ticket/trading", "/api/setup/claude", "/api/setup/daytrade", "/api/setup/exit-preset", "/api/setup/kalshi/event-cap?site=demo", "/api/setup/pack", "/api/setup/schwab", "/api/setup/status", "/api/setup/ticket-guards", "/api/webull/live/exits", "/api/webull/live/trading", "/api/webull/trading"]);
    expect(posts(sent)).toEqual([]);
  });
});

describe("Setup's requests, one per control", () => {
  it("Telegram: Save to .env and Test message", async () => {
    const { root, sent } = await page();
    byLabel(root, "Bot token").value = "123:made-up";
    byLabel(root, "Chat id").value = "55";
    await submit(byLabel(root, "Bot token"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/telegram", body: { token: "123:made-up", chat_id: "55" } });
    await press(buttonIn(boxOf(byLabel(root, "Bot token")), "Test message"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/telegram/test", body: {} });
  });

  it("Ticket guards: toggles and defaults save to /api/setup/ticket-guards", async () => {
    const { root, sent } = await page();
    byLabel(root, "Default risk in dollars").value = "75";
    byLabel(root, "Default stop offset in dollars").value = "0.25";
    byLabel(root, "Daily loss, in dollars or percent").value = "300";
    await press(byLabel(root, "Daily loss lockout") as unknown as HTMLButtonElement);
    await press(byLabel(root, "Stop required on BUY") as unknown as HTMLButtonElement);
    await submit(byLabel(root, "Default risk in dollars"));
    expect(lastPost(sent)).toEqual({
      path: "/api/setup/ticket-guards",
      body: {
        stop_required: false,
        no_avg_down: true,
        default_risk_dollars: "75",
        default_stop_offset: "0.25",
        daily_loss_on: true,
        daily_loss_dollars: "300",
        max_trades_on: false,
        max_trades_per_day: null,
        cooldown_on: false,
        cooldown_minutes: null,
        fat_finger_on: false,
        fat_finger_pct: null,
        fat_finger_dollars: null,
        stale_quote_on: false,
        stale_quote_seconds: null,
        giveback_on: false,
        giveback_pct: "50",
        giveback_min_peak: "100",
        strikes_on: false,
        strikes: 3,
        morning_check_on: false,
        trading_hours_on: false,
        no_buys_before: "09:45",
        no_buys_after: "15:30",
      },
    });
    await press(buttonIn(root, "Morning check done"));
    expect(lastPost(sent)).toEqual({
      path: "/api/setup/ticket-guards/morning-check",
      body: {},
    });
    expect(root.textContent).toContain("Morning check done for 2026-12-04.");
  });

  it("the screen password's change", async () => {
    const { root, sent } = await page();
    byLabel(root, "Current password").value = "old-pw-123456";
    byLabel(root, "New password").value = "new-pw-1234567";
    byLabel(root, "New password again").value = "new-pw-1234567";
    await submit(byLabel(root, "Current password"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/password/change", body: { current: "old-pw-123456", new: "new-pw-1234567" } });
  });

  it("ASKJ's Save and the pack's Rebuild", async () => {
    const { root, sent } = await page();
    await submit(root.querySelector('select[name="quick_model"]')!);
    expect(lastPost(sent)).toEqual({
      path: "/api/setup/claude",
      body: { quick_model: "model-a", quick_effort: "low", deep_model: "model-b", deep_effort: "high", daily_budget: 5, daily_limit: 10, monthly_credit: 100, pack_tokens: 60000, research_limit: 0, keep_warm_minutes: 30, web_on: true, web_allowed: "", web_blocked: "" },
    });
    await press([...root.querySelectorAll("button")].find((b) => b.textContent === "Rebuild") as HTMLButtonElement);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/pack/rebuild", body: {} });
  });

  it("each news switch posts only its own code, the outside sources' too", async () => {
    const { root, sent } = await page();
    await press(byLabel(root, "BRFG news") as unknown as HTMLButtonElement);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/news", body: { code: "BRFG", on: false } });
    await press(byLabel(root, "FINNHUB news") as unknown as HTMLButtonElement);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/news", body: { code: "FINNHUB", on: false } });
    await press(byLabel(root, "SEC news") as unknown as HTMLButtonElement);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/news", body: { code: "SEC", on: true } });
    await press(byLabel(root, "BIGDATA news") as unknown as HTMLButtonElement);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/news", body: { code: "BIGDATA", on: true } });
    expect(posts(sent)).toHaveLength(4);
  });

  it("Bigdata.com, Browserbase and Finnhub: each Save and each Test", async () => {
    const { root, sent } = await page();
    byLabel(root, "Bigdata.com API key").value = "made-up-bigdata-0001";
    await submit(byLabel(root, "Bigdata.com API key"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "bigdata", key: "made-up-bigdata-0001" } });
    byLabel(root, "Browserbase API key").value = "made-up-bb-0001";
    await submit(byLabel(root, "Browserbase API key"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "browserbase", key: "made-up-bb-0001" } });
    byLabel(root, "Browserbase API key").value = "made-up-bb-0002";
    byLabel(root, "Browserbase project id (optional)").value = "proj-0001";
    await submit(byLabel(root, "Browserbase API key"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "browserbase", key: "made-up-bb-0002", project: "proj-0001" } });
    byLabel(root, "Finnhub API key").value = "made-up-finnhub-0001";
    await submit(byLabel(root, "Finnhub API key"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "finnhub", key: "made-up-finnhub-0001" } });
    for (const [label, vendor] of [["Bigdata.com API key", "bigdata"], ["Browserbase API key", "browserbase"], ["Finnhub API key", "finnhub"]]) {
      await press(buttonIn(boxOf(byLabel(root, label)), "Test"));
      expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor/test", body: { vendor } });
    }
  });

  it("WireAlpha: Save sends its key alone and empties the box; Test sends its name", async () => {
    const { root, sent } = await page();
    byLabel(root, "WireAlpha API key").value = "made-up-wirealpha-0001";
    await submit(byLabel(root, "WireAlpha API key"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "wirealpha", key: "made-up-wirealpha-0001" } });
    expect(byLabel(root, "WireAlpha API key").value).toBe("");
    await press(buttonIn(boxOf(byLabel(root, "WireAlpha API key")), "Test"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor/test", body: { vendor: "wirealpha" } });
    expect(root.textContent).not.toContain("made-up-wirealpha");
  });

  it("MarketNewsAPI: Save sends its key alone and empties the box; Test sends its name", async () => {
    const { root, sent } = await page();
    byLabel(root, "MarketNewsAPI key").value = "made-up-marketnews-0001";
    await submit(byLabel(root, "MarketNewsAPI key"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "marketnews", key: "made-up-marketnews-0001" } });
    expect(byLabel(root, "MarketNewsAPI key").value).toBe("");
    await press(buttonIn(boxOf(byLabel(root, "MarketNewsAPI key")), "Test"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor/test", body: { vendor: "marketnews" } });
    expect(root.textContent).not.toContain("made-up-marketnews");
  });

  it("Alpaca: Save sends the Key ID and the Secret together and empties both; Test sends its name, then reads the paper account", async () => {
    const { root, sent } = await page();
    byLabel(root, "Alpaca Key ID").value = "PKMADEUP0001";
    byLabel(root, "Alpaca Secret").value = "made-up-alpaca-secret-0001";
    await submit(byLabel(root, "Alpaca Key ID"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "alpaca", key: "PKMADEUP0001", secret: "made-up-alpaca-secret-0001" } });
    expect(byLabel(root, "Alpaca Key ID").value).toBe("");
    expect(byLabel(root, "Alpaca Secret").value).toBe("");
    await press(buttonIn(boxOf(byLabel(root, "Alpaca Key ID")), "Test"));
    expect(posts(sent).slice(-2)).toEqual([
      { path: "/api/setup/vendor/test", body: { vendor: "alpaca" } },
      { path: "/api/alpaca/test", body: {} },
    ]);
    expect(root.textContent).not.toContain("made-up-alpaca");
    expect(root.textContent).toContain("Use your PAPER key. Never a live key here.");
  });

  it("Webull: Save sends the App Key and App Secret together and empties both; Test reads the sandbox account list", async () => {
    const { root, sent } = await page();
    byLabel(root, "Webull App Key").value = "WBMADEUPAPPKEY01";
    byLabel(root, "Webull App Secret").value = "made-up-webull-secret-0001";
    await submit(byLabel(root, "Webull App Key"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/vendor", body: { vendor: "webull", key: "WBMADEUPAPPKEY01", secret: "made-up-webull-secret-0001" } });
    expect(byLabel(root, "Webull App Key").value).toBe("");
    expect(byLabel(root, "Webull App Secret").value).toBe("");
    await press(buttonIn(boxOf(byLabel(root, "Webull App Key")), "Test"));
    expect(lastPost(sent)).toEqual({ path: "/api/webull/test", body: {} });
    expect(root.textContent).not.toContain("made-up-webull");
    expect(root.textContent).toContain("Use your SANDBOX App Key and App Secret. Never a live key here.");
  });

  it("a saved key's DISCONNECT asks first, then sends the confirm", async () => {
    const { root, sent } = await page();
    const box = boxOf(byLabel(root, "Bigdata.com API key"));
    await press(buttonIn(box, "DISCONNECT"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/disconnect", body: { login: "bigdata" } });
    await press(buttonIn(box, "Disconnect"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/disconnect", body: { login: "bigdata", confirm: true } });
  });

  it("the SEC contact email: Save and Remove", async () => {
    const { root, sent } = await page();
    byLabel(root, "Contact email for the SEC").value = "reader@example.org";
    await submit(byLabel(root, "Contact email for the SEC"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/sec-email", body: { email: "reader@example.org" } });
    await press(buttonIn(byLabel(root, "Contact email for the SEC").closest("form")!, "Remove"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/sec-email/remove", body: {} });
  });

  it("the IBKR paper account: Pin, then Confirm; Test only reads", async () => {
    const { root, sent } = await page();
    const pin = [...root.querySelectorAll("button")].find((b) => b.textContent === "Pin") as HTMLButtonElement;
    await press(pin);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/paper-account/pin", body: { account: "DU1234520" } });
    await press([...root.querySelectorAll("button")].find((b) => b.textContent === "Confirm") as HTMLButtonElement);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/paper-account/pin", body: { account: "DU1234520", confirm: true } });
    const n = posts(sent).length;
    await press(buttonIn(boxOf(pin), "Test"));
    expect(posts(sent)).toHaveLength(n);
  });

  it("Kalshi event cap: Demo and Live settings save to their own endpoint", async () => {
    const { root, sent } = await page();
    const site = byLabel(root, "Kalshi event cap site") as unknown as HTMLSelectElement;
    site.value = "live";
    site.dispatchEvent(new Event("change"));
    await tick();
    byLabel(root, "Max dollars per Kalshi event").value = "75";
    await press(byLabel(root, "Kalshi event cap") as unknown as HTMLButtonElement);
    await submit(byLabel(root, "Max dollars per Kalshi event"));
    expect(lastPost(sent)).toEqual({
      path: "/api/setup/kalshi/event-cap",
      body: { site: "live", on: true, max: 75 },
    });
  });

  it("Kalshi: each site's Save key, Test on the site in use, and Use Live", async () => {
    const { root, sent } = await page();
    byLabel(root, "Demo key ID").value = "made-up-demo-id";
    byLabel(root, "Demo private key").value = "-----BEGIN PRIVATE KEY-----made-up";
    await submit(byLabel(root, "Demo key ID"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/kalshi", body: { site: "demo", key_id: "made-up-demo-id", private_key: "-----BEGIN PRIVATE KEY-----made-up" } });
    expect(byLabel(root, "Demo key ID").value).toBe("");
    byLabel(root, "Live key ID").value = "made-up-live-id";
    byLabel(root, "Live private key").value = "-----BEGIN PRIVATE KEY-----made-up-2";
    await submit(byLabel(root, "Live key ID"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/kalshi", body: { site: "live", key_id: "made-up-live-id", private_key: "-----BEGIN PRIVATE KEY-----made-up-2" } });
    await press(buttonIn(boxOf(byLabel(root, "Demo key ID")), "Test"));
    expect(lastPost(sent)).toEqual({ path: "/api/setup/kalshi/test", body: {} });
    expect(boxOf(byLabel(root, "Live key ID")).textContent).toContain("Test reads the site in use: Use Live first");
    await press([...root.querySelectorAll("button")].find((b) => b.textContent === "Use Live") as HTMLButtonElement);
    expect(lastPost(sent)).toEqual({ path: "/api/setup/kalshi/site", body: { site: "live" } });
  });
});

describe("Setup's controls are all on the page", () => {
  it("each the number of times it was", async () => {
    const { root } = await page();
    const panels = [...root.querySelectorAll("section.panel")] as HTMLElement[];
    const schwab = panels.filter((p) => /^schwab/i.test(p.querySelector("h2")?.textContent ?? ""));
    expect(schwab).toHaveLength(2);
    const ours = panels.filter((p) => !schwab.includes(p));
    const count = (xs: string[]) => xs.reduce<Record<string, number>>((m, x) => ((m[x] = (m[x] ?? 0) + 1), m), {});
    const inputs = ours.flatMap((p) => [...p.querySelectorAll("input:not([hidden]), select, textarea")].map((i) => i.getAttribute("aria-label") ?? `name=${i.getAttribute("name")}`));
    expect(count(inputs)).toEqual(
      count([
        "Bot token",
        "Chat id",
        "Current password",
        "New password",
        "New password again",
        "Key name",
        "Key kind",
        "Screen password to add a key",
        "QUICK model ",
        "QUICK effort ",
        "DEEP model ",
        "DEEP effort ",
        "Daily budget in dollars",
        "Daily limit in dollars",
        "Monthly credit in dollars",
        "Standard research runs a day, 0 for no limit",
        "Data pack size in tokens",
        "Keep context ready, minutes, 0 for off",
        "name=web_on",
        "Sites: any, only or never",
        "Sites",
        "Contact email for the SEC",
        "Bigdata.com API key",
        "Browserbase API key",
        "Browserbase project id (optional)",
        "Finnhub API key",
        "WireAlpha API key",
        "MarketNewsAPI key",
        "Alpaca Key ID",
        "Alpaca Secret",
        "Webull App Key",
        "Webull App Secret",
        "Demo key ID",
        "Demo private key",
        "Demo private key file",
        "Live key ID",
        "Live private key",
        "Live private key file",
        "Kalshi event cap site",
        "Max dollars per Kalshi event",
        "Default risk in dollars",
        "Default stop offset in dollars",
        "Daily loss, in dollars or percent",
        "Max trades per day",
        "Cooldown minutes",
        "Fat-finger percent",
        "Fat-finger dollars",
        "Stale quote seconds",
        "Giveback percent",
        "Giveback minimum peak dollars",
        "Consecutive losing trades",
        "No buys before New York time",
        "No buys after New York time",
      ]),
    );
    const buttons = ours.flatMap((p) => [...p.querySelectorAll("button:not(.hint-btn):not(.sourced)")].map((b) => b.textContent ?? ""));
    expect(count(buttons)).toEqual(
      count([
        "Request access",
        "Save to .env",
        "Test message",
        "Change the password",
        "Add key",
        "S",
        "M",
        "L",
        "Black",
        "Blue",
        "Gray",
        "Forest",
        "Open Hotkeys & Macro Pad Settings",
        "Save",
        "Rebuild",
        "ON",
        "ON",
        "ON",
        "ON",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "OFF",
        "Morning check done",
        "Save",
        "Remove",
        "Save to .env",
        "Test",
        "DISCONNECT",
        "Save to .env",
        "Test",
        "Save to .env",
        "Test",
        "Use Live",
        "Save key",
        "Test",
        "Save key",
        "Pin",
        "Test",
        "Save to .env",
        "Test",
        "Save to .env",
        "Test",
        "Save to .env",
        "Test",
        "Save to .env",
        "Test",
        "Test",
        "Test",
        "OFF",
        "Save",
        "Save",
        "Try again",
        "Try again",
      ]),
    );
    expect(ours.flatMap((p) => [...p.querySelectorAll(".login-box")])).toHaveLength(11);
  });
});
