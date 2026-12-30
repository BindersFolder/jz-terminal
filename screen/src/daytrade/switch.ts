import { get, post, errorOf } from "../api";
import { h, clear, note, num, panelHint } from "../ui";
import { toggle } from "../toggle";
import { listAddon } from "../nav";
import { switchAnswer } from "../orderreq";

export const SWITCH = "/api/setup/daytrade";
const HELP =
  "The Day trade page: 1 to 8 tiles, each with its own chart, quote, account (Alpaca or Webull, paper or LIVE; not Schwab yet) and BUY / SELL through that account's own ticket. Off after install; on or off is one tap. Off, the page is not listed and its gate (/api/daytrade) answers 404: an open page ends its tiles at its next Preview or its next read of the gate, about once a minute (later in a sleeping tab); a Preview already held can be sent until then, with every ticket check.";

/** The Setup switch for the day-trade screen add-on. */
export function daytradeSwitch(): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const load = async () => {
    const r = await get(SWITCH);
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    // Not read as on or off: said so, never shown as off.
    const read = switchAnswer(r);
    if (read === null) return clear(body, note("The day-trade switch could not be read: reload to try again.", "warn"));
    const on = read;
    listAddon("/daytrade", on);
    clear(
      body,
      h(
        "p",
        {},
        toggle({
          name: "Day-trade screen",
          label: "Day-trade screen",
          on,
          onToggle: async () => {
            const r1 = await post(SWITCH, { on: !on });
            const e1 = errorOf(r1);
            const now = e1 ? null : switchAnswer(r1);
            clear(
              msg,
              e1
                ? note(e1, "bad")
                : now === null
                  ? note("The answer did not say on or off: it is read again below.", "warn")
                  : note(now ? "The day-trade screen is on: Day trade is in PAGES." : "The day-trade screen is off.", "good"),
            );
            await load();
          },
        }),
        " ",
        on ? h("a", { href: "/daytrade", "data-nav": "1" }, "Open") : null,
      ),
      h("p", { class: "small" }, num(on ? "On" : "Off", r.data.src)),
    );
  };
  void load();
  return panelHint("Day-trade screen", HELP, body, msg);
}
