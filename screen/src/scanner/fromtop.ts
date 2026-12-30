/** Keeps in `name`, on `host`, how far down the page `part` starts: what is left of the window is worked out from it in the style. */
export function fromTop(host: HTMLElement, part: HTMLElement, name: string): void {
  if (typeof ResizeObserver === "undefined") return;
  let seen = false;
  const sizes = new ResizeObserver(() => {
    if (!part.isConnected) return seen ? sizes.disconnect() : undefined;
    seen = true;
    const px = `${Math.round(part.getBoundingClientRect().top + window.scrollY)}px`;
    if (host.style.getPropertyValue(name) !== px) host.style.setProperty(name, px);
  });
  sizes.observe(document.body);
  for (const x of host.children) sizes.observe(x);
}
