import { h, panel } from "./ui";

export const TEXT_SIZES = ["S", "M", "L"] as const;
export type TextSize = (typeof TEXT_SIZES)[number];
const KEY = "jz.text";

export function textSize(): TextSize {
  let v: string | null = null;
  try {
    v = localStorage.getItem(KEY);
  } catch {
  }
  return (TEXT_SIZES as readonly string[]).includes(v ?? "") ? (v as TextSize) : "M";
}

export function applyTextSize(v: TextSize = textSize()) {
  document.documentElement.dataset.text = v.toLowerCase();
}

export function setTextSize(v: TextSize) {
  try {
    localStorage.setItem(KEY, v);
  } catch {
  }
  applyTextSize(v);
}

export function followTextSize() {
  window.addEventListener("storage", (e) => {
    if (e.key === KEY) applyTextSize();
  });
}

export function textSizePanel(): HTMLElement {
  const row = h("div", { class: "row", role: "group", "aria-label": "Text size" });
  const draw = () => {
    row.replaceChildren(
      ...TEXT_SIZES.map((v) => {
        const on = v === textSize();
        const b = h("button", { type: "button", class: `mini${on ? " on" : ""}`, "aria-pressed": String(on), "data-size": v }, v);
        b.addEventListener("click", () => {
          setTextSize(v);
          draw();
        });
        return b;
      }),
    );
  };
  draw();
  return panel("TEXT SIZE", row);
}
