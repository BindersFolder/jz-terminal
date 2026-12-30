/** Where the open drawer stands: under the top bar. The page beside it makes room by itself (style.css). */
export function placeDrawer() {
  const drawer = document.querySelector<HTMLElement>(".drawer");
  if (!drawer) return;
  // Never over an order left on its way.
  const heads = [...document.querySelectorAll("header.top, .left-order")].map((e) => e.getBoundingClientRect().bottom);
  drawer.style.top = `${Math.round(Math.max(0, ...heads))}px`;
  const d = drawer.getBoundingClientRect();
  // In a narrow window it lies over the page, and the line under the candles stays in reach.
  const feet = [...document.querySelectorAll(".cv")].map((c) => c.querySelector(".cv-foot")?.getBoundingClientRect()).filter((f): f is DOMRect => !!f && f.height > 0 && f.left < d.right && f.bottom > innerHeight - 40);
  drawer.style.bottom = `${feet.length ? Math.round(innerHeight - Math.min(...feet.map((f) => f.top))) : 10}px`;
}
