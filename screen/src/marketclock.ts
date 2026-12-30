import { get } from "./api";
import { clear, h } from "./ui";

const time = h("b", {});
const words = h("span", {});
const el = h("span", { class: "clock dim" });

/** "NY OPEN · closes 4:00 PM" as "Open, closes 4:00 PM". */
export function clockWords(said: string): string {
  const s = said.replace(/^NY /, "").replace(" · ", ", ").replace("regular ", "").replace(/^[A-Z][A-Z -]+/, (w) => w[0] + w.slice(1).toLowerCase());
  return s;
}

window.addEventListener("station:clock", (e) => {
  const c = (e as CustomEvent).detail;
  if (!c) return;
  clear(words, clockWords(String(c.words ?? "")));
  el.title = `${c.ny_day} · New York`;
});

let timer: ReturnType<typeof setInterval> | undefined;
function tick(first: boolean) {
  if (!first && !el.isConnected) return clearInterval(timer);
  const now = new Date().toLocaleTimeString("en-US", { timeZone: "America/New_York", hour: "numeric", minute: "2-digit" });
  if (time.textContent === now && !first) return;
  clear(time, now);
  if (document.hidden) return;
  void get("/api/clock").then((r) => r.status === 200 && window.dispatchEvent(new CustomEvent("station:clock", { detail: r.data })));
}

/** New York's time, and whether the market is open, read each minute. */
export function marketClock(...after: HTMLElement[]): HTMLElement {
  clear(el, time, " ", words, ...after);
  clearInterval(timer);
  timer = setInterval(() => tick(false), 2_000);
  tick(true);
  return el;
}
