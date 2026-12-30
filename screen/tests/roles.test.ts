import { afterEach, describe, expect, it } from "vitest";
import { styles, weight, wins } from "./csswins";

const el = (html: string) => {
  document.body.innerHTML = html;
  return document.body.querySelector("[data-it]") as HTMLElement;
};
afterEach(() => document.body.replaceChildren());

const TONES = ["black", "blue", "gray", "forest"];
/** A tone's colours: black's, with the tone's own over them. */
function tone(css: string, name: string): Record<string, string> {
  const block = (sel: string) => Object.fromEntries([...css.slice(css.indexOf(sel)).split("}")[0].matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2]]));
  const all: Record<string, string> = { ...block(':root, html[data-tone="black"] {'), ...(name === "black" ? {} : block(`html[data-tone="${name}"] {`)) };
  const value = (v: string): string => (/^var\((.+)\)$/.test(v) ? value(all[v.slice(4, -1)]) : v);
  return Object.fromEntries(Object.entries(all).map(([k, v]) => [k, value(v)]));
}
function light(hex: string): number {
  const s = hex.length === 4 ? [...hex.slice(1)].map((c) => c + c).join("") : hex.slice(1);
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(s.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
const contrast = (a: string, b: string) => {
  const [hi, lo] = [light(a), light(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

describe("the colour roles", () => {
  it.each(TONES)("every word can be read on every ground in the %s tone", async (name) => {
    const t = tone(await styles(), name);
    const low: string[] = [];
    const check = (word: string, ground: string) => contrast(word.startsWith("#") ? word : t[word], t[ground]) < 4.5 && low.push(`${word} on ${ground}`);
    for (const g of ["--bg", "--panel", "--stripe", "--soft"]) for (const w of ["--white", "--fig", "--btn", "--dim", "--link", "--cyan", "--violet", "--green", "--red", "--warn"]) check(w, g);
    for (const w of ["--white", "--fig", "--btn", "--warn"]) for (const g of ["--raise", "--warn-bg"]) check(w, g);
    for (const g of ["--green", "--red", "--cyan", "--violet", "--orange"]) check("#000", g);
    for (const w of ["--white", "--fig", "--dim", "--red"]) check(w, "--red-bg");
    check("--white", "--red-solid");
    expect(low).toEqual([]);
  });

  it("words are white or grey by default, and amber is named only by the warning, the chosen line and what is drawn", async () => {
    const css = await styles();
    expect(wins(css, document.body, "color")).toBe("var(--fig)");
    const uses = [...css.matchAll(/([^{}]+)\{([^{}]*var\(--amber\)[^{}]*)\}/g)].map((m) => m[1].trim().split("\n").pop()!);
    expect(uses.filter((s) => !/^(:root|\.draw-svg|\.cv-mark|\.cv-read \.ind-rsi|\.dt-(tile-badge|dock|dock-dot)\.c-amber|\.askj-obi-fill)/.test(s))).toEqual([]);
  });

  it("a chosen button is raised, white and bold with an amber line, whatever row it stands in", async () => {
    const css = await styles();
    for (const at of ["", "seg", "chart-menus", "cv-foot", "cs-tabs", "acct-views", "draw-bar", "hod-nav"]) {
      const b = el(`<div class="cv-body"><div class="${at}"><button class="mini" data-it aria-pressed="true">5m</button></div></div>`);
      expect([at, wins(css, b, "background"), wins(css, b, "color"), wins(css, b, "box-shadow")]).toEqual([at, "var(--raise)", "var(--white)", "inset 0 -2px 0 var(--mark)"]);
    }
  });

  it("a figure that can be tapped keeps its red or green, wherever it stands", async () => {
    const css = await styles();
    const colour = (cls: string, at: string) => wins(css, el(`<div class="${at}"><button data-it class="num sourced ${cls}">−1.00</button></div>`), "color");
    for (const at of ["", "money-end", "dt-acct-hero", "kv", "conn", "cfoot"]) {
      expect([at, colour("up", at), colour("down", at), colour("bad", at), colour("warn", at), colour("stale", at)]).toEqual([at, "var(--green)", "var(--red)", "var(--red)", "var(--warn)", "var(--dim)"]);
    }
  });

  it("BUY and SELL keep their own colour when chosen, and a switch is no chosen button", async () => {
    const css = await styles();
    const side = (s: string) => el(`<span class="seg sides"><button data-it data-side="${s}" aria-pressed="true">${s}</button></span>`);
    expect([wins(css, side("buy"), "background"), wins(css, side("buy"), "color"), wins(css, side("buy"), "box-shadow")]).toEqual(["var(--green)", "#000", "none"]);
    expect([wins(css, side("sell"), "background"), wins(css, side("sell"), "color"), wins(css, side("sell"), "box-shadow")]).toEqual(["var(--red-solid)", "var(--white)", "none"]);
    expect(wins(css, el('<button data-it class="onoff on" role="switch" aria-checked="true"></button>'), "background")).toBe("var(--green)");
  });
});

it("a selector's weight is counted as the browser counts it", () => {
  expect(weight("html button:is([a], .b):not(.c, #d)")).toBe(10102);
  expect(weight(":where(.a, #b) p::before")).toBe(2);
  expect(weight(".a > li:nth-child(2n + 1)")).toBe(201);
});
