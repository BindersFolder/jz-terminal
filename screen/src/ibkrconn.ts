import { h, clear } from "./ui";

export function ibkrConn(status: Promise<any>): HTMLElement {
  const conn = h("span", { class: "conn" }, "IBKR …");
  let off = false;
  const showOff = () => clear(conn, h("span", { class: "dim" }, "IBKR OFF"));
  const fromStatus = (s: any) => {
    off = s.ibkr_off === true;
    if (off) return showOff();
    clear(
      conn,
      "IBKR ",
      s.paper_account
        ? h("button", { type: "button", class: "num sourced", "data-src": s.paper_account_src }, "● CONNECTED")
        : h("span", { class: "down", title: s.paper_account_problem ?? "" }, "○ NOT ANSWERING"),
    );
  };
  status.then((r) => fromStatus(r.data ?? {}));
  window.addEventListener("station:setup-status", (e) => {
    const s = (e as CustomEvent).detail;
    if (s) fromStatus(s);
  });
  window.addEventListener("station:conn", (e) => {
    const c = (e as CustomEvent).detail;
    if (!c) return;
    if (typeof c.ibkr_off === "boolean") off = c.ibkr_off;
    if (off) return showOff();
    if (c.checking) return;
    clear(
      conn,
      "IBKR ",
      c.ok
        ? h("button", { type: "button", class: "num sourced", "data-src": c.src }, "● CONNECTED")
        : h("span", { class: "down", title: c.problem ?? "" }, "○ NOT ANSWERING"),
    );
  });
  return conn;
}
