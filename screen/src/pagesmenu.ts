import { h } from "./ui";
import { GROUPS, groupPages, keyFor } from "./nav";

/** Every page by name, group after group. */
export function pagesList(): HTMLElement {
  return h(
    "nav",
    { class: "pages-list", "aria-label": "All pages" },
    ...GROUPS.flatMap(groupPages).map((p) =>
      h("a", { href: p.path, "data-nav": "1", class: p.real ? "real" : "" }, p.name, h("span", { class: "k dim" }, keyFor(p.path) ?? "")),
    ),
  );
}
