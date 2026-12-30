/** The stylesheets as a full page loads them. */
export async function styles(...files: string[]): Promise<string> {
  const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
  const read = (f: string) => readFileSync(`${(globalThis as any).process.cwd()}/src/${f}`, "utf8") as string;
  return ["style.css", "daytrade/daytrade.css", "haltlines.css", ...files].map(read).join("\n").replace(/\/\*[\s\S]*?\*\//g, "");
}

/** Splits at the commas outside brackets. */
export function parts(list: string): string[] {
  const out = [""];
  let deep = 0;
  for (const c of list) {
    if ("([".includes(c)) deep++;
    if (")]".includes(c)) deep--;
    if (c === "," && deep === 0) out.push("");
    else out[out.length - 1] += c;
  }
  return out.map((s) => s.trim()).filter(Boolean);
}

/** A selector's weight, as the browser counts it: ids, then classes, then names. */
export function weight(sel: string): number {
  let sum = 0;
  let rest = sel;
  const fn = /:(is|not|has|where)\(/;
  for (let m = fn.exec(rest); m; m = fn.exec(rest)) {
    const from = m.index + m[0].length;
    let to = from;
    for (let deep = 1; deep > 0; to++) deep += rest[to] === "(" ? 1 : rest[to] === ")" ? -1 : 0;
    if (m[1] !== "where") sum += Math.max(0, ...parts(rest.slice(from, to - 1)).map(weight));
    rest = rest.slice(0, m.index) + rest.slice(to);
  }
  rest = rest.replace(/\([^)]*\)/g, "");
  const count = (re: RegExp) => {
    const n = (rest.match(re) ?? []).length;
    rest = rest.replace(re, "");
    return n;
  };
  sum += 100 * count(/\[[^\]]*\]/g) + count(/::[\w-]+/g) + 10000 * count(/#[\w-]+/g) + 100 * count(/\.[\w-]+|:[\w-]+/g);
  return sum + count(/[a-z][\w-]*/gi);
}

/** The value that wins for one property on one element. jsdom goes by the rules' order alone. Rules for some screens only (@media) are left out. */
export function wins(css: string, el: Element, prop: string): string | null {
  let best: { w: number; v: string } | null = null;
  const plain = css.replace(/@[\w-]+[^{;]*\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, "").replace(/@import[^;]*;/g, "");
  for (const m of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const d = m[2].split(";").map((x) => /^\s*([\w-]+)\s*:\s*([\s\S]+)$/.exec(x)).filter((x) => x?.[1] === prop).pop();
    if (!d) continue;
    const big = /!important/.test(d[2]) ? 1e6 : 0;
    for (const s of parts(m[1])) {
      let hit = false;
      try {
        hit = !s.includes("::") && el.matches(s);
      } catch {
        // A selector jsdom does not know matches nothing here.
      }
      const w = hit ? weight(s) + big : -1;
      if (hit && (!best || w >= best.w)) best = { w, v: d[2].trim() };
    }
  }
  return best && (best as { v: string }).v;
}
