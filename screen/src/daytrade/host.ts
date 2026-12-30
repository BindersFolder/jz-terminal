import { errorOf, getWithin, READ_MS, type Reply } from "../api";
import { alpacaStatus, moomooStatus, schwabStatus, webullStatus, type AlpacaStatus, type SchwabStatus, type WebullStatus } from "../chart";
import { listAddon } from "../nav";
import { switchAnswer } from "../orderreq";
import { BUCKETS, forgetReads, openBuckets, type BucketId } from "./buckets";
import type { Tile, TileOpts } from "./tile";

export const OFF_WORDS = "The day-trade screen is off: switch it on in Setup.";

/** Said by a tile that held a Preview when the screen's switch was not read as on. */
const HELD_ENDS = "what was previewed is ended and was not sent. Preview again.";

/** The screen's switch: null when read as on; else why not, and so: what that came to. */
export function gateWhy(r: Reply, so = "nothing previewed."): string | null {
  if (r.status === 404) return OFF_WORDS;
  const err = errorOf(r as any);
  if (err) return `The day-trade screen could not be read (${err}): ${so}`;
  // The same strict reading as every ticket switch: on: true alone, with nothing else saying otherwise.
  if (switchAnswer(r) !== true) return `The day-trade screen could not be read as on: ${so}`;
  return null;
}

/** The screen is off or not there. Any other answer that is not on may be read as on the next time. */
export const readOff = (r: Reply): boolean => r.status === 404 || switchAnswer(r) === false;

export interface HostOpts {
  tiles: () => Tile[];
  /** The page is done, or no longer shown. */
  over: () => boolean;
  /** The screen was read as off. */
  shut: () => void;
  /** Other accounts are on now: the tiles are made again. changed: those whose switch reads otherwise than before; notRead: those whose switch could not be read before. */
  remake: (changed: BucketId[], notRead: BucketId[]) => void;
}

export interface TileHost {
  /** What every tile of the page is given. */
  forTile: Required<Pick<TileOpts, "open" | "unread" | "schwab" | "webull" | "moomoo" | "alpaca" | "gate" | "notOn">>;
  /** Every switch read again; asked for once a minute. */
  again(): Promise<void>;
}

/** What a page of day-trade tiles keeps for them: the screen's switch, each account's, and what their charts may read from. */
export async function tileHost(o: HostOpts): Promise<TileHost> {
  forgetReads();
  const first = await openBuckets();
  let open: BucketId[] = first.open;
  // Switches not read yet: their tiles say so, not that they are off.
  let unread: BucketId[] = first.unread;
  let status: Promise<SchwabStatus> | null = null;
  let wbStatus: Promise<WebullStatus | undefined> | null = null;
  let mmStatus: Promise<WebullStatus | undefined> | null = null;
  let alStatus: Promise<AlpacaStatus | undefined> | null = null;

  return {
    forTile: {
      open: () => open,
      unread: () => unread,
      schwab: () => (status ??= schwabStatus()),
      webull: () => (wbStatus ??= typeof webullStatus === "function" ? webullStatus() : Promise.resolve(undefined)),
      moomoo: () => (mmStatus ??= typeof moomooStatus === "function" ? moomooStatus() : Promise.resolve(undefined)),
      alpaca: () => (alStatus ??= typeof alpacaStatus === "function" ? alpacaStatus() : Promise.resolve(undefined)),
      // The switch, read again: off ends every tile and its Previews; only on: true lets a Preview go.
      gate: async () => {
        const r = await getWithin("/api/daytrade", READ_MS);
        if (r.status === 404) {
          listAddon("/daytrade", false);
          o.shut();
        }
        // Not read as on: every tile's Previews end, not only the one that asked.
        const ends = gateWhy(r, HELD_ENDS);
        if (ends) for (const t of o.tiles()) t.drop(ends);
        return gateWhy(r);
      },
      // Taken as not read until the next minute's read says otherwise.
      notOn: (b) => {
        if (!unread.includes(b)) unread = [...unread, b];
        for (const t of o.tiles()) t.check();
      },
    },
    async again() {
      const g = await getWithin("/api/daytrade", READ_MS);
      if (g.status === 404) {
        listAddon("/daytrade", false);
        return o.shut();
      }
      if (o.over()) return;
      // The screen's switch not read as on: the tiles stay, and what they hold ends; the next Preview reads it again.
      const ends = gateWhy(g, HELD_ENDS);
      if (ends) {
        for (const t of o.tiles()) t.drop(ends);
        return;
      }
      // As it was before this read: one read as off is taken as not read (notOn) until the rest are read.
      const before = unread;
      // A ticket's switch that could not be read keeps what the tiles show, but nothing there acts until it is read as on again.
      const now = await openBuckets();
      if (o.over()) return;
      const next = now.open.concat(open.filter((b) => now.unread.includes(b)));
      const shown = (b: BucketId, on: BucketId[], u: BucketId[]) => (on.includes(b) ? "on" : u.includes(b) ? "not read" : "off");
      const changed = BUCKETS.map((b) => b.id).filter((b) => shown(b, next, now.unread) !== shown(b, open, before));
      open = next;
      unread = now.unread;
      if (changed.length) return o.remake(changed, before);
      for (const t of o.tiles()) t.check();
    },
  };
}
