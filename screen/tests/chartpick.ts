/** A chart's menus found by what they are, not by their order. */
const LIST = { size: ".cv-tf-strip .cmenu-list", type: ".cv-more .cmenu-list", ind: ".qt-ind-studio", source: ".cv-src-says" };
export type ChartMenu = keyof typeof LIST;
/** The indicators open over the whole page and go back into their chart when closed. */
export const menuList = (host: ParentNode, m: ChartMenu) => (host.querySelector(LIST[m]) ?? (m === "ind" ? document.body.querySelector(":scope > " + LIST.ind) : null)) as HTMLElement;
export const menuBtn = (host: ParentNode, m: ChartMenu) => (m === "source" ? host.querySelector(".cv-src-name") : menuList(host, m).previousElementSibling) as HTMLButtonElement;
export function pickIn(host: ParentNode, m: ChartMenu, name: string) {
  menuBtn(host, m).click();
  const b = [...menuList(host, m).querySelectorAll("button")].find((x) => x.textContent === name) as HTMLButtonElement;
  b.click();
}
/** The candle size the line under the chart shows as chosen. */
export const sizeOn = (host: ParentNode) => menuBtn(host, "size").textContent!.replace(/ ?▾/, "") || host.querySelector(".cv-tf-strip > .cv-tf-q[aria-pressed=true]")?.textContent;
export const typeOn = (host: ParentNode) => menuBtn(host, "type").textContent;
