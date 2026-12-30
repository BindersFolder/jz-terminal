import { afterEach, describe, expect, it, vi } from "vitest";
import { HOW, historyView, researchPage, ruleRow, tradesTable } from "../src/pages/research";
import { FKEYS, pageFor } from "../src/nav";

const settle = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => vi.unstubAllGlobals());

function answer(by: Record<string, unknown>) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(by)
      .sort((a, b) => b.length - a.length)
      .find((k) => path.startsWith(k));
    const v = key ? by[key] : { error: "no such endpoint" };
    return new Response(JSON.stringify(v), { status: key ? 200 : 404 });
  });
  return calls;
}

const WINDOWS = { data_start: "2019-06-03", training: { start: "2021-01-04", end: "2023-12-29" }, gate_test: { start: "2024-01-02", end: "2025-06-30" }, locked_start: "2025-07-01" };

const PASSED = {
  id: 5,
  kind: "idea",
  state: "passed",
  stage: 6,
  family: "DIP-BUY",
  ticker: "SPY",
  words: "Buy SPY dips",
  idea_id: null,
  stopped_at: "passed",
  src: "table research_tries, row id=5",
  rows: [
    [
      { t: "Buys " },
      { key: "ticker", value: "SPY", shown: "SPY", from: "words" },
      { t: " while it closes above its " },
      { key: "line_days", value: 200, shown: "200", from: "sleeves", why: "Filled from your running sleeves." },
      { t: "-day average. <b>bold?</b>" },
    ],
  ],
  result: {
    passed: true,
    windows: WINDOWS,
    gate: {
      stage: 6,
      stopped_at: "passed",
      training: { trades: 143, return_per_year: 0.029, max_drawdown: 0.061, win_rate: 0.71, profit_factor: 2.5 },
      training_double: { trades: 143, return_per_year: 0.024, max_drawdown: 0.068, win_rate: 0.7, profit_factor: 2.1 },
      gate: { normal_costs: { trades: 40, return_per_year: 0.02, max_drawdown: 0.05, win_rate: 0.6 }, double_costs: { trades: 40, return_per_year: 0.015, max_drawdown: 0.055, win_rate: 0.58 } },
    },
    random_training: { beat: 962, of: 1000, p: 0.038 },
    random_training_double: { beat: 941, of: 1000, p: 0.059 },
    funnel_stage: 5,
    funnel_stopped_at: "passed all",
  },
  trades: [
    { entry_date: "2021-02-01", exit_date: "2021-02-03", days: 2, ret: 0.012, window: "training" },
    { entry_date: "2024-03-01", exit_date: "2024-03-05", days: 4, ret: -0.004, window: "gate test", stopped: true },
  ],
};

describe("Research (F9)", () => {
  it("is F9 and a page of its own", () => {
    expect(FKEYS.find((f) => f.key === "F9")!.path).toBe("/research");
    expect(pageFor("/research").name).toBe("Research");
  });

  it("step 3 shows the run's own numbers at both costs, each naming its row", () => {
    const el = historyView(PASSED);
    const text = el.textContent!;
    for (const s of ["+2.9%", "+2.4%", "−6.1%", "−6.8%", "71.0%", "962 of 1,000", "941 of 1,000", "Gate test", "+2.0%"]) expect(text).toContain(s);
    expect(text).toContain("training 2021-01-04 to 2023-12-29, gate test to 2025-06-30; the final-test window (from 2025-07-01) untouched");
    expect(text).toContain("Passed all six checks. The real test is paper trading");
    const srcs = [...el.querySelectorAll("[data-src]")].map((b) => b.getAttribute("data-src"));
    expect(srcs).toContain("table research_tries, row id=5, column result: gate.training.trades");
    expect(srcs).toContain("table research_tries, row id=5, column result: gate.training_double.return_per_year");
    expect(srcs).toContain("table research_tries, row id=5, column result: random_training");
    expect(el.querySelectorAll("ul.rs-checks li").length).toBe(6);
  });

  it("a failed run names the check that stopped it and what passed before", () => {
    const failed = structuredClone(PASSED) as any;
    failed.state = "failed";
    failed.result.passed = false;
    failed.result.gate.stage = 3;
    failed.result.gate.stopped_at = "profit factor: 1.10 under 1.3";
    const el = historyView(failed);
    const li = [...el.querySelectorAll("ul.rs-checks li")].map((l) => l.textContent);
    expect(li.slice(0, 3)).toEqual(["✓ fits", "✓ profitable", "✓ enough trades"]);
    expect(li[3]).toBe("✗ profit factor: 1.10 under 1.3");
    expect(li[4]).toBe("· neighbors");
    expect(el.querySelector(".rs-verdict.bad")!.textContent).toBe("Failed at profit factor: 1.10 under 1.3");
  });

  it("a rule's and a report's words are text, never markup", async () => {
    const row = ruleRow(PASSED.rows[0], "src", null);
    expect(row.textContent).toContain("<b>bold?</b>");
    expect(row.querySelector("b")).toBeNull();
    const report = { id: 9, kind: "question", state: "done", words: "What moved gold?", report: "Gold rose. <img src=x onerror=alert(1)>", sources: ["https://news.example.com/gold"], cost_usd: 0.41, src: "table research_tries, row id=9", idea_id: 3 };
    answer({ "/api/research/9": report, "/api/research": { tried: 10, passed: 3, on_paper: 0, ideas: [], by_hand: [], questions: [report] } });
    const root = document.createElement("div");
    await researchPage(root);
    await settle();
    (root.querySelector(".rs-side button.link") as HTMLButtonElement).click();
    await settle();
    await settle();
    const r = root.querySelector(".rs-report")!;
    expect(r.textContent).toContain("<img src=x onerror=alert(1)>");
    expect(root.querySelector("img")).toBeNull();
    expect(root.textContent).toContain("1 sources");
  });

  it("a filled number says where it came from; a tap changes it through the server's check", async () => {
    const draft = { ...PASSED, id: 7, state: "draft", rows: [[{ t: "A stop " }, { key: "stop", value: 0.08, shown: "8%", from: "sleeves", why: "Filled from your running sleeves." }, { t: " below the entry price." }]] };
    const calls = answer({ "/api/research/rule": draft, "/api/research/7/set": { ...draft, rows: [[{ t: "A stop " }, { key: "stop", value: 0.1, shown: "10%", from: "changed" }]] }, "/api/research": { tried: 10, passed: 3, on_paper: 0, ideas: [], by_hand: [], questions: [] } });
    const root = document.createElement("div");
    await researchPage(root);
    (root.querySelector("textarea") as HTMLTextAreaElement).value = "Buy SPY dips";
    [...root.querySelectorAll("button")].find((b) => b.textContent === "Turn into a rule")!.click();
    await settle();
    await settle();
    expect(root.querySelector(".rs-filled .hint-tip")!.textContent).toBe("Filled from your running sleeves.");
    (root.querySelector("button.rs-num") as HTMLButtonElement).click();
    const input = root.querySelector("input.rs-edit") as HTMLInputElement;
    expect(input.value).toBe("8");
    input.value = "10";
    [...root.querySelectorAll("button")].find((b) => b.textContent === "OK")!.click();
    await settle();
    await settle();
    const set = calls.find((c) => c.path === "/api/research/7/set")!;
    expect(set.body).toEqual({ key: "stop", value: 0.1 });
    expect(root.textContent).toContain("10%");
    expect([...root.querySelectorAll("button")].some((b) => b.textContent === "Run the test")).toBe(true);
  });

  it("calls only the desk's own endpoints and sends to Ideas on a tap", async () => {
    const calls = answer({
      "/api/research/5/send": { idea: 12, already: false },
      "/api/research/5": PASSED,
      "/api/research": { tried: 11, passed: 4, on_paper: 0, tried_src: "t", passed_src: "p", on_paper_src: "o", ideas: [PASSED], by_hand: [{ n: 3, name: "DBC ibs", stage: "6", passed: true }], questions: [] },
    });
    const root = document.createElement("div");
    await researchPage(root);
    await settle();
    expect(root.textContent).toContain("ideas tried");
    expect(root.textContent).toContain("BY HAND");
    (root.querySelector(".rs-tried button.link") as HTMLButtonElement).click();
    await settle();
    await settle();
    [...root.querySelectorAll("button")].find((b) => b.textContent === "See the 2 trades")!.click();
    expect(root.querySelectorAll("table.rs-table").length).toBe(3);
    [...root.querySelectorAll("button")].find((b) => b.textContent === "Send to Ideas")!.click();
    await settle();
    expect(calls.some((c) => c.method === "POST" && c.path === "/api/research/5/send")).toBe(true);
    for (const c of calls) expect(c.path.startsWith("/api/research")).toBe(true);
  });

  it("reads at phone width: one column, nothing fixed wide", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    expect(css).toMatch(/@media \(max-width: 640px\) \{\s*\.rs-grid \{ grid-template-columns: minmax\(0, 1fr\); \}/);
    expect(css).toContain(".rs-grid .panel { overflow-wrap: anywhere; }");
    expect(css).not.toMatch(/\.rs-[a-z-]+[^{]*\{[^}]*width: \d{3,}px/);
    const t = tradesTable(PASSED.trades, "src");
    expect(t.querySelectorAll("tr")[0].children.length).toBe(4);
    answer({ "/api/research": { tried: 10, passed: 3, on_paper: 0, ideas: [], by_hand: [], questions: [] } });
    const root = document.createElement("div");
    await researchPage(root);
    await settle();
    expect(root.querySelector("[style]")).toBeNull();
  });

  it("its ? says how to program a bot today in three sentences", () => {
    expect(HOW.split(/(?<=\.) /).length).toBe(3);
    expect(HOW).toContain("the real test is paper trading");
    expect(HOW).toContain("Strategies");
  });
});
