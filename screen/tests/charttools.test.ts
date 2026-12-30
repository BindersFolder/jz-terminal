import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, SAFE, bars, fakeTimers, mount, reset, server, session } from "./schwabstub";
import { st } from "./chartlibstub";
import { FIRST_POINT_WORDS, HELD_WORDS } from "../src/chart";
import { pickIn } from "./chartpick";

afterEach(reset);

const OUT = () => ({ ...SAFE, signed_in: false, words: "Schwab is signed out: sign in on Setup" });
const tool = (host: HTMLElement, name: string) => [...host.querySelectorAll<HTMLButtonElement>(".draw-bar button")].find((b) => b.title === name) as HTMLButtonElement;
const pressedOf = (host: HTMLElement, name: string) => tool(host, name).getAttribute("aria-pressed");

async function onSchwab(status = SAFE) {
  fakeTimers();
  server();
  const m = mount(status);
  await m.v.show("SCHX");
  await vi.advanceTimersByTimeAsync(50);
  expect(m.v.source()).toBe("schwab");
  expect(st.charts.length).toBe(1);
  return m;
}

describe("a redraw the program asks for", () => {
  it("keeps Level picked and Snap as it was left", async () => {
    const { v, host } = await onSchwab();
    tool(host, "Snap").click();
    tool(host, "Level").click();
    expect([pressedOf(host, "Level"), pressedOf(host, "Snap")]).toEqual(["true", "false"]);
    server({ status: OUT });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(v.source()).toBe("ibkr");
    expect(st.charts.length).toBe(2);
    expect([pressedOf(host, "Level"), pressedOf(host, "Snap"), pressedOf(host, "Line")]).toEqual(["true", "false", "false"]);
    v.dispose();
  });

  it("waits while a pointer is down on the chart, then redraws once when it is let go", async () => {
    const { v, host } = await onSchwab();
    tool(host, "Level").click();
    host.querySelector(".cv-body > .chart")!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    const calls = server({ status: OUT });
    await vi.advanceTimersByTimeAsync(60_000 + 9_000);
    expect(v.source()).toBe("schwab");
    expect(st.charts.length).toBe(1);
    expect(bars(calls)).toEqual([]);
    window.dispatchEvent(new MouseEvent("pointerup"));
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    expect(st.charts.length).toBe(2);
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    expect(pressedOf(host, "Level")).toBe("true");
    v.dispose();
  });

  it("held 10 seconds (a let-go that never came): the redraw goes and says so in one line", async () => {
    const { v, host } = await onSchwab();
    host.querySelector(".cv-body > .chart")!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    const calls = server({ status: OUT });
    await vi.advanceTimersByTimeAsync(60_000 + 9_900);
    expect(v.source()).toBe("schwab");
    await vi.advanceTimersByTimeAsync(200);
    expect(v.source()).toBe("ibkr");
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20Y"]);
    expect(host.querySelector(".cv-count .bad")?.textContent).toBe(` ${HELD_WORDS}`);
    window.dispatchEvent(new MouseEvent("pointerup"));
    await vi.advanceTimersByTimeAsync(50);
    expect(st.charts.length).toBe(2);
    v.dispose();
  });

  it("a tap of the menu is not held, and picks no tool", async () => {
    const { v, host } = await onSchwab();
    tool(host, "Level").click();
    host.querySelector(".cv-body > .chart")!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    pickIn(host, "source", "IBKR");
    await vi.advanceTimersByTimeAsync(50);
    expect(v.source()).toBe("ibkr");
    expect(st.charts.length).toBe(2);
    expect(pressedOf(host, "Level")).toBe("false");
    v.dispose();
  });
});

describe("a Line or Box drawn by two taps across a redraw the program asks for", () => {
  const tap = (host: HTMLElement, x: number, y: number) => {
    const layer = host.querySelector(".draw-layer")!;
    layer.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: x, clientY: y }));
    layer.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: x, clientY: y }));
  };
  const posted = (calls: string[]) => calls.filter((c) => c.startsWith("POST /api/drawings"));

  it("waits for the second tap: the Line is made from both points, then the chart is redrawn", async () => {
    const { v, host } = await onSchwab();
    tool(host, "Line").click();
    const calls = server({ status: OUT });
    await vi.advanceTimersByTimeAsync(55_000);
    tap(host, 100, 300);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(v.source()).toBe("schwab");
    expect(st.charts.length).toBe(1);
    tap(host, 600, 240);
    await vi.advanceTimersByTimeAsync(50);
    expect(posted(calls)).toEqual(["POST /api/drawings"]);
    expect(v.source()).toBe("ibkr");
    expect(st.charts.length).toBe(2);
    v.dispose();
  });

  it.each(["Line", "Box"])("holds a 5m source redraw between the two taps of a %s", async (name) => {
    const { v, host } = await onSchwab(PROBED);
    [...host.querySelectorAll<HTMLButtonElement>(".cv-ranges button")].find((b) => b.textContent === "5D")!.click();
    await vi.advanceTimersByTimeAsync(50);
    expect(host.textContent).toContain("5m");
    tool(host, name).click();
    const calls = server({ status: OUT });
    await vi.advanceTimersByTimeAsync(55_000);
    tap(host, 100, 300);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(v.source()).toBe("schwab");
    expect(posted(calls)).toEqual([]);
    tap(host, 600, 240);
    await vi.advanceTimersByTimeAsync(50);
    expect(posted(calls)).toEqual(["POST /api/drawings"]);
    expect(v.source()).toBe("ibkr");
    v.dispose();
  });

  it("holds a live 5m tick bar refresh between the two taps of a Line, then rebuilds after", async () => {
    const { v, host } = await onSchwab(PROBED);
    let fetches = 0;
    const base = { src: "schwab 5m", read_at_utc: new Date(Date.UTC(2026, 11, 1, 15, 56)).toISOString(), source: "schwab" };
    server({
      status: () => PROBED,
      bars: (size) => ({ ...base, bars: size === "1d" ? [] : fetches++ === 0 ? session(85, 300) : session(90, 300) }),
    });
    [...host.querySelectorAll<HTMLButtonElement>(".cv-ranges button")].find((b) => b.textContent === "5D")!.click();
    await vi.advanceTimersByTimeAsync(50);
    expect(host.querySelector(".cv-count")?.textContent).toContain("17 5 min bars");
    tool(host, "Line").click();
    const calls = server({
      status: () => PROBED,
      bars: () => ({ ...base, bars: session(90, 300) }),
    });
    await vi.advanceTimersByTimeAsync(55_000);
    tap(host, 100, 300);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(bars(calls).some((c) => c.includes("size=5m"))).toBe(true);
    expect(host.querySelector(".cv-count")?.textContent).toContain("17 5 min bars");
    expect(posted(calls)).toEqual([]);
    tap(host, 600, 240);
    await vi.advanceTimersByTimeAsync(50);
    expect(posted(calls)).toEqual(["POST /api/drawings"]);
    expect(host.querySelector(".cv-count")?.textContent).toContain("18 5 min bars");
    v.dispose();
  });

  it("no second tap within 10 seconds: the redraw goes and says to tap the first point again", async () => {
    const { v, host } = await onSchwab();
    tool(host, "Box").click();
    const calls = server({ status: OUT });
    await vi.advanceTimersByTimeAsync(55_000);
    tap(host, 100, 300);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(v.source()).toBe("schwab");
    await vi.advanceTimersByTimeAsync(5_100);
    expect(v.source()).toBe("ibkr");
    expect(posted(calls)).toEqual([]);
    expect(host.querySelector(".cv-count .bad")?.textContent).toBe(` ${FIRST_POINT_WORDS}`);
    expect(pressedOf(host, "Box")).toBe("true");
    v.dispose();
  });

  it("Level (one tap) holds nothing", async () => {
    const { v, host } = await onSchwab();
    tool(host, "Level").click();
    server({ status: OUT });
    await vi.advanceTimersByTimeAsync(55_000);
    tap(host, 100, 300);
    await vi.advanceTimersByTimeAsync(5_050);
    expect(v.source()).toBe("ibkr");
    v.dispose();
  });
});
