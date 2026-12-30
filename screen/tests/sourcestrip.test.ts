import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { wireSources, SOURCE_SHOWN_MS } from "../src/ui";

const strip = document.createElement("div");
strip.hidden = true;
const keys = document.createElement("nav");
keys.className = "fkeys";
const a = document.createElement("button");
a.dataset.src = "table fills, row 7";
a.textContent = "12.50";
const b = document.createElement("button");
b.dataset.src = "table books, row 2";
b.textContent = "5,000";
const other = document.createElement("p");
other.textContent = "plain words";

beforeAll(() => {
  document.body.append(a, b, other, keys, strip);
  wireSources(strip);
  vi.useFakeTimers();
});
afterEach(() => {
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
  vi.clearAllTimers();
});

const words = () => strip.querySelector(".src-x") && (strip.textContent ?? "").replace("×", "");

describe("the source strip", () => {
  it("shows the value's source with a close mark, just above the key strip", () => {
    keys.getBoundingClientRect = () => ({ top: 760, bottom: 800, left: 0, right: 1000, width: 1000, height: 40, x: 0, y: 760, toJSON: () => ({}) });
    Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
    a.click();
    expect(strip.hidden).toBe(false);
    expect(words()).toBe("source table fills, row 7");
    expect(strip.querySelector('button.src-x[aria-label="Close source"]')).not.toBeNull();
    expect(strip.style.bottom).toBe("40px");
  });

  it("closes on its x", () => {
    a.click();
    (strip.querySelector(".src-x") as HTMLButtonElement).click();
    expect(strip.hidden).toBe(true);
  });

  it("closes on a click on itself", () => {
    a.click();
    strip.click();
    expect(strip.hidden).toBe(true);
  });

  it("closes on Escape", () => {
    a.click();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(strip.hidden).toBe(true);
  });

  it("closes on a click elsewhere that is not a sourced value", () => {
    a.click();
    other.click();
    expect(strip.hidden).toBe(true);
  });

  it("closes on a click elsewhere whose own handler stops it there", () => {
    const stops = document.createElement("button");
    stops.addEventListener("click", (e) => e.stopPropagation());
    document.body.append(stops);
    a.click();
    stops.click();
    expect(strip.hidden).toBe(true);
    stops.remove();
  });

  it("another sourced value replaces it", () => {
    a.click();
    b.click();
    expect(strip.hidden).toBe(false);
    expect(words()).toBe("source table books, row 2");
  });

  it("closes by itself after ten seconds, counted from the last value", () => {
    expect(SOURCE_SHOWN_MS).toBe(10_000);
    a.click();
    vi.advanceTimersByTime(6_000);
    b.click();
    vi.advanceTimersByTime(6_000);
    expect(strip.hidden).toBe(false);
    vi.advanceTimersByTime(4_000);
    expect(strip.hidden).toBe(true);
  });

  it("with no key strip (a window alone) it sits at the bottom", () => {
    keys.remove();
    a.click();
    expect(strip.style.bottom).toBe("0px");
    document.body.append(keys);
  });
});

describe("the key strip stays in view", () => {
  it("is held at the window's bottom, under the source strip, and still scrolls sideways on a phone", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    const rule = css.match(/\nnav\.fkeys \{[^}]*\}/)![0];
    expect(rule).toMatch(/position: sticky;/);
    expect(rule).toMatch(/bottom: 0;/);
    expect(Number(rule.match(/z-index: (\d+)/)![1])).toBeLessThan(Number(css.match(/#src \{[^}]*z-index: (\d+)/)![1]));
    expect(css).toMatch(/@media \(max-width: 760px\) \{[^@]*nav\.fkeys \{ flex-wrap: nowrap; overflow-x: auto;/);
  });
});
