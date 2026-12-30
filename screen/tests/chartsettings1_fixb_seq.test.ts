// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  DEFAULT_CHART_SETTINGS,
  cloneChartSettings,
  getGlobalChartSettings,
  loadGlobalChartSettings,
  resetChartSettingsStateForTests,
  saveGlobalChartSettings,
  CHART_SETTINGS_STORAGE_KEY,
} from "../src/chartsettings";

describe("Chart Settings 1B — a late GET never overwrites a newer save", () => {
  beforeEach(() => {
    localStorage.clear();
    resetChartSettingsStateForTests();
  });

  it("delayed GET finishing after Save as Default is ignored in memory and localStorage", async () => {
    const saved = cloneChartSettings(DEFAULT_CHART_SETTINGS);
    saved.display.highLowMarks = !saved.display.highLowMarks;
    let release: (r: Response) => void = () => {};
    vi.stubGlobal(
      "fetch",
      vi.fn((_u: any, init?: RequestInit) => {
        if ((init?.method ?? "GET") === "POST") return Promise.resolve(new Response(JSON.stringify({ settings: saved, version: 2 }), { status: 200 }));
        return new Promise<Response>((res) => (release = res));
      }),
    );
    const late = loadGlobalChartSettings(true);
    const r = await saveGlobalChartSettings(saved);
    expect(r.ok).toBe(true);
    release(new Response(JSON.stringify({ settings: DEFAULT_CHART_SETTINGS, version: 1 }), { status: 200 }));
    const got = await late;
    expect(got.display.highLowMarks).toBe(saved.display.highLowMarks);
    expect(getGlobalChartSettings().display.highLowMarks).toBe(saved.display.highLowMarks);
    expect(JSON.parse(localStorage.getItem(CHART_SETTINGS_STORAGE_KEY) ?? "null").display.highLowMarks).toBe(saved.display.highLowMarks);
  });
});
