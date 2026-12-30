import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, bars, fakeTimers, mount, quotes, reset, server } from "./schwabstub";
import { chartView, schwabStatus } from "../src/chart";
import { pickIn } from "./chartpick";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

afterEach(reset);

const line = (host: Element) => host.querySelector(".cv-src-line") as HTMLElement;
const lineText = (host: Element) => {
  const l = line(host);
  return l.hidden ? "" : [...l.childNodes].filter((n) => !(n as Element).classList?.contains("hint")).map((n) => n.textContent).join("");
};
const lineBtn = (host: Element, words: string) => [...line(host).querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement | undefined;

describe("late bars are said over the chart", () => {
  it("on SCHWAB there is no line", async () => {
    server();
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    expect(v.source()).toBe("schwab");
    expect(line(host).hidden).toBe(true);
    v.dispose();
  });

  it("signed out: IBKR, with the line saying how late and where to sign in", async () => {
    server();
    const { v, host } = mount({ ...SAFE, signed_in: false, words: "Schwab is signed out: sign in on Setup" });
    await v.show("SCHX");
    expect(v.source()).toBe("ibkr");
    expect(lineText(host)).toBe("IBKR bars: this account's are about 15 minutes late. Schwab is signed out: sign in on Setup for real-time.");
    expect(line(host).querySelector("a")?.getAttribute("href")).toBe("/setup");
    expect(lineBtn(host, "SCHWAB")).toBeUndefined();
    expect(line(host).querySelector(".hint")).not.toBeNull();
    v.dispose();
  });

  it("IBKR picked while Schwab is signed in: the line offers SCHWAB, and SCHWAB takes the line away", async () => {
    const calls = server();
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    pickIn(host, "source", "IBKR");
    await new Promise((r) => setTimeout(r, 20));
    expect(lineText(host)).toBe("IBKR bars: this account's are about 15 minutes late. Switch to SCHWAB for real-time. SCHWAB");
    lineBtn(host, "SCHWAB")!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(v.source()).toBe("schwab");
    expect(bars(calls).at(-1)).toContain("source=schwab");
    expect(line(host).hidden).toBe(true);
    v.dispose();
  });

  it("a Schwab bars read that fails: IBKR at once, said, asked again each minute, and back on SCHWAB by itself when Schwab answers", async () => {
    fakeTimers();
    let down = true;
    const calls = server({ bars: (_size, u) => (u.searchParams.get("source") === "schwab" && down ? { problem: "Schwab answered 500" } : undefined) });
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20M&source=schwab", "GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    expect(lineText(host)).toBe("Schwab's bars could not be read: Schwab answered 500. IBKR bars: this account's are about 15 minutes late. Back on SCHWAB by itself once Schwab's bars have answered twice in a row; asked again each minute. SCHWAB");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("ibkr");
    expect(bars(calls).filter((c) => c.includes("source=schwab")).length).toBe(2);
    down = false;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("ibkr");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("schwab");
    expect(host.querySelector(".cv-src-name")?.textContent).toBe("Schwab");
    expect(line(host).hidden).toBe(true);
    v.dispose();
  });

  it("a Schwab quote that fails: said over the chart, asked again; USE IBKR falls back and goes back to SCHWAB when the quote answers", async () => {
    fakeTimers();
    let q: any = { problem: "Schwab answered 429: Too Many Requests", phase: "regular" };
    const calls = server({ quote: () => q });
    const { v, host } = mount(SAFE);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("schwab");
    expect(lineText(host)).toBe("Schwab's quote could not be read: Schwab answered 429: Too Many Requests. Asking again; the last bar may not move. USE IBKR");
    const asked = quotes(calls).length;
    await vi.advanceTimersByTimeAsync(2000);
    expect(quotes(calls).length).toBeGreaterThan(asked);
    lineBtn(host, "USE IBKR")!.click();
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    expect(lineText(host)).toContain("Schwab's quote could not be read: Schwab answered 429: Too Many Requests. IBKR bars: this account's are about 15 minutes late. Back on SCHWAB by itself once Schwab's quote has answered twice in a row; asked again each minute. SCHWAB");
    q = undefined;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("ibkr");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("schwab");
    expect(line(host).hidden).toBe(true);
    v.dispose();
  });

  it("USE IBKR with nothing Schwab can draw: the line says SCHWAB comes back when Schwab's status changes, and it does", async () => {
    fakeTimers();
    const calls = server();
    const { v, host } = mount({ ...SAFE, offers: [] });
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("schwab");
    ([...host.querySelectorAll(".cv-src-says button")].find((b) => b.textContent === "USE IBKR") as HTMLButtonElement).click();
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    expect(lineText(host)).toBe(
      "Schwab offers no bars yet. IBKR bars: this account's are about 15 minutes late. Back on SCHWAB by itself when Schwab's status changes; asked again each minute. SCHWAB",
    );
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("ibkr");
    expect(bars(calls).filter((c) => c.includes("source=schwab"))).toEqual([]);
    server({ status: () => SAFE });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("schwab");
    expect(line(host).hidden).toBe(true);
    v.dispose();
  });

  it("Schwab's status not read: IBKR, said, and SCHWAB by itself once Schwab answers signed in", async () => {
    fakeTimers();
    server();
    const status = await schwabStatus();
    expect(status.unread).toBe("no such endpoint");
    const v = chartView({ schwab: status });
    const host = document.createElement("div");
    host.append(v.menus, v.el);
    document.body.append(host);
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    expect(lineText(host)).toBe("IBKR bars: this account's are about 15 minutes late. Schwab could not be asked whether it is signed in (no such endpoint); asked again each minute.");
    expect(host.querySelector(".cv-src-name")?.textContent).toBe("IBKR");
    server({ status: () => SAFE });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("schwab");
    expect(host.querySelector(".cv-src-name")?.textContent).toBe("Schwab");
    expect(line(host).hidden).toBe(true);
    v.dispose();
  });

  it("signed out, then signed in: SCHWAB by itself at the next look", async () => {
    fakeTimers();
    server();
    const { v, host } = mount({ ...SAFE, signed_in: false });
    await v.show("SCHX");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    server({ status: () => SAFE });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("schwab");
    expect(line(host).hidden).toBe(true);
    v.dispose();
  });
});
