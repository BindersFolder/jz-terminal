import { get, errorOf } from "../api";
import { nyTime, shares } from "../fmt";
import { h, num, panel, note, clear } from "../ui";

export async function logs(root: HTMLElement) {
  clear(root, note("Reading…"));
  const r = await get("/api/logs");
  const err = errorOf(r);
  if (err) return clear(root, note(err, "bad"));
  const d = r.data;
  const reportsOf = (prefix: string) => d.reports.filter((x: any) => x.name.startsWith(prefix));
  const report = (x: any) => h("details", {}, h("summary", {}, num(x.name, x.src), h("span", { class: "dim" }, ` ${nyTime(x.modified)}`)), h("pre", {}, x.text));
  const none = h("p", { class: "dim" }, "None yet.");
  const others = d.reports.filter((x: any) => !/^(morning_check|evening|pre_open)/.test(x.name));
  clear(
    root,
    panel(
      "Runs",
      d.runs.length
        ? h("ul", { class: "log" }, ...d.runs.map((x: any) => h("li", {}, num(x.key, x.src ?? d.runs_src), h("span", { class: "dim" }, ` done ${nyTime(x.done_at)}`))))
        : none.cloneNode(true),
    ),
    panel("Morning checks", ...reportsOf("morning_check").map(report), reportsOf("morning_check").length ? null : none.cloneNode(true)),
    panel("Evening reports", ...reportsOf("evening").map(report), reportsOf("evening").length ? null : none.cloneNode(true)),
    panel("Pre-open runs", ...reportsOf("pre_open").map(report), reportsOf("pre_open").length ? null : none.cloneNode(true)),
    panel(
      "Skips",
      d.skips.length
        ? h(
            "ul",
            { class: "log" },
            ...d.skips.map((x: any) =>
              h("li", {}, h("span", { class: "dim" }, nyTime(x.created_at), " "), num(x.order_ref, x.src), ` ${x.side} ${shares(x.shares)} ${x.symbol}: `, h("strong", { class: "warn" }, x.reason), ` ${x.detail}`),
            ),
          )
        : none.cloneNode(true),
    ),
    panel(
      "Alerts",
      d.alerts.length
        ? h(
            "ul",
            { class: "log" },
            ...d.alerts.map((x: any) =>
              h("li", {}, h("span", { class: "dim" }, nyTime(x.created_at), " "), num(x.kind === "alert" ? "sent" : "not sent", x.src, x.kind === "alert" ? "" : "warn"), ` ${x.strategy}: ${x.text}`),
            ),
          )
        : none.cloneNode(true),
    ),
    panel(
      "Other notes",
      d.notes.length
        ? h("ul", { class: "log" }, ...d.notes.map((x: any) => h("li", {}, h("span", { class: "dim" }, nyTime(x.created_at), " "), num(x.kind, x.src), ` ${x.strategy}: ${x.text}`)))
        : none.cloneNode(true),
    ),
    panel(
      "Changes",
      d.changes.length
        ? h(
            "ul",
            { class: "log" },
            ...d.changes.map((c: any) =>
              h("li", {}, h("span", { class: "dim" }, nyTime(c.created_at), " "), num(c.what, c.src), ` ${c.by}: `, c.before ? `${c.before} → ` : "", c.after),
            ),
          )
        : none.cloneNode(true),
    ),
    panel("Other reports", ...others.map(report), others.length ? null : none.cloneNode(true)),
  );
}
