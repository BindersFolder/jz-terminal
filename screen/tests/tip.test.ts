import { describe, expect, it } from "vitest";
import { placeTip, tipWidth, intersect, TIP_MARGIN, type Box } from "../src/tip";
import { hint, placeHint } from "../src/ui";

const pane: Box = { left: 1110, top: 400, right: 1440, bottom: 800 };
const tip = { width: 300, height: 120 };
const inside = (p: { left: number; top: number; maxHeight: number | null }, t = tip, b = pane) => {
  const h = p.maxHeight ?? t.height;
  expect(p.left).toBeGreaterThanOrEqual(b.left + TIP_MARGIN);
  expect(p.left + t.width).toBeLessThanOrEqual(b.right - TIP_MARGIN);
  expect(p.top).toBeGreaterThanOrEqual(b.top + TIP_MARGIN);
  expect(p.top + Math.min(h, t.height)).toBeLessThanOrEqual(b.bottom - TIP_MARGIN);
};
const btnAt = (x: number, y: number): Box => ({ left: x, top: y, right: x + 18, bottom: y + 18 });

describe("a ? opens fully inside its pane and the window", () => {
  it("near the left edge it opens to the right", () => {
    const p = placeTip(btnAt(1114, 500), tip, pane);
    inside(p);
    expect(p.left).toBe(1114);
  });
  it("near the right edge it opens to the left", () => {
    const p = placeTip(btnAt(1416, 500), tip, pane);
    inside(p);
    expect(p.left + tip.width).toBe(1416 + 18);
  });
  it("near the top it opens below", () => {
    const p = placeTip(btnAt(1300, 404), tip, pane);
    inside(p);
    expect(p.above).toBe(false);
  });
  it("near the bottom it opens above", () => {
    const p = placeTip(btnAt(1300, 778), tip, pane);
    inside(p);
    expect(p.above).toBe(true);
    expect(p.top + tip.height).toBe(778 - 4);
  });
  it("in a narrow pane it is no wider than the pane, and in a short one its height is capped", () => {
    const narrow: Box = { left: 0, top: 0, right: 250, bottom: 150 };
    const w = tipWidth(narrow);
    expect(w).toBe(250 - 2 * TIP_MARGIN);
    const p = placeTip(btnAt(200, 60), { width: w, height: 400 }, narrow);
    inside(p, { width: w, height: 400 }, narrow);
    expect(p.maxHeight).not.toBeNull();
  });
  it("the pane is cut by the window", () => {
    expect(intersect({ left: -20, top: 10, right: 2000, bottom: 900 }, { left: 0, top: 0, right: 1440, bottom: 800 })).toEqual({ left: 0, top: 10, right: 1440, bottom: 800 });
  });
  it("the hint itself is placed fixed, inside its pane, when it opens", () => {
    const sec = document.createElement("section");
    sec.className = "wpanel";
    const hnt = hint("A long explanation.", "x");
    sec.append(hnt);
    document.body.append(sec);
    const rect = (b: Box) => () => ({ ...b, width: b.right - b.left, height: b.bottom - b.top, x: b.left, y: b.top, toJSON: () => ({}) }) as DOMRect;
    sec.getBoundingClientRect = rect(pane);
    (hnt.querySelector(".hint-btn") as HTMLElement).getBoundingClientRect = rect(btnAt(1416, 778));
    (hnt.querySelector(".hint-tip") as HTMLElement).getBoundingClientRect = rect({ left: 0, top: 0, right: 300, bottom: 120 });
    Object.defineProperty(window, "innerWidth", { value: 1440, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
    placeHint(hnt);
    const t = hnt.querySelector(".hint-tip") as HTMLElement;
    expect(t.style.position).toBe("fixed");
    expect(parseFloat(t.style.left) + 300).toBeLessThanOrEqual(1440 - TIP_MARGIN);
    expect(parseFloat(t.style.top)).toBe(778 - 4 - 120);
    expect(t.style.maxWidth).toBe("320px");
    sec.remove();
  });
  it("in a pane too short for it, it opens to the window's height and stays inside the pane's width", () => {
    const sec = document.createElement("section");
    sec.className = "panel";
    const hnt = hint("A long explanation.", "x");
    sec.append(hnt);
    document.body.append(sec);
    const rect = (b: Box) => () => ({ ...b, width: b.right - b.left, height: b.bottom - b.top, x: b.left, y: b.top, toJSON: () => ({}) }) as DOMRect;
    const short: Box = { left: 100, top: 300, right: 700, bottom: 355 };
    sec.getBoundingClientRect = rect(short);
    (hnt.querySelector(".hint-btn") as HTMLElement).getBoundingClientRect = rect(btnAt(670, 304));
    (hnt.querySelector(".hint-tip") as HTMLElement).getBoundingClientRect = rect({ left: 0, top: 0, right: 300, bottom: 160 });
    Object.defineProperty(window, "innerWidth", { value: 1440, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
    placeHint(hnt);
    const t = hnt.querySelector(".hint-tip") as HTMLElement;
    expect(t.style.maxHeight).toBe("");
    expect(parseFloat(t.style.top)).toBe(304 + 18 + 4);
    expect(parseFloat(t.style.left)).toBeGreaterThanOrEqual(100 + TIP_MARGIN);
    expect(parseFloat(t.style.left) + 300).toBeLessThanOrEqual(700 - TIP_MARGIN);
    sec.remove();
  });
});
