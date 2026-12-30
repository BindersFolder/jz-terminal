import { h } from "./ui";

export type ToggleOpts = {
  name: string;
  on: boolean;
  label?: string;
  real?: boolean;
  failing?: boolean;
  title?: string | null;
  onToggle?: () => void;
};

export function toggle(o: ToggleOpts): HTMLElement {
  const cls = ["onoff", o.on ? "on" : "off", o.failing ? "failing" : "", o.real ? "real" : ""].filter(Boolean).join(" ");
  const btn = h(
    "button",
    { type: "button", role: "switch", class: cls, "aria-checked": o.on ? "true" : "false", "aria-label": o.name, title: o.title ?? null },
    h("span", { class: "knob", "aria-hidden": "true" }),
    h("span", { class: "word" }, o.on ? "ON" : "OFF"),
  );
  if (o.onToggle) btn.addEventListener("click", o.onToggle);
  return h("span", { class: "tgl" }, o.label ? h("span", { class: "tgl-label" }, o.label) : null, btn, o.real ? h("span", { class: "tgl-real" }, "REAL") : null);
}
