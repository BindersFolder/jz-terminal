import { clear, h } from "./ui";

const SENDING = "ticket.sending";
const LEFT = "ticket.left";
let streamSafe = false;
let activeBanner: { el: HTMLElement; paint: () => void } | null = null;

if (typeof window !== "undefined") {
  window.addEventListener("station:stream-safe", (e) => {
    streamSafe = Boolean((e as CustomEvent).detail);
    if (activeBanner?.el.isConnected) activeBanner.paint();
  });
}

function read(key: string): string[] {
  try {
    const v = JSON.parse(sessionStorage.getItem(key) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function write(key: string, list: string[]) {
  try {
    if (list.length) sessionStorage.setItem(key, JSON.stringify(list));
    else sessionStorage.removeItem(key);
  } catch {
  }
}

export function sendingOrder(words: string): () => void {
  write(SENDING, [...read(SENDING), words]);
  return () => {
    const list = read(SENDING);
    const i = list.indexOf(words);
    if (i >= 0) list.splice(i, 1);
    write(SENDING, list);
  };
}

const STEP = "STEP ";

export function sendingStep(words: string): () => void {
  return sendingOrder(STEP + words);
}

export function leftWords(words: string): string {
  if (words.startsWith(STEP)) return `A cancel or a price change was on its way when the page was left: ${words.slice(STEP.length)}. Look at Orders.`;
  return `An order was being sent when the page was left: ${words}. Look at Orders.`;
}

export function leftOrders(): HTMLElement | null {
  const still = read(SENDING);
  if (still.length) {
    write(LEFT, [...read(LEFT), ...still]);
    write(SENDING, []);
  }
  const left = read(LEFT);
  if (!left.length) {
    activeBanner = null;
    return null;
  }
  const line = h("div", { class: "note warn left-order", role: "status" });
  const paint = () => {
    if (streamSafe) {
      clear(line, h("div", {}, "Pending order notice hidden in Stream-Safe mode."));
      return;
    }
    clear(
      line,
      ...left.map((w) => h("div", {}, leftWords(w))),
      h("button", { type: "button", class: "quiet mini", "aria-label": "Dismiss this line", onclick: () => (write(LEFT, []), (activeBanner = null), line.remove()) }, "×"),
    );
  };
  activeBanner = { el: line, paint };
  paint();
  return line;
}
