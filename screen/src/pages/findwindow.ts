import { get } from "../api";
import { hodScannerView } from "../scanner/hodview";
import { h, clear } from "../ui";
import { openWindow, params, setParams, symbolParam, type WindowPlace } from "../windows";
import { watchPanel } from "./workspace";

const CLOCK_MS = 60_000;

/** Find: the watchlist over the scanner's alerts. A symbol picked in either shows in the windows linked with this one. */
export function findPage(root: HTMLElement, place: WindowPlace) {
  let shown = symbolParam(params().get("symbol")) ?? "";
  const list = Number(params().get("list") ?? NaN);
  const watch = watchPanel({
    list: Number.isInteger(list) && list > 0 ? list : null,
    symbol: () => shown,
    pick: (s) => alerts.selectSymbol(s),
    onList: (id) => setParams({ list: String(id) }),
    find: true,
  });
  const host = h("div", { class: "find-alerts" });
  clear(root, h("div", { class: "find-page" }, watch.el, host));
  const alerts = hodScannerView(host, {
    initialSymbol: shown || undefined,
    onOpenClassic: (s) => openWindow(`/scanner?tab=classic${s ? `&symbol=${encodeURIComponent(s)}` : ""}`),
    find: {
      more: place.more,
      picked: (s) => {
        shown = s;
        setParams({ symbol: s });
        watch.redraw();
      },
    },
  });

  const clock = async () => {
    const r = await get("/api/clock");
    if (r.status === 200) window.dispatchEvent(new CustomEvent("station:clock", { detail: r.data }));
  };
  void clock();
  const timer = setInterval(() => {
    if (host.isConnected) return document.hidden ? undefined : void clock();
    clearInterval(timer);
    alerts.stop();
    watch.stop();
  }, CLOCK_MS);
}
