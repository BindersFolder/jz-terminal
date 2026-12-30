import { h, clear } from "../ui";

export type Mark = { word: string; kind: "ok" | "off" | "bad" | "warn"; why?: string };
export type Pick = { id: string; name: string; panes: (HTMLElement | null)[]; mark: (s: any) => Mark };

export function setupPick(key: string, s: any, picks: Pick[], also: { on?: (draw: () => void) => void } = {}): HTMLElement {
  let status = s;
  const stored = () => {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  };
  let current = picks.some((p) => p.id === stored()) ? (stored() as string) : picks[0].id;
  const btns = new Map<string, HTMLButtonElement>();
  const bodies = new Map<string, HTMLElement>();
  const strip = h("div", { class: "pick-strip", role: "group", "aria-label": "Choose one" });
  const draw = () => {
    clear(strip);
    for (const p of picks) {
      const m = p.mark(status);
      const b = h(
        "button",
        { type: "button", class: `pick pick-${m.kind}`, "data-pick": p.id, "aria-pressed": String(p.id === current), title: m.why ?? null },
        h("span", { class: "pick-dot", "aria-hidden": "true" }, "●"),
        h("span", { class: "pick-name" }, p.name),
        h("span", { class: "pick-word" }, m.word),
      ) as HTMLButtonElement;
      b.addEventListener("click", () => show(p.id));
      btns.set(p.id, b);
      strip.append(b);
    }
  };
  const show = (id: string) => {
    current = id;
    for (const p of picks) {
      btns.get(p.id)?.setAttribute("aria-pressed", String(p.id === id));
      const body = bodies.get(p.id);
      if (body) body.hidden = p.id !== id;
    }
    try {
      localStorage.setItem(key, id);
    } catch {
    }
  };
  for (const p of picks) bodies.set(p.id, h("div", { class: "pick-body", "data-pick-body": p.id, hidden: p.id !== current }, ...p.panes));
  const root = h("div", { class: "pick-group" }, strip, ...picks.map((p) => bodies.get(p.id)!));
  draw();
  const seen = (e: Event) => {
    if (!root.isConnected) return window.removeEventListener("station:setup-status", seen);
    status = (e as CustomEvent).detail ?? status;
    draw();
  };
  window.addEventListener("station:setup-status", seen);
  also.on?.(() => draw());
  return root;
}

const NOT_TESTED = "Test has not been run since it was saved";

export function loginMark(l: any): Mark {
  const state = l?.state ?? "not_set";
  if (state === "connected") return { word: "connected", kind: "ok" };
  if (state === "saved") return l?.why && l.why !== NOT_TESTED ? { word: "error", kind: "bad", why: String(l.why) } : { word: "not tested", kind: "warn", why: NOT_TESTED };
  return { word: "off", kind: "off" };
}
