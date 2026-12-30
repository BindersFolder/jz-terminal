import { h } from "./ui";
import { linkOk } from "./news";

export interface Source {
  n: number;
  title: string;
  url: string;
  site: string;
}

function hostOf(url: string): string {
  try {
    return new URL(url).hostname.toLowerCase().replace(/\.$/, "");
  } catch {
    return "";
  }
}

export function siteOf(url: string): string {
  if (!/^https?:\/\//i.test(url)) return "";
  return hostOf(url)
    .replace(/^www\./, "")
    .replace(/^\[(.*)\]$/, "$1");
}

export function selfLink(url: string): boolean {
  const host = hostOf(url);
  if (!host) return true;
  const here = location.hostname.toLowerCase().replace(/\.$/, "");
  return (
    host === here ||
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".ts.net") ||
    host === "[::1]" ||
    host === "0.0.0.0" ||
    host.startsWith("127.")
  );
}

const HEAD = /^\s*\**\s*sources\s*:?\s*\**\s*$/i;
const MARK = /^(?:\[?\d{1,3}[\].)]|[-*•]\s)/;
const URL_RE = /https?:\/\/[^\s<>"')\]]+/i;

function entry(line: string, k: number): Source {
  const t = line.trim();
  const exact = /^(\d{1,3})\.\s+(.*?)\s+—\s+(https?:\/\/\S+)$/.exec(t);
  if (exact) return { n: Number(exact[1]), title: exact[2], url: exact[3], site: siteOf(exact[3]) };
  const md = /\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/.exec(t);
  const url = md ? md[2] : (URL_RE.exec(t)?.[0] ?? "");
  const num = /^\[?(\d{1,3})[\].)]/.exec(t);
  let title = md ? md[1] : url ? t.replace(url, "") : t;
  title = title
    .replace(/^\s*(?:[-*•]|\[?\d{1,3}[\].)])\s*/, "")
    .replace(/[<>()]/g, " ")
    .replace(/\s*[—–:|-]\s*$/, "")
    .replace(/^\s*[—–:|-]\s*/, "")
    .replace(/\s+/g, " ")
    .trim();
  return { n: num ? Number(num[1]) : k, title: title || siteOf(url), url, site: siteOf(url) };
}

export function splitSources(text: string): { body: string; sources: Source[] } {
  const lines = text.split("\n");
  let at = -1;
  for (let i = lines.length - 1; i >= 0; i--)
    if (HEAD.test(lines[i])) {
      at = i;
      break;
    }
  if (at < 0) return { body: text, sources: [] };
  const sources: Source[] = [];
  let byMark: boolean | null = null;
  let gap = false;
  let end = at + 1;
  for (let i = at + 1; i < lines.length; i++) {
    const t = lines[i].trim();
    if (!t) {
      gap = true;
      continue;
    }
    const address = /https?:\/\//i.test(t);
    const takes = byMark === null ? MARK.test(t) || address : byMark ? MARK.test(t) && (address || !gap) : address && !gap;
    if (!takes) break;
    if (byMark === null) byMark = MARK.test(t);
    gap = false;
    sources.push(entry(t, sources.length + 1));
    end = i + 1;
  }
  if (!sources.length) return { body: text, sources: [] };
  const before = lines.slice(0, at).join("\n").trimEnd();
  const after = lines.slice(end).join("\n").trim();
  return { body: after ? `${before}\n\n${after}` : before, sources };
}

function link(s: Source | undefined, label: string): Node {
  if (!s || !linkOk(s.url) || selfLink(s.url)) return document.createTextNode(label);
  return h("a", { href: s.url, target: "_blank", rel: "noopener noreferrer", title: s.title }, label);
}

export function citedText(body: string, sources: Source[], writing = false): Node[] {
  const byN = new Map<number, Source | undefined>();
  for (const s of sources) byN.set(s.n, byN.has(s.n) ? undefined : s);
  const out: Node[] = [];
  const re = /(?:\[\^?\d{1,3}\])+/g;
  let last = 0;
  for (let m = re.exec(body); m; m = re.exec(body)) {
    const marks = [...m[0].matchAll(/\[(\^?)(\d{1,3})\]/g)];
    const ok = marks.every(([, live, d]) => byN.has(Number(d)) || (live === "^" && writing));
    if (!ok) continue;
    if (m.index > last) out.push(document.createTextNode(body.slice(last, m.index)));
    const sup = h("sup", { class: "cite" });
    marks.forEach(([, , d], i) => {
      if (i) sup.append(",");
      sup.append(link(byN.get(Number(d)), d));
    });
    out.push(sup);
    last = m.index + m[0].length;
  }
  if (last < body.length) out.push(document.createTextNode(body.slice(last)));
  return out;
}

export function sourcesBox(sources: Source[]): HTMLElement | null {
  if (!sources.length) return null;
  const list = h(
    "ol",
    { class: "srcs", hidden: true },
    ...sources.map((s) => h("li", {}, `${s.n} `, link(s, s.title), " ", h("span", { class: "site dim" }, s.site))),
  );
  const btn = h("button", { type: "button", class: "mini srcbtn", "aria-expanded": "false" }, `SOURCES ${sources.length}`);
  btn.addEventListener("click", () => {
    list.hidden = !list.hidden;
    btn.textContent = list.hidden ? `SOURCES ${sources.length}` : "HIDE SOURCES";
    btn.setAttribute("aria-expanded", String(!list.hidden));
  });
  return h("div", { class: "csrc" }, btn, list);
}
