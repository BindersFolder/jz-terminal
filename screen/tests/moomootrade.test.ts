import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  document.body.innerHTML = "";
});

const tick = async (n = 10) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
const testBtn = (p: HTMLElement) => [...p.querySelectorAll("button")].find((b) => b.textContent === "Test") as HTMLButtonElement;

describe("Moomoo trade key on Setup", () => {
  it("a missing live key says how to make it, Test stays off and no paper line shows", async () => {
    const asked: string[] = [];
    vi.stubGlobal("fetch", async (path: string) => {
      asked.push(path);
      return ok({ live: { present: false, pem_only: false, dir: "/home/u/moomoo-trade-key/live", age: { state: "unknown" }, tested: null }, paper: null, src: "s" });
    });
    const { moomooTradePanel } = await import("../src/moomootrade");
    const p = moomooTradePanel();
    document.body.append(p);
    await tick();
    expect(p.textContent).toContain("Live key: missing");
    expect(p.textContent).toContain("station moomoo-trade-key new live");
    expect(p.textContent).not.toContain("Paper key");
    expect(testBtn(p).disabled).toBe(true);
    expect(asked.filter((a) => a.startsWith("/api/moomoo/")).sort()).toEqual(["/api/moomoo/live/trading", "/api/moomoo/trade-key"]);
  });

  it("a live key made without its id names the id step, and paper files show one line", async () => {
    vi.stubGlobal("fetch", async () =>
      ok({ live: { present: false, pem_only: true, dir: "/k/live", age: { state: "unknown" }, tested: null }, paper: { present: true, dir: "/k/paper" }, src: "s" }),
    );
    const { moomooTradePanel } = await import("../src/moomootrade");
    const p = moomooTradePanel();
    document.body.append(p);
    await tick();
    expect(p.textContent).toContain("Live key: no AppKey id yet");
    expect(p.textContent).toContain("station moomoo-trade-key id live");
    expect(p.textContent).not.toContain("new live");
    expect(p.textContent).toContain("Paper key: in /k/paper, not used");
    expect(testBtn(p).disabled).toBe(true);
  });

  it("warns five days before the 30 and lists the tested accounts by type and last 4", async () => {
    vi.stubGlobal("fetch", async () =>
      ok({
        live: {
          present: true,
          dir: "/k/live",
          age: { entered: "2026-11-09", age_days: 25, days_left: 5, state: "renew" },
          tested: { ok: true, at: "2026-12-04T15:00:00Z", words: "Moomoo answered", accounts: [{ id: "…7634", kind: "margin", usable: true }], src: "s" },
        },
        paper: null,
        src: "s",
      }),
    );
    const { moomooTradePanel } = await import("../src/moomootrade");
    const p = moomooTradePanel();
    document.body.append(p);
    await tick();
    expect(p.textContent).toContain("Age: 25 of 30 days");
    expect(p.textContent).toContain("5 days left");
    expect(p.querySelector(".warn")).not.toBeNull();
    expect(p.textContent).toContain("…7634 · margin");
    expect(testBtn(p).disabled).toBe(false);
  });

  it("shows the tested rows' markets and which are parts of one account", async () => {
    vi.stubGlobal("fetch", async () =>
      ok({
        live: {
          present: true,
          dir: "/k/live",
          age: { state: "unknown" },
          tested: {
            ok: true,
            at: "2026-12-04T15:00:00Z",
            words: "Moomoo answered",
            accounts: [
              { id: "…8572", kind: "margin", markets: "US stocks", group: 1, usable: true },
              { id: "…1059", kind: "margin", markets: "futures", group: 1, usable: false },
            ],
            groups: ["…8572 and …1059 are parts of one Moomoo account."],
            src: "s",
          },
        },
        paper: null,
        src: "s",
      }),
    );
    const { moomooTradePanel } = await import("../src/moomootrade");
    const p = moomooTradePanel();
    document.body.append(p);
    await tick();
    expect(p.textContent).toContain("…8572 · margin · US stocks");
    expect(p.textContent).toContain("…1059 · margin · futures");
    expect(p.textContent).toContain("…8572 and …1059 are parts of one Moomoo account.");
  });

  it("an expired key says so", async () => {
    const { ageLine } = await import("../src/moomootrade");
    const el = ageLine({ entered: "2026-11-01", age_days: 31, days_left: 0, state: "expired" }, "s");
    expect(el.className).toBe("bad");
    expect(el.textContent).toContain("past its 30 days");
  });
});

describe("Moomoo LIVE trading and the buy limit on Setup", () => {
  type Sent = { path: string; body: any };
  const serve = (state: { on: boolean; cap: number | null }, sent: Sent[]) => {
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body ?? "{}"));
        sent.push({ path, body });
        if (path === "/api/moomoo/live/cap") state.cap = body.dollars;
        if (path === "/api/moomoo/live/trading") state.on = body.on;
        return ok({ saved: true, cap: state.cap, on: state.on });
      }
      if (path === "/api/moomoo/live/trading") return ok({ on: state.on, cap: state.cap, cap_src: "s", src: "s" });
      return ok({});
    });
  };
  const button = (p: HTMLElement, words: string) => [...p.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;

  it("is off with no limit after install; the first set names no limit and both amounts, with the password", async () => {
    const sent: Sent[] = [];
    const asked: string[] = [];
    serve({ on: false, cap: null }, sent);
    vi.stubGlobal("confirm", (q: string) => {
      asked.push(q);
      return true;
    });
    const { moomooLiveRows } = await import("../src/moomootrade");
    const p = moomooLiveRows();
    document.body.append(p);
    await tick();
    expect(p.textContent).toContain("Buy limit: not set");
    expect(p.querySelector('[role="switch"]')?.getAttribute("aria-checked")).toBe("false");
    const cap = p.querySelector('input[type="number"]') as HTMLInputElement;
    const pw = p.querySelector('input[aria-label^="Screen password to set"]') as HTMLInputElement;
    cap.value = "300";
    pw.value = "secret";
    button(p, "Set limit").click();
    await tick();
    expect(asked).toEqual(["Set the Moomoo LIVE buy limit from no limit to $300? REAL MONEY."]);
    expect(sent).toEqual([{ path: "/api/moomoo/live/cap", body: { dollars: 300, from: null, confirm: true, password: "secret" } }]);
    expect(p.textContent).toContain("Buy limit: $300");
  });

  it("a raise names both amounts, a lower is one tap with no password, and off is one tap", async () => {
    const sent: Sent[] = [];
    const asked: string[] = [];
    serve({ on: true, cap: 300 }, sent);
    vi.stubGlobal("confirm", (q: string) => {
      asked.push(q);
      return true;
    });
    const { moomooLiveRows } = await import("../src/moomootrade");
    const p = moomooLiveRows();
    document.body.append(p);
    await tick();
    const cap = () => p.querySelector('input[type="number"]') as HTMLInputElement;
    cap().value = "500";
    button(p, "Set limit").click();
    await tick();
    expect(asked).toEqual(["Set the Moomoo LIVE buy limit from $300 to $500? REAL MONEY."]);
    expect(sent[0].body).toMatchObject({ dollars: 500, from: 300, confirm: true });
    cap().value = "100";
    button(p, "Set limit").click();
    await tick();
    expect(asked.length).toBe(1);
    expect(sent[1]).toEqual({ path: "/api/moomoo/live/cap", body: { dollars: 100 } });
    (p.querySelector('[role="switch"]') as HTMLButtonElement).click();
    await tick();
    expect(sent[2]).toEqual({ path: "/api/moomoo/live/trading", body: { on: false } });
    expect(p.querySelector('[role="switch"]')?.getAttribute("aria-checked")).toBe("false");
  });

  it("turning on asks once and sends the confirm with the password", async () => {
    const sent: Sent[] = [];
    serve({ on: false, cap: null }, sent);
    vi.stubGlobal("confirm", () => true);
    const { moomooLiveRows } = await import("../src/moomootrade");
    const p = moomooLiveRows();
    document.body.append(p);
    await tick();
    (p.querySelector('input[aria-label="Screen password for Moomoo LIVE"]') as HTMLInputElement).value = "pw";
    button(p, "Turn on").click();
    await tick();
    expect(sent).toEqual([{ path: "/api/moomoo/live/trading", body: { on: true, confirm: true, password: "pw" } }]);
  });

  it("rejects fractional, non-positive, or unsafe cap inputs with zero POSTs while keeping whole-dollar lower one-tap", async () => {
    const sent: Sent[] = [];
    const asked: string[] = [];
    serve({ on: true, cap: 300 }, sent);
    vi.stubGlobal("confirm", (q: string) => {
      asked.push(q);
      return true;
    });
    const { moomooLiveRows } = await import("../src/moomootrade");
    const p = moomooLiveRows();
    document.body.append(p);
    await tick();
    const cap = p.querySelector('input[type="number"]') as HTMLInputElement;
    for (const bad of ["125.99", "0", "-5", "9007199254740993"]) {
      cap.value = bad;
      button(p, "Set limit").click();
      await tick();
      expect(p.textContent).toContain("The limit is a whole number of dollars, 1 or more.");
      expect(sent).toEqual([]);
      expect(asked).toEqual([]);
    }
    cap.value = "125";
    button(p, "Set limit").click();
    await tick();
    expect(asked).toEqual([]);
    expect(sent).toEqual([{ path: "/api/moomoo/live/cap", body: { dollars: 125 } }]);

    const sentEmpty: Sent[] = [];
    serve({ on: false, cap: null }, sentEmpty);
    const pEmpty = moomooLiveRows();
    document.body.append(pEmpty);
    await tick();
    (pEmpty.querySelector('input[type="number"]') as HTMLInputElement).value = "50.5";
    button(pEmpty, "Set limit").click();
    await tick();
    expect(pEmpty.textContent).toContain("The limit is a whole number of dollars, 1 or more.");
    expect(sentEmpty).toEqual([]);
  });
});
