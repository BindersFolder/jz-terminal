import { h, clear, note, panelHint } from "./ui";
import { toggle } from "./toggle";
import { tapButtons, type Proof } from "./keys";
import { bare, brokerWord, liveExitsOff, liveExitsOn, readLiveExits, readPreset, savePreset, within, type ExitBroker, type ExitRow } from "./exitapi";
import { EXIT_HELP, EXIT_PRESET_EVENT, planEditor, planWords } from "./exitrow";
import { rowWhere, stockWhere } from "./exitlist";
import { askEnds, saleStays, saleWords } from "./exitoff";

/** The usual stop and target, filled in on every Alpaca and Webull stock buy, and each broker's switch for real money. */
export function exitCard(): HTMLElement {
  const host = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const sec = panelHint("Usual stop", `Fills in on every Alpaca and Webull stock buy, where you can change it or take it off. ${EXIT_HELP} With real money nothing sells by itself until that broker's switch here is on.`, host, msg, liveSwitch("alpaca"), liveSwitch("webull"));
  void (async () => {
    const r = await readPreset();
    if (!r.ok) return clear(host, note(r.why, "bad"));
    const ed = planEditor({ prices: false, onChange: () => clear(msg) });
    ed.set(r.data.plan);
    const btn = h("button", { type: "submit", class: "primary" }, "Save") as HTMLButtonElement;
    const form = h("form", { class: "ticket xe-form" }, ed.el, btn);
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      const p = ed.read();
      if (p.why) return clear(msg, note(p.why, "bad"));
      btn.disabled = true;
      const a = await within(savePreset(p.plan));
      btn.disabled = false;
      if (!a.ok) return clear(msg, note(a.unsure ? `${bare(a.why)}: it may not be saved. Open this page again to see.` : a.why, "bad"));
      ed.set(a.data.plan);
      clear(msg, note(a.data.plan ? `Saved: ${planWords(a.data.plan)}.` : "Saved: no usual stop. Buys start with none.", "good"));
      window.dispatchEvent(new Event(EXIT_PRESET_EVENT));
    });
    clear(host, form);
  })();
  return sec;
}

function liveSwitch(broker: ExitBroker): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const NAME = `${brokerWord(broker)}: stops for real money`;
  const load = async () => {
    const r = await within(readLiveExits(broker));
    if (!r.ok || typeof r.data.on !== "boolean") return clear(body, note(`${NAME}: ${r.ok ? "not read" : r.why}`, "bad"), h("button", { type: "button", class: "mini", onclick: () => void load() }, "Try again"));
    if (r.data.on) return drawOn();
    drawOff();
  };

  function drawOn() {
    let asking = false;
    const ask = h("div", { class: "xl-ask", hidden: true });
    const sw = toggle({ name: NAME, label: NAME, on: true, real: true, onToggle: () => void wantOff() });
    clear(body, h("p", {}, sw), ask);
    async function wantOff() {
      if (asking) return;
      asking = true;
      clear(msg);
      // Named from a read of now: only what was named is ended.
      const r = await within(readLiveExits(broker));
      asking = false;
      if (!r.ok || !Array.isArray(r.data.open)) return clear(msg, note(`${r.ok ? "The stops that are on could not be read" : bare(r.why)}: nothing was turned off.`, "bad"));
      const open = r.data.open;
      if (!open.length) return void off([], []);
      askEnds(ask, open, { broker, mode: "live" }, (ends, selling) => void off(ends, selling));
    }
    async function off(named: ExitRow[], selling: ExitRow[]) {
      if (asking) return;
      asking = true;
      const r = await within(liveExitsOff(broker, named.map((x) => x.id)));
      asking = false;
      if (!r.ok || r.data.on !== false) clear(msg, note(`${r.ok ? "It did not turn off" : bare(r.why)}. Look at the switch and at the stops on your LIVE ticket.`, "bad"));
      else {
        const left = Array.isArray(r.data.open) ? r.data.open : selling;
        // One that began to sell since it was named was not ended.
        const ended = named.filter((x) => !left.some((l) => l.id === x.id));
        const sales = left.filter((x) => x.status === "selling");
        const rest = left.filter((x) => x.status !== "selling");
        clear(
          msg,
          note(`Off.${ended.length ? ` Ended: ${ended.map((x) => stockWhere(x)).join(", ")}.` : ""} ${sales.length ? "No new sale is sent" : "Nothing sells by itself"} with real money.`, "good"),
          sales.length ? note(`Still selling: ${sales.map((x) => saleWords(x)).join("; ")}. ${saleStays(sales.length, broker)}`, "warn") : null,
          rest.length ? note(`Still open: ${rest.map((x) => rowWhere(x)).join("; ")}. Look at them on the LIVE ticket.`, "warn") : null,
        );
      }
      await load();
    }
  }

  function drawOff() {
    const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": `Screen password for ${broker === "alpaca" ? "" : `${brokerWord(broker)} `}real-money stops` }) as HTMLInputElement;
    const on = h("button", { type: "button", class: "real" }, "Turn on") as HTMLButtonElement;
    let going = false;
    const turnOn = async (proof?: Proof) => {
      if (going) return;
      going = on.disabled = true;
      const r = await within(liveExitsOn(broker, proof ?? { password: pw.value }));
      going = on.disabled = false;
      pw.value = "";
      if (!r.ok || r.data.on !== true) {
        clear(msg, note(r.ok ? "It did not turn on." : r.why, "bad"));
        return r.ok || r.unsure ? load() : pw.focus();
      }
      clear(msg, note("On: a LIVE buy sent with a stop or target sells by itself.", "good"));
      await load();
    };
    on.addEventListener("click", () => void turnOn());
    clear(
      body,
      h("p", {}, toggle({ name: NAME, label: NAME, on: false, real: true, onToggle: () => pw.focus() })),
      h("label", { class: "ap-pw" }, h("span", { class: "label" }, "Screen password"), pw),
      h("p", {}, on, tapButtons(`${broker}_live_exits_on`, turnOn, msg)),
    );
  }

  void load();
  return h("div", { class: "xc-live" }, body, msg);
}
