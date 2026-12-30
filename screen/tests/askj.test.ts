import { afterEach, describe, expect, it, vi } from "vitest";

const base = { ready: true, spent_today: 0, cap: 25, cap_reached: false, spent_src: "table claude_usage", tool_calls: [], drafts: [], tools: { read: [], scan: [], write: [] }, coming: [] };

afterEach(() => vi.unstubAllGlobals());

describe("ASKJ's intro", () => {
  it("an empty chat, and one right after NEW CHAT, shows the logo with the prompt box below it; a message brings the normal layout", async () => {
    const { claudeView } = await import("../src/claude");
    let messages: any[] = [{ id: 1, role: "user", text: "hi", status: "done" }, { id: 2, role: "assistant", text: "Hello.", status: "done", gear: "quick", model: "claude-opus-5-5", cost_usd: 0.01 }];
    vi.stubGlobal("fetch", async (path: string) => {
      if (path === "/api/claude/new") messages = [];
      if (path === "/api/claude/send") return new Response(JSON.stringify({ ok: true }), { status: 200 });
      return new Response(JSON.stringify({ ...base, messages, live: null }), { status: 200 });
    });
    const v = claudeView();
    document.body.append(v.strip, v.el);
    await v.refresh();
    expect(v.el.classList.contains("empty")).toBe(false);
    (v.strip.querySelector("button:last-child") as HTMLButtonElement).click();
    await new Promise((r) => setTimeout(r, 0));
    await v.refresh();
    expect(v.el.classList.contains("empty")).toBe(true);
    const img = v.el.querySelector(".cintro img") as HTMLImageElement;
    expect(img.getAttribute("src")).toBe("/askj-logo.svg");
    expect(img.getAttribute("width")).toBe("110");
    expect(v.el.querySelector(".cintro")!.textContent).toBe("");
    const kids = [...v.el.children];
    expect(kids.indexOf(v.el.querySelector(".cintro")!)).toBeLessThan(kids.indexOf(v.el.querySelector("form.cform")!));
    expect((v.el.querySelector("textarea") as HTMLTextAreaElement).placeholder).toBe("Ask anything · /help");
    await v.ask("how is gold?");
    expect(v.el.classList.contains("empty")).toBe(false);
    v.el.remove();
    v.strip.remove();
  });
  it("in a short pane the logo shrinks to fit or is left out; the status note and the prompt box stay", async () => {
    const { claudeView, introWidth } = await import("../src/claude");
    expect(introWidth(500)).toBe(110);
    expect(introWidth(70)).toBe(60);
    expect(introWidth(55)).toBeNull();
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ ...base, ready: false, not_ready_words: "Claude is not set up.", messages: [], live: null }), { status: 200 }));
    const height = (el: Element, px: number, prop = "offsetHeight") => Object.defineProperty(el, prop, { configurable: true, get: () => px });
    const v = claudeView();
    const pane = document.createElement("div");
    pane.className = "wp-body";
    pane.append(v.el);
    document.body.append(pane);
    height(v.el.querySelector("form.cform")!, 48);
    height(v.el.querySelector(".cfoot")!, 20);
    let paneHeight = 130;
    height(pane, 0, "clientHeight");
    Object.defineProperty(pane, "clientHeight", { configurable: true, get: () => paneHeight });
    const statusEl = [...v.el.children][3] as HTMLElement;
    height(statusEl, 24);
    await v.refresh();
    const intro = v.el.querySelector(".cintro") as HTMLElement;
    const img = intro.querySelector("img") as HTMLImageElement;
    expect(v.el.classList.contains("empty")).toBe(true);
    expect(v.el.textContent).toContain("Claude is not set up.");
    expect(v.el.querySelector("form.cform textarea")).not.toBeNull();
    expect(intro.hidden).toBe(true);
    paneHeight = 170;
    await v.refresh();
    expect(intro.hidden).toBe(false);
    expect(img.style.width).toBe("67px");
    expect(pane.scrollTop).toBe(0);
    Object.defineProperty(pane, "scrollHeight", { configurable: true, get: () => 102 + Math.ceil((parseFloat(img.style.width) * 127) / 110) });
    await v.refresh();
    expect(img.style.width).toBe("51px");
    expect(intro.hidden).toBe(false);
    Object.defineProperty(pane, "scrollHeight", { configurable: true, get: () => 0 });
    paneHeight = 600;
    await v.refresh();
    expect(img.style.width).toBe("110px");
    pane.remove();
  });
  it("the logo has no AI Agent line", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const svg: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/public/askj-logo.svg`, "utf8");
    expect(svg).toContain("<svg");
    expect(svg).not.toMatch(/AI Agent/);
    expect(svg).not.toMatch(/https?:\/\/(?!www\.w3\.org)/);
  });
});

describe("which AI answered", () => {
  it("a reply from another model than the picked one says so in one line; one from the picked model has no line", async () => {
    const { msgEl } = await import("../src/claude");
    const m = { role: "assistant", text: "Hello.", status: "done", gear: "quick", model: "claude-opus-5-5", cost_usd: 0.01 };
    const said = "Answered by OpenAI · gpt-5.4 (Claude didn't answer)";
    expect(msgEl({ ...m, detail: said }).querySelector(".answered")!.textContent).toBe(said);
    expect(msgEl({ ...m, detail: "" }).querySelector(".answered")).toBeNull();
    const stopped = msgEl({ ...m, status: "stopped", detail: `Stopped. ${said}` });
    expect(stopped.querySelector(".answered")).toBeNull();
    expect(stopped.textContent!.split(said).length).toBe(2);
  });
});

describe("the screen's icons", () => {
  it("the tab and a saved home-screen icon show JZT, from files in the repo", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const root = (globalThis as any).process.cwd();
    const html: string = fs.readFileSync(`${root}/index.html`, "utf8");
    expect(html).toContain('<link rel="icon" type="image/svg+xml" href="/favicon.svg" />');
    expect(html).toContain('<link rel="apple-touch-icon" href="/apple-touch-icon.png" />');
    expect(html).not.toMatch(/href="https?:/);
    const icon: string = fs.readFileSync(`${root}/public/favicon.svg`, "utf8");
    expect(icon).toContain('aria-label="JZT"');
    expect(icon).toContain('stop-color="#05070B"');
    expect(icon).not.toContain("#0F1F3D");
    const png: Uint8Array = fs.readFileSync(`${root}/public/apple-touch-icon.png`);
    expect([...png.slice(1, 4)].map((c) => String.fromCharCode(c)).join("")).toBe("PNG");
    expect(fs.readdirSync(`${root}/public`).sort()).toEqual(["apple-touch-icon.png", "askj-logo.svg", "favicon.svg", "jz-terminal-logo.svg", "phone.webmanifest", "welcome.wasm"]);
  });
  it("the name is JZ Terminal: the title, the home-screen name and the badge", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const root = (globalThis as any).process.cwd();
    const html: string = fs.readFileSync(`${root}/index.html`, "utf8");
    expect(html).toContain("<title>JZ Terminal</title>");
    expect(html).toContain('<meta name="apple-mobile-web-app-title" content="JZ Terminal" />');
    const main: string = fs.readFileSync(`${root}/src/main.ts`, "utf8");
    expect(fs.readFileSync(`${root}/src/rail.ts`, "utf8")).toContain('h("span", { class: "brand", role: "img", "aria-label": "JZ Terminal" }, "JZ")');
    expect(main).toContain("· JZ Terminal`");
    const css: string = fs.readFileSync(`${root}/src/style.css`, "utf8");
    expect(css).toMatch(/\.brand \{[^}]*color: #000; background: var\(--orange\);/);
    expect(css).toContain("--orange: #F5821F;");
    expect(css.match(/#F5821F/gi)).toHaveLength(1);
    expect(css).toContain("--amber: #ffb000;");
  });
  it("the old name is nowhere on the screen or in what ASKJ is told and /help says", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const root = (globalThis as any).process.cwd();
    const files: string[] = ["index.html"];
    const walk = (dir: string) => {
      for (const e of fs.readdirSync(`${root}/${dir}`, { withFileTypes: true })) {
        if (e.isDirectory()) walk(`${dir}/${e.name}`);
        else if (!e.name.endsWith(".png")) files.push(`${dir}/${e.name}`);
      }
    };
    walk("src");
    walk("public");
    expect(files.length).toBeGreaterThan(20);
    for (const f of [...files, "../crates/web/src/chat.rs"]) expect(fs.readFileSync(`${root}/${f}`, "utf8"), f).not.toMatch(/jayzee|jay zee/i);
  });
});
