import { DAY_TRADE } from "../boxes";
import { daytradePage, loadKept } from "../daytrade/page";
import { DAY_LINKS, dayDesk, params, rememberLinkSymbol, setParams } from "../windows";
import { workspace } from "./workspace";

const CARRIED = "daytrade.desk.v1";

/** The first three stocks of the older tiles, once. */
export function carryStocks() {
  try {
    if (localStorage.getItem(CARRIED)) return;
    const had = [...new Set(loadKept().tiles.map((t) => t.symbol).filter((s) => s))];
    const rest = ["SPY", "QQQ", "NVDA"].filter((s) => !had.includes(s));
    DAY_LINKS.forEach((l, i) => rememberLinkSymbol(l, had[i] ?? rest.shift()!));
    localStorage.setItem(CARRIED, "1");
  } catch {
    // Without storage each opens on the page's own stock.
  }
}

/** Day trade: three stocks in Trade's own panels. Its older tiles stay at "?tiles=1". */
export function dayDeskPage(root: HTMLElement) {
  if (!dayDesk()) return daytradePage(root);
  carryStocks();
  if (!params().get("layout")) setParams({ layout: DAY_TRADE });
  return workspace(root);
}
