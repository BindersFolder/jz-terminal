import type { Side } from "../daytrade/tile";

/** What each tab is given. */
export interface PhoneDo {
  /** Opens a page: a tab's path, or one of the full layout's. */
  go(path: string): void;
  /** Shows a symbol in the Trade tab; with a side, its order sheet too. Nothing is sent. */
  trade(symbol: string, side?: Side): void;
  /** Gives why not, in words, when the program did not take it. */
  logout(): void | Promise<string | null>;
  /** The full layout, loaded for real; gives why not, in words. */
  full(): void | Promise<string | null>;
}

/** Draws a tab in its root and gives what ends it: its timers, reads and listeners. */
export type PhoneView = (root: HTMLElement, to: PhoneDo) => () => void;

export const SYMBOL_RE = /^[A-Z][A-Z0-9.\-]{0,11}$/;
