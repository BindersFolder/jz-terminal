import datetime as dt
import io
import pathlib
import sys
import time

import pandas as pd
import requests
import yaml
import yfinance as yf

ROOT = pathlib.Path(__file__).resolve().parent.parent
SOURCE = "https://en.wikipedia.org/wiki/List_of_S%26P_500_companies"
COLUMNS = ["Open", "High", "Low", "Close", "Volume"]


def sp500():
    html = requests.get(SOURCE, headers={"User-Agent": "research-script/1.0"}, timeout=30).text
    table = pd.read_html(io.StringIO(html), attrs={"id": "constituents"})[0]
    # Yahoo writes class shares with a dash: BRK.B is BRK-B.
    return sorted(t.replace(".", "-") for t in table["Symbol"].astype(str))


def one(ticker, start, end):
    for attempt in range(3):
        try:
            raw = yf.download(ticker, start=start.isoformat(), end=(end + dt.timedelta(days=1)).isoformat(),
                              interval="1d", auto_adjust=True, actions=False, progress=False,
                              multi_level_index=False)
            if raw is not None and not raw.empty:
                return raw
        except Exception:
            pass
        time.sleep(2 * (attempt + 1))
    return None


def main():
    s = yaml.safe_load(open(ROOT / "config" / "research.yaml"))
    start, end = s["data"]["start"], s["data"]["end"]
    out = ROOT / "data" / "stocks.parquet"
    if out.exists():
        sys.exit("data/stocks.parquet already exists; it is written once")
    tickers = sp500()
    today = dt.date.today().isoformat()
    spy = pd.read_parquet(ROOT / "data" / "prices.parquet", columns=["ticker", "date"])
    calendar = set(spy[spy.ticker == "SPY"].date)
    kept, left_out, frames = [], [], []
    for i, t in enumerate(tickers):
        raw = one(t, start, end)
        if raw is None:
            left_out.append((t, "no bars after 3 tries"))
            continue
        df = raw[COLUMNS].copy()
        df.index = pd.to_datetime(df.index).tz_localize(None).normalize()
        df = df[(df.index.date >= start) & (df.index.date <= end)]
        if df.empty:
            left_out.append((t, "no bars in the research dates"))
            continue
        bad = df[COLUMNS[:4]].isna().any(axis=1) | (df[COLUMNS[:4]] <= 0).any(axis=1)
        if bad.any():
            left_out.append((t, f"{int(bad.sum())} bad bars"))
            continue
        days = set(df.index.date)
        first, last = min(days), max(days)
        missing = {d for d in calendar if first <= d <= last} - days
        if missing:
            left_out.append((t, f"{len(missing)} missing days"))
            continue
        df = df.reset_index(names="date")
        df.columns = ["date", "open", "high", "low", "close", "volume"]
        df.insert(0, "ticker", t)
        df["date"] = df["date"].dt.date
        df["volume"] = df["volume"].fillna(0).astype("float64")
        frames.append(df)
        kept.append((t, first, last, len(df)))
        if (i + 1) % 50 == 0:
            print(f"{i + 1} of {len(tickers)} done")
    allbars = pd.concat(frames, ignore_index=True).sort_values(["ticker", "date"])
    allbars.to_parquet(out, index=False)
    listing = ROOT / "results" / "bot1" / "04c_screener" / "stock_list.csv"
    listing.parent.mkdir(parents=True, exist_ok=True)
    rows = [{"ticker": t, "kept": True, "first": f, "last": l, "rows": n, "why_left_out": "",
             "source": SOURCE, "list_date": today} for t, f, l, n in kept]
    rows += [{"ticker": t, "kept": False, "first": "", "last": "", "rows": 0, "why_left_out": w,
              "source": SOURCE, "list_date": today} for t, w in left_out]
    pd.DataFrame(rows).sort_values("ticker").to_csv(listing, index=False)
    print(f"list: {len(tickers)} tickers from {SOURCE} on {today}")
    print(f"kept {len(kept)}, left out {len(left_out)}")
    for t, w in left_out:
        print(f"  left out {t}: {w}")
    print(f"data/stocks.parquet: {len(allbars)} rows; first date {allbars.date.min()}, last date {allbars.date.max()}")


if __name__ == "__main__":
    main()
