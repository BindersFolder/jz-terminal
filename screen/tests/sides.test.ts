import { describe, expect, it } from "vitest";
import { h } from "../src/ui";
import { styles, wins } from "./csswins";

describe("BUY | SELL on every form", () => {
  it("the stylesheet fills the chosen side, green for BUY and red for SELL, outside any one page", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    const S = String.raw`:is\(\.ot-sides, \.seg\[aria-label="Side"\]\)`;
    expect(css).toMatch(new RegExp(`${S} label:has\\(input\\[value="BUY" i\\]:checked\\) \\{ background: var\\(--green\\)`));
    expect(css).toMatch(new RegExp(`${S} label:has\\(input\\[value="SELL" i\\]:checked\\) \\{ background: var\\(--red-solid\\); color: var\\(--white\\)`));
    expect(css).toMatch(/\.sides button\[data-side="buy"\]\[aria-pressed="true"\] \{ background: var\(--green\)/);
    expect(css).toMatch(/\.sides button\[data-side="sell"\]\[aria-pressed="true"\] \{ background: var\(--red-solid\); color: var\(--white\)/);
    expect(css).not.toMatch(/\.ot \.ot-sides/);
  });

  it("the side that is not chosen is an outline in its own colour, never dimmed", async () => {
    const css = await styles();
    const side = (v: string, on: boolean) => h("label", {}, h("input", { type: "radio", name: "side", value: v, checked: on }), v);
    const form = h("div", { class: "seg ot-sides", role: "radiogroup", "aria-label": "Side" }, side("BUY", true), side("SELL", false));
    const pressed = h("div", { class: "seg sides" }, h("button", { "data-side": "buy", "aria-pressed": "false" }, "BUY"), h("button", { "data-side": "sell", "aria-pressed": "true" }, "SELL"));
    document.body.append(form, pressed);
    const look = (el: Element) => ["color", "background", "border-color", "opacity"].map((p) => wins(css, el, p));
    const [buy, sell] = [...form.children];
    expect(look(buy)).toEqual(["#000", "var(--green)", "var(--green)", null]);
    expect(look(sell)).toEqual(["var(--red)", "var(--bg)", "currentColor", null]);
    expect(look(pressed.children[0])).toEqual(["var(--green)", "var(--bg)", "currentColor", null]);
    expect(look(pressed.children[1])).toEqual(["var(--white)", "var(--red-solid)", "var(--red)", null]);
  });

  it("every Side group is styled by the stylesheet, and Kalshi's buy and sell carry the shared class", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const read = (f: string) => readFileSync(`${(globalThis as any).process.cwd()}/src/${f}`, "utf8") as string;
    expect(read("pages/schwabticket.ts")).toContain('class: "seg ot-sides", role: "radiogroup", "aria-label": "Side"');
    expect(read("ibkrticket.ts")).toContain('{ class: "seg", role: "radiogroup", "aria-label": "Side" }');
    expect(read("kalshi.ts")).toContain('"seg sides"');
  });
});

describe("the inline Cancel question", () => {
  it("takes a line of its own, the full width of its row", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/\.cx\.ask, \.cx\.sending \{[^}]*display: flex; width: 100%/);
  });
});
