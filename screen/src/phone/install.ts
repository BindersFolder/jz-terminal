import { getWithin, pageBuild, postsOnTheirWay, READ_MS } from "../api";
import { stepBusy } from "../ibkrticket";
import { optionBusy } from "../optionticket";
import { LEAVE } from "../orderreq";
import { alpacaBusy } from "../pages/alpacaticket";
import { schwabBusy } from "../pages/schwabticket";
import { webullBusy } from "../pages/webullticket";
import { clear, h } from "../ui";
import { keepPhone, leavePhone } from "./mode";

const MARK = "data-phone-app";

/** Adding the page to the Home Screen from here makes an app that opens on the phone layout. */
export function phoneHead(): void {
  if (document.head.querySelector(`[${MARK}]`)) return;
  document.head.append(
    h("link", { rel: "manifest", href: "/phone.webmanifest", [MARK]: true }),
    h("meta", { name: "apple-mobile-web-app-capable", content: "yes", [MARK]: true }),
    h("meta", { name: "mobile-web-app-capable", content: "yes", [MARK]: true }),
    h("meta", { name: "apple-mobile-web-app-status-bar-style", content: "black-translucent", [MARK]: true }),
  );
}

/** The full layout, opened without a reload, is added to a dock as before. */
export function phoneHeadOff(): void {
  for (const el of document.head.querySelectorAll(`[${MARK}]`)) el.remove();
}

/** One line over the top of the page. It takes no room, so nothing under a finger moves, and the order sheet lies over it. */
const bar = h("div", { class: "ph-bar", role: "status", hidden: true });
let told = "";
/** The program's build when it is not this page's, and the last one whose line was closed. */
let newer = "";
let closed = "";

function paint() {
  const update = newer !== "" && newer !== closed;
  bar.hidden = !told && !update;
  if (bar.hidden) return clear(bar);
  const shut = () => {
    if (told) told = "";
    else closed = newer;
    paint();
  };
  // What could not be done has the whole line to itself: closing it brings the update's back.
  clear(
    bar,
    h("span", {}, told || "JZ Terminal was updated"),
    told ? null : h("button", { type: "button", onclick: () => void reload() }, "Reload"),
    h("button", { type: "button", "aria-label": "Close", onclick: shut }, "×"),
  );
}

/** Says a line over whatever page is open, until it is closed or another page is opened. */
export function tell(words: string): void {
  told = words;
  paint();
}

const SAY = "phone.say";
/** The line for a page just opened: what the last load has to say, or that there is a new version. */
export function phoneBar(): HTMLElement {
  told = "";
  try {
    told = sessionStorage.getItem(SAY) ?? "";
    sessionStorage.removeItem(SAY);
  } catch {
    /* nothing was kept */
  }
  paint();
  if (owed) void lookForUpdate();
  return bar;
}

/** Still to be asked for: the program did not answer when the app came back, or something in front of it did. */
let owed = false;

/** The program stamps its build on every page it sends: one that is not this page's is a newer screen. */
async function lookForUpdate(): Promise<void> {
  owed = true;
  let now = "";
  try {
    const r = await fetch("/phone", { cache: "no-store" });
    if (r.ok) now = /<meta name="station-build" content="([^"]+)"/.exec(await r.text())?.[1] ?? "";
  } catch {
    return;
  }
  // Starting again, it has no stamp to show: what was known stays, and it is asked again.
  if (!now) return;
  owed = false;
  const was = newer;
  newer = pageBuild() && now !== pageBuild() ? now : "";
  if (newer !== was) paint();
}

const inView = () => !document.hidden && document.documentElement.classList.contains("phone");
document.addEventListener("visibilitychange", () => inView() && void lookForUpdate());
window.addEventListener("online", () => owed && inView() && void lookForUpdate());

const NOT = "Not loaded: ";
/** Why the page may not be given up now: an order's answer comes to this page only. */
function waiting(): string | null {
  const page = document.getElementById("page");
  const busy = stepBusy() || optionBusy() || schwabBusy() || alpacaBusy() || webullBusy();
  if (busy || page?.textContent?.includes("Sending…") || page?.querySelector(".hand-confirm button.go:disabled")) return `${NOT}an order is on its way. Wait for its answer.`;
  // Counted for any path that may be an order's: a saved watch or a Test in Setup counts too.
  if (postsOnTheirWay() > 0) return `${NOT}something you sent is not answered yet, and it may be an order. Wait for its answer.`;
  if (document.querySelector(".order-notices-safe")) return `${NOT}an order note is hidden in Stream-Safe mode. Read it first.`;
  if (document.querySelector(".order-notices")) return `${NOT}read the order notes at the top and close them first.`;
  return null;
}
const ORDER_BUTTON = /^(Preview|Send|Confirm)\b/i;

let left = false;
/**
 * Loads a page for real: this one again, or the other layout, which runs under rules of its own. Gives why not, in words.
 * The program is asked first: a Home Screen app has no way on from the browser's own error page.
 */
export async function load(path?: string, going?: () => void): Promise<string | null> {
  const why = waiting();
  if (why) return why;
  // Its answer can take a while: a page gone on with meanwhile is not taken from under the finger.
  const page = document.getElementById("page");
  const gone = new AbortController();
  let on = false;
  const seen = { capture: true, signal: gone.signal };
  for (const what of ["click", "input"]) page?.addEventListener(what, () => (on = true), seen);
  document.addEventListener("keydown", () => (on = true), seen);
  const r = await getWithin("/api/session", READ_MS);
  gone.abort();
  if (on || page !== document.getElementById("page")) return `${NOT}you had gone on with something else. Try again.`;
  if (r.status !== 200) return `${NOT}the program did not answer. Try again.`;
  const late = waiting();
  if (late) return late;
  const orders = [...document.querySelectorAll("#page button")].some((b) => ORDER_BUTTON.test(b.textContent?.trim() ?? ""));
  // The forms end what they hold, and one with a Send on its way says so in the order notes: then this page stays, drawn anew.
  window.dispatchEvent(new Event(LEAVE));
  if (waiting()) {
    window.dispatchEvent(new PopStateEvent("popstate"));
    return `${NOT}an order is on its way, see its note. Other Previews are ended.`;
  }
  try {
    if (orders) sessionStorage.setItem(SAY, "Loaded again. Any order previewed before is ended: preview again.");
  } catch {
    /* said only where the browser keeps it */
  }
  left = true;
  going?.();
  if (path === undefined) location.reload();
  else location.assign(path);
  return null;
}

async function reload() {
  tell("Loading…");
  const why = await load();
  if (why) tell(why);
}

window.addEventListener("pageshow", (e) => {
  if (!(e as PageTransitionEvent).persisted) return;
  // Brought back as it was: the window goes by the layout this page shows.
  if (document.documentElement.classList.contains("phone")) keepPhone();
  else leavePhone();
  if (!left) return;
  left = false;
  window.dispatchEvent(new PopStateEvent("popstate"));
});
