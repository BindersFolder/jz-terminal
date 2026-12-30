/** The program's stored words name the user: what is shown says "you". Only its own phrases, never what the user typed. */
const SAID: [RegExp, string][] = [
  [/Jeszie \(screen\)'s/g, "your"],
  [/^Jeszie \(screen\)/, "You"],
  [/Jeszie \(screen\)/g, "you"],
  [/\(Jeszie(?=[),])/g, "(you"],
  [/\bof Jeszie's own\b/g, "of your own"],
  [/\bJeszie's (answer of|word of|Reconcile|Bigdata\.com subscription)\b/g, "your $1"],
  [/\bJeszie (answered NO|allowed it for one trade|on the screen)\b/g, "you $1"],
];

/** Changes `v`, a fresh answer, in place. */
export function nameless<T>(v: T): T {
  if (typeof v === "string") return (v.includes("Jeszie") ? SAID.reduce((s, [was, now]) => s.replace(was, now), v as string) : v) as T;
  if (!v || typeof v !== "object") return v;
  const o = v as Record<string, unknown>;
  for (const k in o) {
    const was = o[k];
    if (typeof was === "string" ? was.includes("Jeszie") : typeof was === "object") o[k] = nameless(was);
  }
  return v;
}
