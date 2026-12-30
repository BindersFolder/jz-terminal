import { afterEach, describe, expect, it, vi } from "vitest";
import { login, firstRun } from "../src/pages/setup";

afterEach(() => vi.unstubAllGlobals());

describe("The login works with a password manager", () => {
  it("has a username prefilled jeszie and the password marked current-password, in one form", async () => {
    const sent: any[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      sent.push({ path, body: JSON.parse(String(init.body ?? "{}")) });
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    });
    const root = document.createElement("div");
    document.body.append(root);
    let done = 0;
    login(root, { may_send_secrets: true }, () => done++);
    const form = root.querySelector("form")!;
    const user = form.querySelector('input[autocomplete="username"]') as HTMLInputElement;
    const pw = form.querySelector('input[type="password"]') as HTMLInputElement;
    expect(user.value).toBe("jeszie");
    expect(user.type).toBe("text");
    expect(user.name).toBe("username");
    expect(pw.getAttribute("autocomplete")).toBe("current-password");
    expect(form.querySelector('button[type="submit"]')?.textContent).toBe("Log in");
    expect(root.querySelector("h2")).toBeNull();
    expect(root.querySelector("section")?.getAttribute("aria-label")).toBe("JZ Terminal");
    expect(root.textContent).not.toContain("JZ Terminal");
    const logo = root.querySelector("img") as HTMLImageElement;
    expect(logo.getAttribute("src")).toBe("/jz-terminal-logo.svg");
    expect(logo.getAttribute("alt")).toBe("JZ Terminal");
    expect([logo.getAttribute("width"), logo.getAttribute("height")]).toEqual(["360", "112"]);
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    expect(css).toMatch(/\.login-logo \{[^}]*max-width: 100%; height: auto;/);
    expect(logo.compareDocumentPosition(form) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    pw.value = "a long screen password";
    form.dispatchEvent(new Event("submit"));
    await new Promise((r) => setTimeout(r, 0));
    expect(sent).toEqual([{ path: "/api/login", body: { username: "jeszie", password: "a long screen password" } }]);
    expect(pw.value).toBe("");
    expect(done).toBe(1);
    root.remove();
  });
  it("the set-password form marks its boxes new-password, with the username for the manager", () => {
    const root = document.createElement("div");
    firstRun(root, { may_send_secrets: true }, () => {});
    const pws = [...root.querySelectorAll('input[type="password"]')];
    expect(pws).toHaveLength(2);
    for (const p of pws) expect(p.getAttribute("autocomplete")).toBe("new-password");
    const user = root.querySelector('input[autocomplete="username"]') as HTMLInputElement;
    expect(user.value).toBe("jeszie");
    expect(user.hidden).toBe(true);
  });
});
