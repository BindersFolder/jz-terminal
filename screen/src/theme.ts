import { h, panel } from "./ui";

export const TONES = ["black", "blue", "gray", "forest"] as const;
export type Tone = (typeof TONES)[number];

export interface ToneInfo {
  id: Tone;
  label: string;
  title: string;
  swatch: string;
  accent: string;
  chartBg: string;
}

export const TONE_LIST: ToneInfo[] = [
  { id: "black", label: "Black", title: "Black (JZ Terminal)", swatch: "#0b0b0b", accent: "#F5821F", chartBg: "#000000" },
  { id: "blue", label: "Blue", title: "Blue (JZ Charts)", swatch: "#131722", accent: "#2962ff", chartBg: "#131722" },
  { id: "gray", label: "Gray", title: "Slate Gray", swatch: "#20232a", accent: "#d9822b", chartBg: "#181a1f" },
  { id: "forest", label: "Forest", title: "Forest Green", swatch: "#111e1a", accent: "#2ea073", chartBg: "#0b1411" },
];

export const TONE_KEY = "jz.tone";
export const TONE_EVENT = "jz:tone";

export function toneInfo(t: Tone = tone()): ToneInfo {
  return TONE_LIST.find((x) => x.id === t) ?? TONE_LIST[0];
}

export function tone(): Tone {
  let v: string | null = null;
  try {
    v = localStorage.getItem(TONE_KEY);
  } catch {
  }
  return (TONES as readonly string[]).includes(v ?? "") ? (v as Tone) : "black";
}

export function toneChartBg(t: Tone = tone()): string {
  return toneInfo(t).chartBg;
}

export function applyTone(v: Tone = tone()) {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.tone = v;
  }
}

export function setTone(v: Tone) {
  try {
    localStorage.setItem(TONE_KEY, v);
  } catch {
  }
  applyTone(v);
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(TONE_EVENT, { detail: v }));
  }
}

export function followTone() {
  if (typeof window === "undefined") return;
  window.addEventListener("storage", (e) => {
    if (e.key === TONE_KEY) {
      const t = tone();
      applyTone(t);
      window.dispatchEvent(new CustomEvent(TONE_EVENT, { detail: t }));
    }
  });
}

export function tonePicker(): HTMLElement {
  const wrap = h("div", { class: "tone-picker", role: "group", "aria-label": "Color tone" });
  const draw = () => {
    const cur = tone();
    wrap.replaceChildren(
      ...TONE_LIST.map((t) => {
        const on = t.id === cur;
        const b = h("button", {
          type: "button",
          class: `tone-dot${on ? " on" : ""}`,
          "data-tone": t.id,
          "aria-pressed": String(on),
          "aria-label": `${t.label} color tone`,
          title: t.title,
        }) as HTMLButtonElement;
        b.style.background = `linear-gradient(135deg, ${t.swatch} 55%, ${t.accent} 55%)`;
        b.addEventListener("click", () => {
          setTone(t.id);
          draw();
        });
        return b;
      }),
    );
  };
  draw();
  if (typeof window !== "undefined") {
    window.addEventListener(TONE_EVENT, draw);
  }
  return wrap;
}

export function tonePanel(): HTMLElement {
  const row = h("div", { class: "row", role: "group", "aria-label": "Color tone" });
  const draw = () => {
    const cur = tone();
    row.replaceChildren(
      ...TONE_LIST.map((t) => {
        const on = t.id === cur;
        const b = h(
          "button",
          { type: "button", class: `mini${on ? " on" : ""}`, "aria-pressed": String(on), "data-tone": t.id },
          h("span", { class: "tone-chip", style: `background: linear-gradient(135deg, ${t.swatch} 55%, ${t.accent} 55%)`, "aria-hidden": "true" }),
          t.label,
        );
        b.addEventListener("click", () => {
          setTone(t.id);
          draw();
        });
        return b;
      }),
    );
  };
  draw();
  if (typeof window !== "undefined") {
    window.addEventListener(TONE_EVENT, draw);
  }
  return panel("COLOR TONE", row);
}
