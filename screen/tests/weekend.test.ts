import { afterEach, describe, expect, it, vi } from "vitest";
import { watchesPage } from "../src/pages/watches";
import { logs } from "../src/pages/logs";

const settle = () => new Promise((r) => setTimeout(r, 0));
function answer(by: Record<string, unknown>) {
  vi.stubGlobal("fetch", async (path: string) => {
    const key = Object.keys(by).find((k) => path.startsWith(k));
    return new Response(JSON.stringify(key ? by[key] : { error: "no such endpoint" }), { status: key ? 200 : 404 });
  });
}
afterEach(() => {
  vi.unstubAllGlobals();
  history.replaceState(null, "", "/");
});

describe("Things to try with the market closed", () => {
  it("Make a watch from an idea opens the form with its symbol filled in", async () => {
    answer({ "/api/watches": { watches: [] } });
    history.replaceState(null, "", "/watches?symbol=gldm");
    const root = document.createElement("div");
    await watchesPage(root);
    await settle();
    expect((root.querySelector('input[name="symbol"]') as HTMLInputElement).value).toBe("GLDM");
    expect((root.querySelector('select[name="kind"]') as HTMLSelectElement).value).toBe("price");
    history.replaceState(null, "", "/watches?symbol=%3Cimg%3E");
    const other = document.createElement("div");
    await watchesPage(other);
    expect((other.querySelector('input[name="symbol"]') as HTMLInputElement).value).toBe("");
  });
  it("Logs says None yet for every empty panel", async () => {
    answer({ "/api/logs": { runs: [], reports: [], skips: [], alerts: [], notes: [], changes: [] } });
    const root = document.createElement("div");
    await logs(root);
    const panels = [...root.querySelectorAll("section.panel")];
    expect(panels.length).toBe(9);
    for (const p of panels) expect(p.textContent, p.querySelector("h2")?.textContent ?? "").toContain("None yet.");
  });
});
