import { accountChips } from "../chips";
import { moneyStrip } from "../money";
import { closeDetachedPopup } from "../moneyPopup";
import { clear, h } from "../ui";

export function replayCancelRefusal(pathname: string): string | null {
  return pathname === "/replay" ? "Replay is read-only: leave Replay to cancel orders." : null;
}

export function isReplayInitialSafe(pathname: string, search: string): boolean {
  if (pathname !== "/replay") return false;
  const q = new URLSearchParams(search);
  const id = Number(q.get("id"));
  return (Number.isFinite(id) && id > 0) || q.get("safe") === "1";
}

export function mountSafeSlots(
  chipsSlot: HTMLElement,
  moneySlot: HTMLElement,
  initialSafe: boolean,
  factories: { chips?: () => HTMLElement; money?: () => HTMLElement } = {},
): () => void {
  const makeChips = factories.chips ?? (() => (chipsSlot.hidden ? h("span", { hidden: true }) : accountChips()));
  const makeMoney = factories.money ?? moneyStrip;
  const applySafe = (on: boolean) => {
    if (on) {
      clear(chipsSlot);
      clear(moneySlot);
      closeDetachedPopup();
    } else {
      if (!chipsSlot.childElementCount) clear(chipsSlot, makeChips());
      if (!moneySlot.childElementCount) clear(moneySlot, makeMoney());
    }
  };
  applySafe(initialSafe);
  window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: initialSafe }));
  const onSafe = (e: Event) => applySafe(Boolean((e as CustomEvent).detail));
  window.addEventListener("station:stream-safe", onSafe);
  return () => window.removeEventListener("station:stream-safe", onSafe);
}
