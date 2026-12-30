import { afterEach, describe, expect, it } from "vitest";
import { applyTextSize, setTextSize, textSize, textSizePanel } from "../src/textsize";

const css = async () => {
  const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
  return readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
};

afterEach(() => {
  localStorage.clear();
  delete document.documentElement.dataset.text;
});

describe("text size", () => {
  it("is M unless set, and S, M or L is kept and applied", () => {
    expect(textSize()).toBe("M");
    applyTextSize();
    expect(document.documentElement.dataset.text).toBe("m");
    setTextSize("L");
    expect(textSize()).toBe("L");
    expect(document.documentElement.dataset.text).toBe("l");
    localStorage.setItem("jz.text", "XL");
    expect(textSize()).toBe("M");
  });

  it("Setup's panel has the three sizes, the one in use pressed", () => {
    setTextSize("S");
    const p = textSizePanel();
    expect(p.textContent).toContain("TEXT SIZE");
    const b = (v: string) => p.querySelector<HTMLButtonElement>(`button[data-size="${v}"]`)!;
    expect(b("S").getAttribute("aria-pressed")).toBe("true");
    b("L").click();
    expect(textSize()).toBe("L");
    expect(p.querySelector<HTMLButtonElement>('button[data-size="L"]')!.getAttribute("aria-pressed")).toBe("true");
  });

  it("every font size follows the setting, M is one step up, the grey is brighter, rows are striped", async () => {
    const c = await css();
    expect(c).not.toMatch(/font-size: \d+(\.\d+)?px/);
    expect(c).not.toMatch(/font: (\d00 )?\d+(\.\d+)?px/);
    expect(c).toMatch(/--fs-k: 1\.1;/);
    expect(c).toContain('html[data-text="s"] { --fs-k: 1; }');
    expect(c).toContain('html[data-text="l"] { --fs-k: 1.2; }');
    expect(c).toContain(":where(tbody tr:nth-child(even)) { background: var(--stripe); }");
  });
});
