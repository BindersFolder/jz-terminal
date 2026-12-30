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
  { code: "BRFG", name: "Briefing.com General Market Columns", kind: "ibkr", on: true, state: "ok", items: 2, src: "x" },
  { code: "BIGDATA", name: "Bigdata.com", kind: "bigdata", on: false, state: "down", detail: "off", items: 0, credits_today: 1.5, credits_month: 20, credits_src: "table vendor_usage", src: "x" },
  { code: "FINNHUB", name: "Finnhub", kind: "finnhub", on: true, state: "down", detail: "Finnhub refused the key (HTTP 401); asked again at 3:10 pm", items: 0, src: "x" },
  { code: "SEC", name: "The SEC's EDGAR filings", kind: "sec", on: false, state: "down", detail: "off", items: 0, src: "x" },
];

const STATUS: any = {
  may_send_secrets: true,
  paper_account: "DU1234520",
  kalshi: { set: false, site: "demo" },
  bigdata_key: "set",
  finnhub_key: "not set",
  sec_email: null,
  news_providers: PROVIDERS,
  logins: {
    telegram: { name: "telegram", title: "Telegram", state: "not_set" },
    bigdata: { name: "bigdata", title: "Bigdata.com", state: "saved", why: "Test has not been run since it was saved" },
    finnhub: { name: "finnhub", title: "Finnhub", state: "not_set" },
    browserbase: { name: "browserbase", title: "Browserbase", state: "not_set" },
    paper_pin: { name: "paper_pin", title: "IBKR paper account pin", state: "not_set" },
  },
};

type Sent = { method: string; path: string; body: any };
function server(status: any = STATUS) {
  const sent: Sent[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const method = init.method ?? "GET";
    const body = init.body ? JSON.parse(String(init.body)) : null;
    sent.push({ method, path, body });
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
    if (path === "/api/setup/status") return ok(status);
    if (path === "/api/keys") return ok({ keys: [], max: 10, here: location.origin });
    if (path === "/api/setup/news") return ok({ saved: true, news_providers: PROVIDERS.map((p) => (p.code === body.code ? { ...p, on: body.on, state: body.on ? "ok" : "down", items: 3 } : p)) });
    if (path === "/api/news/scoreboard") return ok({ sources: [] });
    return new Response(JSON.stringify({ error: "not in this test" }), { status: 500 });
  });
  return sent;
}

async function page(at = "/setup", status: any = STATUS) {
  history.replaceState(null, "", at);
  (window as any).PublicKeyCredential = function () {};
  const sent = server(status);
  const { setup } = await import("../src/pages/setup");
  const root = document.createElement("div");
  document.body.append(root);
  await setup(root);
  await tick();
  return { root, sent };
}

const tab = (root: ParentNode, name: string) => [...root.querySelectorAll('[role="tab"]')].find((t) => t.firstChild?.textContent === name) as HTMLButtonElement;
const paneOf = (root: ParentNode, name: string) => root.querySelector(`#${tab(root, name).getAttribute("aria-controls")}`) as HTMLElement;
const headings = (pane: HTMLElement) => [...pane.querySelectorAll("section.panel > h2")].map((h) => h.firstChild?.textContent);
const shown = (root: ParentNode) => [...root.querySelectorAll('[role="tabpanel"]')].filter((p) => !(p as HTMLElement).hidden);

describe("Setup's four tabs", () => {
  it("each holds its own panels, says what is in it under its name, and shows only its own", async () => {
    const { root } = await page();
    expect([...root.querySelectorAll('[role="tab"]')].map((t) => t.firstChild?.textContent)).toEqual(["Sign-in", "Brokers", "News and data", "Alerts and ASKJ"]);
    expect(headings(paneOf(root, "Sign-in"))).toEqual(["Screen password", "Sign-in keys", "TEXT SIZE", "COLOR TONE", "HOTKEYS & MACRO PAD"]);
    expect(headings(paneOf(root, "Brokers"))).toEqual(["IBKR paper account", "Schwab", "SCHWAB TRADING", "Kalshi", "Alpaca", "Webull", "Moomoo", "Trade key", "Ticket guards", "Usual stop", "Kalshi event cap", "Day-trade screen"]);
    expect(headings(paneOf(root, "News and data"))).toEqual(["News providers", "Scanner", "Bigdata.com", "Finnhub", "WireAlpha press releases", "MarketNewsAPI press releases", "Alpaca news", "SEC filings", "Moomoo news", "Browserbase", "News sources"]);
    expect(paneOf(root, "News and data").lastElementChild?.matches("details.not-used")).toBe(true);
    expect(headings(paneOf(root, "Alerts and ASKJ"))).toEqual(["Telegram", "ASKJ", "ASKJ's data pack"]);
    for (const name of ["Sign-in", "Brokers", "News and data", "Alerts and ASKJ"]) expect(paneOf(root, name).querySelector(".tab-line")).toBeNull();
    expect(shown(root)).toEqual([paneOf(root, "Sign-in")]);
    expect(tab(root, "Sign-in").getAttribute("aria-selected")).toBe("true");
    expect(location.search).toBe("?tab=signin");
  });

  it("a tap shows that tab, names it in the address, remembers it here, and asks nothing", async () => {
    const { root, sent } = await page();
    const before = sent.length;
    tab(root, "News and data").click();
    await tick();
    expect(sent.length).toBe(before);
    expect(shown(root)).toEqual([paneOf(root, "News and data")]);
    expect(tab(root, "News and data").getAttribute("aria-selected")).toBe("true");
    expect(location.pathname + location.search).toBe("/setup?tab=news");
    expect(localStorage.getItem("setup.tab")).toBe("news");
  });

  it("a typed box keeps what is typed across tabs", async () => {
    const { root } = await page();
    const pw = root.querySelector('[aria-label="Current password"]') as HTMLInputElement;
    pw.value = "half typed";
    tab(root, "Brokers").click();
    tab(root, "Sign-in").click();
    expect(pw.isConnected && pw.value).toBe("half typed");
  });

  it("the address's tab opens; an unknown name opens the first; with none, the one last used", async () => {
    let { root } = await page("/setup?tab=alerts");
    expect(shown(root)).toEqual([paneOf(root, "Alerts and ASKJ")]);
    document.body.innerHTML = "";
    vi.resetModules();
    ({ root } = await page("/setup?tab=nonsense"));
    expect(shown(root)).toEqual([paneOf(root, "Sign-in")]);
    expect(location.search).toBe("?tab=signin");
    document.body.innerHTML = "";
    vi.resetModules();
    localStorage.setItem("setup.tab", "brokers");
    ({ root } = await page("/setup"));
    expect(shown(root)).toEqual([paneOf(root, "Brokers")]);
  });

  it("arrow keys move between tabs", async () => {
    const { root } = await page();
    tab(root, "Sign-in").focus();
    tab(root, "Sign-in").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(shown(root)).toEqual([paneOf(root, "Brokers")]);
    expect(document.activeElement).toBe(tab(root, "Brokers"));
  });
});

describe("Setup's marks", () => {
  it("say in words what needs a look, from the status already read, and nothing more is asked", async () => {
    const { root, sent } = await page();
    const gets = sent.filter((s) => s.path === "/api/setup/status").length;
    const dot = tab(root, "News and data").querySelector(".tab-dot") as HTMLElement;
    expect(dot.getAttribute("title")).toBe("Bigdata.com: saved, not tested; Finnhub: on, with no key");
    expect(dot.getAttribute("aria-label")).toBe("needs a look: Bigdata.com: saved, not tested; Finnhub: on, with no key");
    for (const name of ["Sign-in", "Brokers", "Alerts and ASKJ"]) expect(tab(root, name).querySelector(".tab-dot")).toBeNull();
    expect(sent.filter((s) => s.path === "/api/setup/status").length).toBe(gets);
  });

  it("follow a switch's answer and a box drawn again", async () => {
    const { root } = await page();
    (root.querySelector('[aria-label="FINNHUB news"][aria-checked="true"]') as HTMLButtonElement).click();
    await tick();
    expect(tab(root, "News and data").querySelector(".tab-dot")?.getAttribute("title")).toBe("Bigdata.com: saved, not tested");
    window.dispatchEvent(new CustomEvent("station:setup-status", { detail: { ...STATUS, logins: { ...STATUS.logins, bigdata: { name: "bigdata", title: "Bigdata.com", state: "saved", why: "Bigdata.com answered HTTP 401" }, telegram: { name: "telegram", title: "Telegram", state: "saved" } } } }));
    expect(tab(root, "News and data").querySelector(".tab-dot")?.getAttribute("title")).toBe("Bigdata.com: Bigdata.com answered HTTP 401");
    expect(tab(root, "Alerts and ASKJ").querySelector(".tab-dot")?.getAttribute("title")).toBe("Telegram: saved, not tested");
  });

  it("the SEC switched on with no contact email is marked", async () => {
    const { attention } = await import("../src/pages/setuptabs");
    const ps = PROVIDERS.map((p) => (p.code === "SEC" ? { ...p, on: true } : p));
    expect(attention({ ...STATUS, sec_email: null }, ps).news).toContain("The SEC's EDGAR filings: on, with no contact email");
    expect(attention({ ...STATUS, sec_email: "r•••@e•.org" }, ps).news).not.toContain("The SEC's EDGAR filings: on, with no contact email");
  });
});

describe("One card for each outside source", () => {
  const card = (root: ParentNode, source: string) => root.querySelector(`.source-card[data-source="${source}"]`) as HTMLElement;
  const alpacaNews = (root: ParentNode) => root.querySelectorAll('.source-card[data-source="alpaca"]')[1] as HTMLElement;

  it("Alpaca's card says a delete that failed, with its switch off", async () => {
    const failed = "its stored headlines could not be deleted (the disk is full); tried again at the next round";
    const alpaca = { code: "ALPACA", name: "Alpaca news", kind: "alpaca", on: false, state: "down", detail: "off", items: 0, src: "x" };
    const { root } = await page("/setup", { ...STATUS, news_providers: [...PROVIDERS, { ...alpaca, delete_failed: failed }] });
    expect(alpacaNews(root).querySelector(".src-state")?.textContent).toBe(`News off · ${failed}`);
    document.body.innerHTML = "";
    vi.resetModules();
    const again = await page("/setup", { ...STATUS, news_providers: [...PROVIDERS, alpaca] });
    expect(alpacaNews(again.root).querySelector(".src-state")?.textContent).toBe("News off");
  });

  it("Alpaca's Disconnect says at once when deleting its stored headlines failed, without a reload", async () => {
    const failed = "its stored headlines could not be deleted (the disk is full); tried again at the next round";
    const alpaca = { code: "ALPACA", name: "Alpaca news", kind: "alpaca", on: false, state: "down", detail: "off", items: 0, src: "x" };
    let disconnected = false;
    history.replaceState(null, "", "/setup?tab=news");
    (window as any).PublicKeyCredential = function () {};
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      const body = init.body ? JSON.parse(String(init.body)) : null;
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (path === "/api/setup/status") {
        return ok({
          ...STATUS,
          alpaca_key: disconnected ? "not set" : "set",
          alpaca_secret: disconnected ? "not set" : "set",
          news_providers: [...PROVIDERS, disconnected ? { ...alpaca, delete_failed: failed } : alpaca],
          logins: {
            ...STATUS.logins,
            alpaca: disconnected ? { name: "alpaca", title: "Alpaca", state: "not_set" } : { name: "alpaca", title: "Alpaca", state: "saved" },
          },
        });
      }
      if (path === "/api/keys") return ok({ keys: [], max: 10, here: location.origin });
      if (path === "/api/news/scoreboard") return ok({ sources: [] });
      if (path === "/api/setup/disconnect") {
        if (!body?.confirm) return ok({ confirm: "Disconnect Alpaca?", password: false });
        disconnected = true;
        return ok({
          done: true,
          words: `Disconnected. Removed: Alpaca's key, from .env; ${failed}.`,
          delete_failed: failed,
          login: { name: "alpaca", state: "not_set" },
        });
      }
      return new Response(JSON.stringify({ error: "not in this test" }), { status: 500 });
    });
    const { setup } = await import("../src/pages/setup");
    const root = document.createElement("div");
    document.body.append(root);
    await setup(root);
    await tick();
    const c = card(root, "alpaca");
    const n = alpacaNews(root);
    ([...c.querySelectorAll("button")].find((b) => b.textContent === "DISCONNECT") as HTMLButtonElement).click();
    await tick();
    ([...c.querySelectorAll("button")].find((b) => b.textContent === "Disconnect") as HTMLButtonElement).click();
    await tick();
    expect(c.textContent).toContain(`Disconnected. Removed: Alpaca's key, from .env; ${failed}.`);
    expect(n.querySelector(".src-state")?.textContent).toBe(`News off · ${failed}`);
  });

  it("Finnhub's card holds its line, its state, its key box, Test, the shell line and its switch, in that order", async () => {
    const { root } = await page();
    const c = card(root, "finnhub");
    expect(c.querySelector("h2")?.firstChild?.textContent).toBe("Finnhub");
    const at = (el: Element | null) => [...c.querySelectorAll("*")].indexOf(el as Element);
    const line = c.querySelector(".src-line");
    const state = c.querySelector(".src-state");
    const key = c.querySelector('[aria-label="Finnhub API key"]');
    const test = [...c.querySelectorAll("button")].find((b) => b.textContent === "Test")!;
    const shell = [...c.querySelectorAll("p")].find((p) => p.textContent === "CLI: station vendor-key finnhub")!;
    const sw = c.querySelector('[aria-label="FINNHUB news"][aria-checked="true"]');
    expect(line?.textContent).toBe("Company and market news.");
    expect(state?.textContent).toContain("Finnhub refused the key (HTTP 401); asked again at 3:10 pm");
    const order = [line, state, key, test, shell, sw].map(at);
    expect(order.every((n) => n >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
    expect(c.querySelector(".login-state")?.textContent).toBe("NOT SET");
  });

  it("Bigdata.com's, Browserbase's and the SEC's cards hold their own controls, and no panel is named for a source whose controls are elsewhere", async () => {
    const { root } = await page();
    const bd = card(root, "bigdata");
    expect(bd.querySelector('[aria-label="Bigdata.com API key"]')).not.toBeNull();
    expect(bd.querySelector('[aria-label="BIGDATA news"][aria-checked="false"]')).not.toBeNull();
    expect(bd.querySelector(".src-state")?.textContent).toContain("1.5 credits today · 20 this month");
    const bb = card(root, "browserbase");
    expect(bb.querySelector('[aria-label="Browserbase API key"]')).not.toBeNull();
    expect(bb.querySelector('[aria-label="Browserbase project id (optional)"]')).not.toBeNull();
    expect(bb.querySelector(".src-switch")).toBeNull();
    const sec = card(root, "sec");
    expect(sec.querySelector('[aria-label="Contact email for the SEC"]')).not.toBeNull();
    expect(sec.querySelector('[aria-label="SEC news"][aria-checked="false"]')).not.toBeNull();
    expect(sec.textContent).not.toContain("station vendor-key");
    for (const label of ["Bigdata.com API key", "Finnhub API key", "Browserbase API key", "Contact email for the SEC", "BIGDATA news", "FINNHUB news", "SEC news"]) expect(root.querySelectorAll(`[aria-label="${label}"]`)).toHaveLength(1);
    const providers = [...root.querySelectorAll("section.panel")].find((p) => p.querySelector("h2")?.firstChild?.textContent === "News providers")!;
    const table = providers.querySelector("table")!;
    expect(table.textContent).toContain("BRFG");
    expect(table.textContent).not.toMatch(/FINNHUB|BIGDATA|SEC/);
  });

  it("a switch tap is one request, and the card and the table are drawn from its answer", async () => {
    const { root, sent } = await page();
    (root.querySelector('[aria-label="SEC news"][aria-checked="false"]') as HTMLButtonElement).click();
    await tick();
    expect(sent.filter((s) => s.method === "POST")).toEqual([{ method: "POST", path: "/api/setup/news", body: { code: "SEC", on: true } }]);
    const sec = card(root, "sec");
    expect(sec.querySelector('[aria-label="SEC news"][aria-checked="true"]')).not.toBeNull();
    expect(sec.querySelector(".src-state")?.textContent).toContain("3 new headlines on the last read");
    expect(root.querySelectorAll('[aria-label^="SEC "]')).toHaveLength(1);
  });

  it("no status line reads like a task", async () => {
    const { root } = await page();
    const lines = [...root.querySelectorAll(".tab-line, .src-line, .src-state, details.not-used p")].map((el) => el.textContent ?? "");
    lines.push(...[...root.querySelectorAll(".tab-dot")].flatMap((el) => (el.getAttribute("title") ?? "").split("; ")));
    expect(lines.length).toBeGreaterThan(10);
    for (const words of lines) expect(words.replace(/^[^:]*: /, "")).not.toMatch(/^(type|press|switch|set|add|save|test|go|open|pick|choose|turn)\b/i);
  });
});
