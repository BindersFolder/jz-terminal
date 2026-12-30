import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  delete (window as any).PublicKeyCredential;
  document.body.innerHTML = "";
  localStorage.clear();
  history.replaceState(null, "", "/");
});

const tick = async (n = 10) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

const STATUS: any = {
  may_send_secrets: true,
  paper_account: "DU1234520",
  kalshi: { set: true, site: "demo" },
  news_providers: [],
  logins: {
    schwab: { name: "schwab", title: "Schwab", state: "connected" },
    kalshi_demo: { name: "kalshi_demo", title: "Kalshi demo", state: "saved", why: "Kalshi refused the key (HTTP 401)" },
    alpaca: { name: "alpaca", title: "Alpaca", state: "saved", why: "Test has not been run since it was saved" },
    webull: { name: "webull", title: "Webull", state: "not_set" },
  },
};

async function page(at = "/setup?tab=brokers") {
  history.replaceState(null, "", at);
  (window as any).PublicKeyCredential = function () {};
  vi.stubGlobal("fetch", async (path: string) => {
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
    if (path === "/api/setup/status") return ok(STATUS);
    if (path === "/api/keys") return ok({ keys: [], max: 10, here: location.origin });
    if (path === "/api/alpaca/trading" || path === "/api/webull/trading") return ok({ on: false });
    return new Response(JSON.stringify({ error: "not in this test" }), { status: 500 });
  });
  const { setup } = await import("../src/pages/setup");
  const root = document.createElement("div");
  document.body.append(root);
  await setup(root);
  await tick();
  return root;
}

const group = (root: ParentNode, tab: string) => root.querySelector(`#setup-pane-${tab} .pick-group`) as HTMLElement;
const visibleBodies = (g: HTMLElement) => [...g.querySelectorAll(".pick-body")].filter((b) => !(b as HTMLElement).hidden).map((b) => (b as HTMLElement).dataset.pickBody);
const chip = (g: HTMLElement, id: string) => g.querySelector(`[data-pick="${id}"]`) as HTMLButtonElement;

describe("Brokers shows one broker at a time", () => {
  it("a strip names each broker with its state, and only the picked one's panels show", async () => {
    const root = await page();
    const g = group(root, "brokers");
    expect([...g.querySelectorAll(".pick")].map((b) => b.textContent)).toEqual(["●IBKRconnected", "●SCHWABconnected", "●KALSHIerror", "●ALPACAnot tested", "●WEBULLoff", "●MOOMOOdata"]);
    expect(visibleBodies(g)).toEqual(["ibkr"]);
    expect(chip(g, "kalshi").title).toBe("Kalshi refused the key (HTTP 401)");
    chip(g, "webull").click();
    expect(visibleBodies(g)).toEqual(["webull"]);
    expect(chip(g, "webull").getAttribute("aria-pressed")).toBe("true");
    expect(chip(g, "ibkr").getAttribute("aria-pressed")).toBe("false");
  });

  it("the choice is remembered on this device", async () => {
    let root = await page();
    chip(group(root, "brokers"), "alpaca").click();
    expect(localStorage.getItem("setup.pick.brokers")).toBe("alpaca");
    document.body.innerHTML = "";
    vi.resetModules();
    root = await page();
    expect(visibleBodies(group(root, "brokers"))).toEqual(["alpaca"]);
  });

  it("Alpaca's key, Test and paper trading and Webull's sit here; Alpaca's news stays on News and data", async () => {
    const root = await page();
    const g = group(root, "brokers");
    const alpaca = g.querySelector('[data-pick-body="alpaca"]')!;
    expect(alpaca.querySelector("h2")?.firstChild?.textContent).toBe("Alpaca");
    expect(alpaca.querySelector('[aria-label="Alpaca Key ID"]')).not.toBeNull();
    expect([...alpaca.querySelectorAll("button")].some((b) => b.textContent === "Test")).toBe(true);
    expect(alpaca.querySelector('[role="switch"][aria-label="Alpaca paper trading"]')).not.toBeNull();
    expect(alpaca.querySelector('[aria-label="ALPACA news"]')).toBeNull();
    expect(g.querySelector('[data-pick-body="webull"] [role="switch"][aria-label="Webull paper trading"]')).not.toBeNull();
    const news = group(root, "news");
    const an = news.querySelector('[data-pick-body="alpaca"]')!;
    expect(an.querySelector("h2")?.firstChild?.textContent).toBe("Alpaca news");
    expect(an.querySelector('[aria-label="Alpaca Key ID"]')).toBeNull();
    expect(an.querySelector('[role="switch"]')).toBeNull();
  });

  it("News and data is picked the same way", async () => {
    const root = await page("/setup?tab=news");
    const g = group(root, "news");
    expect(visibleBodies(g)).toEqual(["ibkr"]);
    expect([...g.querySelectorAll(".pick-name")].map((n) => n.textContent)).toEqual(["IBKR NEWS", "SCANNER", "BIGDATA", "FINNHUB", "WIREALPHA", "MARKETNEWS", "ALPACA", "SEC", "MOOMOO", "BROWSERBASE", "SCOREBOARD"]);
    chip(g, "sec").click();
    expect(visibleBodies(g)).toEqual(["sec"]);
  });
});

describe("the paper account's Test line follows the switch", () => {
  it("a flip of the switch reads the account again and replaces the stale line", async () => {
    let on = false;
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      calls.push(`${init.method ?? "GET"} ${path}`);
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (path === "/api/alpaca/trading") {
        if (init.method === "POST") on = JSON.parse(String(init.body)).on;
        return ok({ on, src: "t" });
      }
      if (path === "/api/alpaca/test") return ok({ ok: on, detail: on ? "Paper account ACTIVE, buying power $1,000." : "Alpaca paper trading is off." });
      if (path === "/api/setup/vendor/test") return ok({ ok: true, detail: "Key works." });
      if (path === "/api/setup/status") return ok(STATUS);
      return ok({});
    });
    const { vendorCard } = await import("../src/pages/setupcards");
    const c = vendorCard({ ...STATUS, news_providers: [] }, "alpaca", undefined, "broker");
    document.body.append(c);
    await tick();
    ([...c.querySelectorAll("button")].find((b) => b.textContent === "Test") as HTMLButtonElement).click();
    await tick();
    expect(c.textContent).toContain("Alpaca paper trading is off.");
    (c.querySelector('[role="switch"]') as HTMLButtonElement).click();
    ([...c.querySelectorAll("button")].find((b) => b.textContent === "Yes, turn on") as HTMLButtonElement).click();
    await tick();
    expect(c.textContent).toContain("Paper account ACTIVE, buying power $1,000.");
    expect(c.textContent).not.toContain("Alpaca paper trading is off.\n");
    expect(c.querySelectorAll('.note.good, .note.warn').length).toBeGreaterThan(0);
  });

  it("with no Test line showing, a flip asks nothing more", async () => {
    let tests = 0;
    vi.stubGlobal("fetch", async (path: string) => {
      if (path === "/api/alpaca/test") tests++;
      return new Response(JSON.stringify({ on: false }), { status: 200 });
    });
    const { vendorCard } = await import("../src/pages/setupcards");
    const c = vendorCard({ ...STATUS, news_providers: [] }, "alpaca", undefined, "broker");
    document.body.append(c);
    await tick();
    (c.querySelector('[role="switch"]') as HTMLButtonElement).click();
    ([...c.querySelectorAll("button")].find((b) => b.textContent === "Yes, turn on") as HTMLButtonElement).click();
    await tick();
    expect(tests).toBe(0);
  });
});

describe("IBKR off", () => {
  it("with ibkr_off the chip is a grey off and the paper account says nothing is read, with no Test or Pin", async () => {
    const was = { ...STATUS };
    Object.assign(STATUS, { ibkr_off: true, paper_account: null, paper_account_problem: "IBKR is off (IBKR_OFF). Nothing is read." });
    try {
      const root = await page();
      const g = group(root, "brokers");
      expect(chip(g, "ibkr").textContent).toBe("●IBKRoff");
      expect(chip(g, "ibkr").classList.contains("pick-off")).toBe(true);
      const body = g.querySelector('[data-pick-body="ibkr"]')!;
      expect(body.textContent).toContain("IBKR is off (IBKR_OFF). Nothing is read.");
      expect(body.textContent).not.toContain("Not read:");
      expect([...body.querySelectorAll("button")].map((b) => b.textContent)).not.toContain("Test");
      expect([...body.querySelectorAll("button")].map((b) => b.textContent)).not.toContain("Pin");
    } finally {
      for (const k of Object.keys(STATUS)) delete STATUS[k];
      Object.assign(STATUS, was);
    }
  });

  it("the IBKR pane is rebuilt when a later status says IBKR_OFF came or went", async () => {
    const root = await page();
    const body = () => group(root, "brokers").querySelector('[data-pick-body="ibkr"]')!;
    expect(body().textContent).not.toContain("Nothing is read.");
    const send = (s: any) => window.dispatchEvent(new CustomEvent("station:setup-status", { detail: s }));
    send({ ...STATUS, ibkr_off: true, paper_account: null, paper_account_problem: "IBKR is off (IBKR_OFF). Nothing is read." });
    expect(body().textContent).toContain("IBKR is off (IBKR_OFF). Nothing is read.");
    expect(chip(group(root, "brokers"), "ibkr").textContent).toBe("●IBKRoff");
    send({ ...STATUS, ibkr_off: false });
    expect(body().textContent).not.toContain("Nothing is read.");
    expect(chip(group(root, "brokers"), "ibkr").textContent).toBe("●IBKRconnected");
  });

  it("the Brokers tab's mark leaves out the paper pin while IBKR is off", async () => {
    const { attention } = await import("../src/pages/setuptabs");
    const pin = { name: "paper_pin", title: "IBKR paper account pin", state: "saved", why: "the Gateway reports another account" };
    const s = { ...STATUS, logins: { ...STATUS.logins, paper_pin: pin } };
    expect(attention(s, []).brokers.some((w) => w.startsWith("IBKR paper account pin"))).toBe(true);
    expect(attention({ ...s, ibkr_off: true }, []).brokers.some((w) => w.startsWith("IBKR paper account pin"))).toBe(false);
    expect(attention({ ...s, ibkr_off: true }, []).brokers).toContain("Kalshi demo: Kalshi refused the key (HTTP 401)");
  });

  it("the top bar follows IBKR_OFF from the workspace's connection and from a later status", async () => {
    const { ibkrConn } = await import("../src/ibkrconn");
    const conn = ibkrConn(Promise.resolve({ status: 200, data: { ibkr_off: true } }));
    document.body.append(conn);
    await tick();
    expect(conn.textContent).toBe("IBKR OFF");
    const send = (c: any) => window.dispatchEvent(new CustomEvent("station:conn", { detail: c }));
    send({ ok: false, problem: "connect refused", ibkr_off: true });
    expect(conn.textContent).toBe("IBKR OFF");
    send({ ok: true, src: "x", ibkr_off: false });
    expect(conn.textContent).toBe("IBKR ● CONNECTED");
    send({ ok: false, problem: "connect refused", ibkr_off: true });
    expect(conn.textContent).toBe("IBKR OFF");
    window.dispatchEvent(new CustomEvent("station:setup-status", { detail: { ibkr_off: false, paper_account: null, paper_account_problem: "no" } }));
    expect(conn.textContent).toBe("IBKR ○ NOT ANSWERING");
  });
});
