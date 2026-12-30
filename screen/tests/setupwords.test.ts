import { afterEach, describe, expect, it, vi } from "vitest";
import { newsSwitches, vendorCard } from "../src/pages/setupcards";

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

const tick = async (n = 8) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

const finnhub = (on: boolean) => ({ code: "FINNHUB", name: "Finnhub", kind: "finnhub", on, state: on ? "ok" : "down", detail: "off", items: 0, src: "x" });
const status = (state: string, on = false) => ({
  may_send_secrets: true,
  finnhub_key: state === "not_set" ? "not set" : "set",
  news_providers: [finnhub(on)],
  logins: { finnhub: { name: "finnhub", state } },
});

describe("An outside source's card", () => {
  it("says the key works and the news is off, beside a switch that shows its state", () => {
    const s = status("connected");
    const c = vendorCard(s, "finnhub", newsSwitches(s.news_providers));
    const row = c.querySelector(".src-switch")!;
    expect(row.textContent).toBe("News The key works. Finnhub news is OFF. Turn it on here: OFF");
    expect(row.querySelector('[role="switch"][aria-label="FINNHUB news"]')?.textContent).toBe("OFF");
  });

  it("is a real switch: green ON, red OFF, its state in aria-checked", () => {
    for (const on of [false, true]) {
      const s = status("connected", on);
      const btn = vendorCard(s, "finnhub", newsSwitches(s.news_providers)).querySelector(".src-switch button")!;
      expect(btn.getAttribute("role")).toBe("switch");
      expect(btn.getAttribute("aria-checked")).toBe(on ? "true" : "false");
      expect(btn.hasAttribute("aria-pressed")).toBe(false);
      expect(btn.getAttribute("aria-label")).toBe("FINNHUB news");
      expect(btn.textContent).toBe(on ? "ON" : "OFF");
      expect(btn.classList.contains(on ? "on" : "off")).toBe(true);
    }
  });

  it("says nothing more when the switch is on, or the key is not connected", () => {
    const on = status("connected", true);
    const c = vendorCard(on, "finnhub", newsSwitches(on.news_providers));
    expect(c.querySelector(".src-switch")!.textContent).toBe("News ON");
    for (const state of ["not_set", "saved"]) {
      const s = status(state);
      const d = vendorCard(s, "finnhub", newsSwitches(s.news_providers));
      expect(d.querySelector(".src-switch")!.textContent).toBe("News OFF");
      expect(d.textContent).not.toContain("The key works");
    }
  });

  it("WireAlpha's card says Test and the switch are two things, and its terms", () => {
    const wa = (on: boolean, state: string) => ({
      may_send_secrets: true,
      wirealpha_key: "set",
      news_providers: [{ ...finnhub(on), code: "WIREALPHA", name: "WireAlpha press releases", kind: "wirealpha" }],
      logins: { wirealpha: { name: "wirealpha", state } },
    });
    const s = wa(false, "connected");
    const c = vendorCard(s, "wirealpha", newsSwitches(s.news_providers));
    expect(c.querySelector(".src-switch")!.textContent).toBe("News The key works. The source is OFF until you switch it on. OFF");
    expect(c.querySelector('[aria-label="WIREALPHA news"][aria-checked="false"]')).not.toBeNull();
    expect(c.querySelector(".src-terms")!.textContent).toBe("Terms: wirealpha.com, Apr 7, 2026 (Trieflow LLC): no resale or redistribution; for your own use.");
    expect(c.textContent).toContain("station vendor-key wirealpha");
    const on = wa(true, "connected");
    expect(vendorCard(on, "wirealpha", newsSwitches(on.news_providers)).querySelector(".src-switch")!.textContent).toBe("News ON");
  });

  it("Alpaca's card asks for the paper key, says where its rows go and when they are deleted", () => {
    const s = {
      may_send_secrets: true,
      alpaca_key: "set",
      alpaca_secret: "set",
      news_providers: [{ ...finnhub(false), code: "ALPACA", name: "Alpaca news", kind: "alpaca" }],
      logins: { alpaca: { name: "alpaca", state: "connected" } },
    };
    const c = vendorCard(s, "alpaca", newsSwitches(s.news_providers));
    expect(c.querySelector(".src-line")!.textContent).toBe("Use your PAPER key. Never a live key here.");
    expect(c.querySelector(".src-switch")!.textContent).toBe("News The key works. The source is OFF until you switch it on. OFF");
    expect(c.querySelector(".src-terms")!.textContent).toBe(
      "Terms: Alpaca's, for personal, non-commercial use, shown on your own screen only. With the key removed AND the switch off, its stored headlines are deleted. With the switch left on they stay until they are 30 days old.",
    );
    expect(c.textContent).toContain("station vendor-key alpaca");
  });

  it("says it once a Test makes the key connected, with Bigdata.com's own name on its card", async () => {
    const s = status("saved");
    const later = status("connected");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) => {
        const body = path === "/api/setup/status" ? later : { ok: true, detail: "It works." };
        return new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } });
      }),
    );
    const c = vendorCard(s, "finnhub", newsSwitches(s.news_providers));
    document.body.append(c);
    expect(c.textContent).not.toContain("The key works");
    ([...c.querySelectorAll("button")].find((b) => b.textContent === "Test") as HTMLButtonElement).click();
    await tick();
    expect(c.querySelector(".src-switch")!.textContent).toContain("The key works. Finnhub news is OFF. Turn it on here:");

    const bd = { ...s, news_providers: [{ ...finnhub(false), code: "BIGDATA", name: "Bigdata.com", kind: "bigdata" }], logins: { bigdata: { name: "bigdata", state: "connected" } } };
    const b = vendorCard(bd, "bigdata", newsSwitches(bd.news_providers));
    expect(b.querySelector(".src-switch")!.textContent).toContain("The key works. Bigdata.com news is OFF. Turn it on here:");
  });

  it("an amber edge on the switch and the line when the source is on and failing", () => {
    const s = status("connected", true);
    s.news_providers[0] = { ...finnhub(true), state: "down", detail: "Finnhub refused the key (HTTP 401)" };
    const c = vendorCard(s, "finnhub", newsSwitches(s.news_providers));
    const btn = c.querySelector('[role="switch"]')!;
    expect(btn.className).toBe("onoff on failing");
    expect(btn.textContent).toBe("ON");
    expect(c.querySelector(".src-state")!.classList.contains("failing")).toBe(true);
    for (const on of [false, true]) {
      const ok = status("connected", on);
      const d = vendorCard(ok, "finnhub", newsSwitches(ok.news_providers));
      expect(d.querySelector('[role="switch"]')!.classList.contains("failing")).toBe(false);
      expect(d.querySelector(".src-state")!.classList.contains("failing")).toBe(false);
    }
    const fresh = status("connected", true);
    fresh.news_providers[0] = { ...finnhub(true), state: "down", detail: "off until switched on on Setup; not read" };
    expect(vendorCard(fresh, "finnhub", newsSwitches(fresh.news_providers)).querySelector('[role="switch"]')!.classList.contains("failing")).toBe(false);
  });

  it("green on, grey off and amber failing are three looks", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/button\.onoff\.on \{[^}]*background: var\(--green\)/);
    expect(css).not.toMatch(/button\.onoff\.off \{[^}]*background: var\(--red\)/);
    expect(css).toMatch(/button\.onoff\.failing \{[^}]*border-color: var\(--warn\)/);
  });
});
