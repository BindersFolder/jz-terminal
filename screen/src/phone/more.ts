import "./accounts.css";
import { listedPages } from "../nav";
import { noticeCount, openLog } from "../notices";
import { clear, h } from "../ui";
import { load, tell } from "./install";
import { phonePath } from "./mode";
import type { PhoneView } from "./views";

/** In the list's order, each page in a few words. */
const WORDS: [string, string][] = [
  ["/options", "Chain, strikes and the options ticket"],
  ["/ticket", "The full order form"],
  ["/market", "Look up a stock, fund, future or coin"],
  ["/inplay", "The stocks AskJ watches, and your position"],
  ["/bots", "Your rules, what they watch and how they did"],
  ["/news", "Headlines, yours and the market's"],
  ["/watches", "Price and trendline alerts"],
  ["/ideas", "What scans, watches and AskJ found"],
  ["/kalshi", "Markets, positions and limits"],
  ["/replay", "Past days played again"],
  ["/research", "Test a trading idea on past prices"],
  ["/logs", "What the program ran and skipped"],
  ["/limits", "The most each book may order"],
  ["/books", "Each book's money and positions"],
  ["/setup", "Sign-in, brokers, data and alerts"],
  ["/strategies", "Each bot's mode and rules"],
  ["/fills", "Enter a fill the program missed"],
];

export const LOGOUT_ASKS_MS = 4_000;

export const moreView: PhoneView = (root, to) => {
  let asking: ReturnType<typeof setTimeout> | undefined;
  const rank = (path: string) => (WORDS.findIndex(([p]) => p === path) + 1 || WORDS.length + 1);
  const row = (name: string, about: string, onclick: () => void) =>
    h("button", { type: "button", class: "ph-li ph-link", onclick }, h("b", {}, name), h("span", { class: "ph-sm ph-dim" }, about), h("span", { class: "ph-go", "aria-hidden": "true" }, "›"));

  // What could not be done is said under the rows, or over whatever page is open by then.
  const line = h("div", { class: "ph-in ph-sm bad", role: "alert", hidden: true });
  const say = (words: string) => {
    line.textContent = words;
    line.hidden = !words;
    line.scrollIntoView?.({ block: "nearest" });
  };
  const tried = async (b: HTMLButtonElement, doing: void | Promise<string | null>) => {
    say("");
    b.disabled = true;
    const why = await doing;
    b.disabled = false;
    if (why && line.isConnected) say(why);
    else if (why) tell(why);
  };

  const out = h("button", { type: "button", class: "ph-li ph-out" }, "Log out") as HTMLButtonElement;
  const calm = () => {
    clearTimeout(asking);
    asking = undefined;
    out.textContent = "Log out";
    out.classList.remove("is-asking");
  };
  out.addEventListener("click", () => {
    if (asking !== undefined) {
      calm();
      const going = to.logout();
      if (!going) return;
      out.textContent = "Logging out…";
      return void tried(out, going).then(() => (out.textContent = "Log out"));
    }
    out.textContent = "Tap again to log out";
    out.classList.add("is-asking");
    asking = setTimeout(calm, LOGOUT_ASKS_MS);
  });

  const again: HTMLButtonElement = h(
    "button",
    { type: "button", class: "ph-li", onclick: () => void tried(again, load()) },
    h("b", {}, "Reload"),
    h("span", { class: "ph-sm ph-dim" }, "Loads the newest version of JZ Terminal"),
  ) as HTMLButtonElement;
  const full: HTMLButtonElement = row("Full layout", "The desktop screen. Phone layout, at its bottom, comes back here", () => void tried(full, to.full())) as HTMLButtonElement;

  const notices = row("Notices", "What was said once, kept here", openLog);
  notices.classList.add("notices-btn");
  notices.querySelector("b")!.append(noticeCount());

  const pages = listedPages()
    .filter((p) => !phonePath(p.path).startsWith("/phone"))
    .sort((a, b) => rank(a.path) - rank(b.path));
  clear(
    root,
    h(
      "div",
      { class: "ph-stack" },
      h("h1", {}, "More"),
      h("div", { class: "ph-card" }, ...pages.map((p) => row(p.name, WORDS.find(([path]) => path === p.path)?.[1] ?? "", () => to.go(p.path)))),
      h("div", { class: "ph-card" }, notices, full, again, out, line),
    ),
  );
  return calm;
};
