import { afterEach, describe, expect, it, vi } from "vitest";

type Rule = { media: string | null; sels: string[]; decls: [string, string][]; order: number };

function parse(css: string): Rule[] {
  const out: Rule[] = [];
  let order = 0;
  const walk = (text: string, media: string | null) => {
    let i = 0;
    while (i < text.length) {
      const open = text.indexOf("{", i);
      if (open < 0) break;
      const prelude = text.slice(i, open).trim();
      if (prelude.startsWith("@")) {
        let depth = 1;
        let j = open + 1;
        for (; j < text.length && depth > 0; j++) depth += text[j] === "{" ? 1 : text[j] === "}" ? -1 : 0;
        if (prelude.startsWith("@media")) walk(text.slice(open + 1, j - 1), prelude.slice(6).trim());
        i = j;
        continue;
      }
      const close = text.indexOf("}", open);
      const decls = text
        .slice(open + 1, close)
        .split(";")
        .map((d) => d.trim())
        .filter((d) => d.includes(":"))
        .map((d) => [d.slice(0, d.indexOf(":")).trim(), d.slice(d.indexOf(":") + 1).trim()] as [string, string]);
      out.push({ media, sels: prelude.split(",").map((s) => s.trim()), decls, order: order++ });
      i = close + 1;
    }
  };
  walk(css.replace(/\/\*[\s\S]*?\*\//g, ""), null);
  return out;
}

function applies(media: string | null, w: number): boolean {
  if (media === null) return true;
  if (/prefers|print|hover|orientation|pointer: fine/.test(media)) return false;
  for (const m of media.matchAll(/min-width:\s*(\d+)px/g)) if (w < Number(m[1])) return false;
  for (const m of media.matchAll(/max-width:\s*(\d+)px/g)) if (w > Number(m[1])) return false;
  return true;
}

function specificity(sel: string): number {
  const ids = (sel.match(/#[\w-]+/g) ?? []).length;
  const cls = (sel.match(/\.[\w-]+|\[[^\]]*\]|:(?!not\b|is\b|where\b)[\w-]+/g) ?? []).length;
  const types = (sel.replace(/\[[^\]]*\]|\([^)]*\)/g, " ").match(/(^|[\s>+~])[a-z][\w-]*/g) ?? []).length;
  return ids * 10000 + cls * 100 + types;
}

function cascaded(rules: Rule[], w: number, el: Element, prop: string): string | null {
  let best: { spec: number; order: number; v: string } | null = null;
  for (const r of rules) {
    if (!applies(r.media, w)) continue;
    const d = [...r.decls].reverse().find(([p]) => p === prop);
    if (!d) continue;
    let spec = -1;
    for (const s of r.sels) {
      if (s.includes("::")) continue;
      try {
        if (el.matches(s)) spec = Math.max(spec, specificity(s));
      } catch {
      }
    }
    if (spec < 0) continue;
    if (!best || spec > best.spec || (spec === best.spec && r.order > best.order)) best = { spec, order: r.order, v: d[1] };
  }
  return best?.v ?? null;
}

function after(rules: Rule[], w: number, el: Element, prop: string): string | null {
  let v: string | null = null;
  for (const r of rules) {
    if (!applies(r.media, w)) continue;
    for (const s of r.sels) {
      if (!s.endsWith("::after")) continue;
      try {
        if (!el.matches(s.slice(0, -7))) continue;
      } catch {
        continue;
      }
      const d = [...r.decls].reverse().find(([p]) => p === prop);
      if (d) v = d[1];
    }
  }
  return v;
}

async function sheet(): Promise<Rule[]> {
  const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
  return parse(fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8"));
}

const px = (v: string | null) => (v === null ? 0 : parseFloat(v) || 0);

function reach(inset: string | null): [number, number, number, number] {
  const p = (inset ?? "0").trim().split(/\s+/).map((x) => -px(x));
  const [t, r = t, b = t, l = r] = p;
  return [t, r, b, l];
}

const PHONE = 390;
const budget = "TODAY $1.23 OF $10.00 BUDGET (12%) · LIMIT $25.00 · MONTH $4.56 OF $100";
const base = { ready: true, spent_today: 1.23, cap: 25, cap_reached: false, budget_pct: 12, budget_line: budget, spent_src: "table claude_usage", tool_calls: [], drafts: [], tools: { read: [], scan: [], write: [] }, coming: [], gears: { quick: { model: "claude-opus-5-5" }, deep: { model: "claude-fable-5-2" } }, keep_warm_minutes: 30 };
const messages = [
  { id: 1, role: "user", text: "how is gold?", status: "done" },
  { id: 2, role: "assistant", text: "Gold is up 0.4% today; GLDM_is_a_very_long_word_that_must_wrap_somewhere_on_a_phone.", status: "done", gear: "quick", model: "claude-opus-5-5", cost_usd: 0.01 },
];

async function panelWith(extra: Record<string, unknown>) {
  const { claudeView } = await import("../src/claude");
  vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ ...base, messages, live: null, ...extra }), { status: 200 }));
  const v = claudeView();
  const pane = document.createElement("div");
  pane.className = "wp-body";
  pane.append(v.el);
  document.body.append(v.strip, pane);
  await v.refresh();
  return v;
}

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

describe("the ASKJ panel on a phone (390 px)", () => {
  it("draws each ? small and in its line, never as a large black square and never over the QUICK tag; a finger still gets 44 px", async () => {
    const rules = await sheet();
    const v = await panelWith({ warm_line: "QUICK context kept ready until 10:59 · at most $0.00", warm_src: "keepwarm.rs" });
    const btns = [...v.el.querySelectorAll(".hint-btn")];
    expect(btns.length).toBeGreaterThanOrEqual(3);
    const tagBtn = v.el.querySelector(".gear .hint-btn") as HTMLElement;
    expect(tagBtn).not.toBeNull();
    for (const w of [PHONE, 1440]) {
      for (const b of btns) {
        expect(cascaded(rules, w, b, "width"), `width at ${w}`).toBe("18px");
        expect(cascaded(rules, w, b, "height"), `height at ${w}`).toBe("18px");
        expect(cascaded(rules, w, b, "min-height"), `min-height at ${w}`).toBe("0");
      }
    }
    for (const b of btns) {
      expect(cascaded(rules, PHONE, b, "position")).toBe("relative");
      expect(after(rules, PHONE, b, "inset")).not.toBeNull();
      expect(after(rules, PHONE, b, "content")).toBe('""');
      expect(after(rules, 1440, b, "inset")).toBeNull();
    }
    const tag = v.el.querySelector(".gear") as HTMLElement;
    expect(tag.firstChild?.textContent).toBe("QUICK");
    expect(cascaded(rules, PHONE, tag, "display")).toBe("inline-flex");
    const wrap = tag.querySelector(".hint") as HTMLElement;
    expect(cascaded(rules, PHONE, wrap, "position")).toBe("relative");
    expect(cascaded(rules, PHONE, wrap, "margin-left")).toBe("3px");
    expect(cascaded(rules, PHONE, tag.querySelector(".hint-tip")!, "display")).toBe("none");
  });

  it("keeps the foot's ? tap area off the budget line's ends: 44 px wide, within its own margins and the gap between lines", async () => {
    const rules = await sheet();
    const v = await panelWith({ warm_line: "QUICK context kept ready until 10:59 · at most $0.00", warm_src: "keepwarm.rs" });
    const foot = v.el.querySelector(".cfoot") as HTMLElement;
    const [spend, help] = [...foot.children] as HTMLElement[];
    expect(spend.classList.contains("cspend")).toBe(true);
    expect(spend.querySelector(".hint")).toBeNull();
    const b = help.querySelector(".hint-btn") as HTMLElement;
    const wrap = b.parentElement as HTMLElement;
    const [top, right, bottom, left] = reach(after(rules, PHONE, b, "inset"));
    expect(left).toBeLessThanOrEqual(px(cascaded(rules, PHONE, wrap, "margin-left")));
    expect(right).toBeLessThanOrEqual(px(cascaded(rules, PHONE, wrap, "margin-right")));
    expect(Math.max(top, bottom)).toBeLessThanOrEqual(px(cascaded(rules, PHONE, foot, "row-gap")));
    expect(18 + left + right).toBe(44);
  });

  it("keeps the keep-warm line's ? tap area off the line: beside it, not under its wrapped text", async () => {
    const rules = await sheet();
    const v = await panelWith({ warm_line: "DEEP context kept ready until 11:42 at most · about $0.02, at most $1.21", warm_src: "keepwarm.rs" });
    const warm = v.el.querySelector(".cwarm") as HTMLElement;
    const b = warm.querySelector(".hint-btn") as HTMLElement;
    const wrap = b.parentElement as HTMLElement;
    expect(wrap.previousElementSibling?.matches("button.num.sourced")).toBe(true);
    expect(cascaded(rules, PHONE, warm, "display")).toBe("flex");
    expect(cascaded(rules, PHONE, warm, "align-items")).toBe("flex-start");
    const [top, right, bottom, left] = reach(after(rules, PHONE, b, "inset"));
    expect(left).toBeLessThanOrEqual(px(cascaded(rules, PHONE, wrap, "margin-left")));
    expect(right).toBeLessThanOrEqual(px(cascaded(rules, PHONE, wrap, "margin-right")));
    expect(Math.max(top, bottom)).toBeLessThanOrEqual(px(cascaded(rules, PHONE, warm.parentElement!, "row-gap")));
    expect(18 + left + right).toBe(44);
  });

  it("keeps every ? in the foot off SEND and the box above it", async () => {
    const rules = await sheet();
    const v = await panelWith({ warm_line: "QUICK context kept ready until 10:59 · at most $0.00", warm_src: "keepwarm.rs" });
    const form = v.el.querySelector("form.cform") as HTMLElement;
    const foot = v.el.querySelector(".cfoot") as HTMLElement;
    expect(form.nextElementSibling).toBe(foot);
    expect(px(cascaded(rules, PHONE, form, "margin-bottom"))).toBe(0);
    const room = px(cascaded(rules, PHONE, foot, "padding-top"));
    const btns = [...foot.querySelectorAll(".hint-btn")];
    expect(btns.length).toBe(2);
    for (const b of btns) expect(reach(after(rules, PHONE, b, "inset"))[0]).toBeLessThanOrEqual(room);
  });

  it("keeps the gear tag's ? tap area inside the tag's edge and off the tag's text", async () => {
    const rules = await sheet();
    const v = await panelWith({});
    const tag = v.el.querySelector(".gear") as HTMLElement;
    const b = tag.querySelector(".hint-btn") as HTMLElement;
    const wrap = b.parentElement as HTMLElement;
    const [top, , bottom, left] = reach(after(rules, PHONE, b, "inset"));
    expect(left).toBeLessThanOrEqual(px(cascaded(rules, PHONE, wrap, "margin-left")));
    const border = px((cascaded(rules, PHONE, tag, "border") ?? "0").split(/\s+/)[0]);
    expect(Math.max(top, bottom)).toBeLessThanOrEqual(border);
    expect(wrap.nextSibling).toBeNull();
    expect(tag.nextSibling).toBeNull();
  });

  it("wraps the budget line instead of cutting it at the edge", async () => {
    const rules = await sheet();
    const v = await panelWith({});
    const line = v.el.querySelector(".cspend button.num.sourced") as HTMLElement;
    expect(line.textContent).toBe(budget);
    expect(cascaded(rules, PHONE, line, "white-space")).toBe("normal");
    expect(cascaded(rules, PHONE, line, "overflow-wrap")).toBe("anywhere");
    expect(cascaded(rules, PHONE, line, "max-width")).toBe("100%");
    const p = line.parentElement as HTMLElement;
    expect(cascaded(rules, PHONE, p, "min-width")).toBe("0");
    expect(cascaded(rules, PHONE, p.parentElement!, "flex-wrap")).toBe("wrap");
    for (let el: HTMLElement | null = line; el && el !== document.body; el = el.parentElement) {
      expect(cascaded(rules, PHONE, el, "white-space"), el.className).not.toBe("nowrap");
      expect(cascaded(rules, PHONE, el, "overflow"), el.className).not.toBe("hidden");
    }
  });

  it("keeps the composer usable: the box takes the line's room, both it and SEND are a finger high", async () => {
    const rules = await sheet();
    const v = await panelWith({});
    const form = v.el.querySelector("form.cform") as HTMLElement;
    const box = form.querySelector("textarea") as HTMLElement;
    const send = form.querySelector("button.send") as HTMLButtonElement;
    expect(cascaded(rules, PHONE, form, "display")).toBe("flex");
    expect(cascaded(rules, PHONE, box, "flex")).toBe("1");
    expect(cascaded(rules, PHONE, box, "min-width")).toBe("0");
    expect(cascaded(rules, PHONE, box, "min-height")).toBe("44px");
    expect(cascaded(rules, PHONE, send, "min-height")).toBe("44px");
    expect(send.disabled).toBe(false);
  });

  it("keeps the answer readable: its text wraps, even a long word", async () => {
    const rules = await sheet();
    const v = await panelWith({});
    const text = [...v.el.querySelectorAll(".ctext")].pop() as HTMLElement;
    expect(text.textContent).toContain("GLDM_is_a_very_long_word");
    expect(cascaded(rules, PHONE, text, "white-space")).toBe("pre-wrap");
    expect(cascaded(rules, PHONE, text, "overflow-wrap")).toBe("anywhere");
  });

  it("shows the keep-warm line with its ? only while the context is kept ready", async () => {
    let v = await panelWith({ warm_line: "DEEP context kept ready until 11:42 · at most $0.02", warm_src: "keepwarm.rs" });
    const warm = v.el.querySelector(".cwarm") as HTMLElement;
    expect(warm.querySelector("button.num.sourced")!.textContent).toBe("DEEP context kept ready until 11:42 · at most $0.02");
    expect(warm.querySelector(".hint-tip")!.textContent).toContain("QUICK and DEEP keep separate caches");
    document.body.innerHTML = "";
    v = await panelWith({ warm_line: null });
    expect(v.el.querySelector(".cwarm")!.textContent).toBe("");
  });
});
