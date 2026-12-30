import { get, post, errorOf } from "./api";
import { h, clear, note, panelHint } from "./ui";
import { toggle } from "./toggle";

export function kalshiEventCapCard(): HTMLElement {
  const host = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  const sec = panelHint(
    "Kalshi event cap",
    "When on, a new BUY is refused if positions at cost, resting buy orders, and this order's maximum cost exceed the cap across one event. Demo and Live have separate settings. Sales and cancels are never blocked.",
    host,
    msg,
  );
  const site = h(
    "select",
    { "aria-label": "Kalshi event cap site" },
    h("option", { value: "demo" }, "Demo"),
    h("option", { value: "live" }, "Live"),
  ) as HTMLSelectElement;
  let on = false;
  let sw: HTMLElement;
  const flip = () => {
    const b = sw.querySelector("button")!;
    b.className = `onoff ${on ? "on" : "off"}`;
    b.setAttribute("aria-checked", String(on));
    b.querySelector(".word")!.textContent = on ? "ON" : "OFF";
  };
  sw = toggle({
    name: "Kalshi event cap",
    label: "Kalshi event cap",
    on,
    onToggle: () => {
      on = !on;
      flip();
    },
  });
  const max = h("input", {
    "aria-label": "Max dollars per Kalshi event",
    inputmode: "decimal",
    autocomplete: "off",
    value: "50",
  }) as HTMLInputElement;
  const source = h("p", { class: "dim small" });
  const form = h(
    "form",
    { class: "ticket" },
    h("div", { class: "row" }, sw, h("label", {}, "Site ", site)),
    h("label", { class: "row" }, "Max $ per event ", max),
    source,
    h("button", { type: "submit", class: "primary" }, "Save"),
  ) as HTMLFormElement;
  const read = async () => {
    const wanted = site.value;
    const r = await get(`/api/setup/kalshi/event-cap?site=${wanted}`);
    if (wanted !== site.value) return;
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    on = r.data.on === true;
    max.value = String((r.data.max_cents ?? 5000) / 100);
    source.textContent = String(r.data.src ?? "");
    flip();
    clear(msg);
  };
  site.addEventListener("change", () => void read());
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const r = await post("/api/setup/kalshi/event-cap", {
      site: site.value,
      on,
      max: Number(max.value),
    });
    clear(msg, note(errorOf(r) ?? "Saved.", errorOf(r) ? "bad" : "good"));
  });
  clear(host, form);
  void read();
  return sec;
}
