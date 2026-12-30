import { describe, expect, it } from "vitest";
import { PAGES, FKEYS, SCANNER_KEY, fkeyPath, keyFor } from "../src/nav";
import { pagesList } from "../src/pagesmenu";
import { parseCommand } from "../src/command";

describe("finding the scanner", () => {
  it("the list of pages in the top bar's \"⋯\" has every page, the Scanner with F10", () => {
    const links = [...pagesList().querySelectorAll("a")];
    expect(links.map((a) => a.getAttribute("href")).sort()).toEqual(PAGES.map((p) => p.path).sort());
    const sc = links.find((a) => a.getAttribute("href") === "/scanner")!;
    expect(sc.textContent).toContain("Scanner");
    expect(sc.textContent).toContain("F10");
    expect(sc.dataset.nav).toBe("1");
  });
  it("F10 opens the Scanner and is not a second key on the left", () => {
    expect(fkeyPath("F10")).toBe("/scanner");
    expect(keyFor("/scanner")).toBe("F10");
    expect(SCANNER_KEY.label).toBe("SCANNER");
    expect(FKEYS.map((f) => f.key)).not.toContain("F10");
    expect(fkeyPath("F9")).toBe("/research");
  });
  it("the rail's Scan icon and the group's tabs have the Scanner on its F-key, and the rail's foot has Windows", async () => {
    const { pageRail, pageTabs } = await import("../src/rail");
    const scan = pageRail("/").querySelector<HTMLAnchorElement>('a[href="/scanner"]')!;
    expect(scan.textContent).toBe("Scan");
    expect(scan.getAttribute("aria-keyshortcuts")).toBe("F10");
    const tab = pageTabs("/watches").querySelector<HTMLAnchorElement>('a[href="/scanner"]')!;
    expect(tab.textContent).toBe("Scanner");
    expect(tab.getAttribute("aria-keyshortcuts")).toBe("F10");
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const src = readFileSync(`${(globalThis as any).process.cwd()}/src/main.ts`, "utf8") as string;
    expect(src.slice(src.indexOf("function railWindows"))).toContain("windowsMenu()");
    expect(src).toContain('moreSection("Pages", pagesList())');
  });
  it("typing scanner opens the Scanner", () => {
    expect(parseCommand("scanner")).toEqual({ kind: "page", path: "/scanner" });
    expect(parseCommand("Scanner")).toEqual({ kind: "page", path: "/scanner" });
  });
});
