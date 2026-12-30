import { afterEach, describe, expect, it, vi } from "vitest";
import { toggle } from "../src/toggle";

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

describe("the one switch", () => {
  it("is a small switch with its label beside it and the word ON or OFF", () => {
    const t = toggle({ name: "X news", label: "X", on: true });
    const b = t.querySelector('[role="switch"]')!;
    expect(b.getAttribute("aria-checked")).toBe("true");
    expect(b.textContent).toBe("ON");
    expect(b.className).toBe("onoff on");
    expect(t.querySelector(".tgl-label")?.textContent).toBe("X");
    expect(toggle({ name: "X", on: false }).querySelector("button")?.textContent).toBe("OFF");
  });

  it("a real-money switch says REAL and is marked", () => {
    const t = toggle({ name: "S", label: "S", on: true, real: true });
    expect(t.querySelector("button")?.className).toBe("onoff on real");
    expect(t.querySelector(".tgl-real")?.textContent).toBe("REAL");
  });

  it("is no wider than its contents in the stylesheet", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    expect(css).toMatch(/button\.onoff \{[^}]*width: auto/);
    expect(css).toMatch(/button\.onoff\.on\.real \{[^}]*var\(--red\)/);
  });

  it("Alpaca's switch confirms before turning on and the same toggle turns it off", async () => {
    let on = false;
    const posts: any[] = [];
    vi.stubGlobal("fetch", async (_p: string, init: RequestInit = {}) => {
      if (init.method === "POST") {
        const b = JSON.parse(String(init.body));
        posts.push(b);
        on = Boolean(b.on);
      }
      return new Response(JSON.stringify({ on, src: "the paper switch row" }), { status: 200 });
    });
    const { alpacaTradingSwitch } = await import("../src/pages/alpacaticket");
    const sw = alpacaTradingSwitch();
    document.body.append(sw);
    const settle = async () => {
      for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
    };
    await settle();
    const flip = () => sw.querySelector('[role="switch"]') as HTMLButtonElement;
    expect(flip().textContent).toBe("OFF");
    flip().click();
    expect(posts).toHaveLength(0);
    ([...sw.querySelectorAll("button")].find((b) => b.textContent === "Yes, turn on") as HTMLButtonElement).click();
    await settle();
    expect(posts).toEqual([{ on: true, confirm: true }]);
    expect(flip().textContent).toBe("ON");
    flip().click();
    await settle();
    expect(posts.pop()).toEqual({ on: false });
  });
});
