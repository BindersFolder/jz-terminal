import datetime as dt
import pathlib
import sys

import pandas as pd
import yaml
import yfinance as yf

ROOT = pathlib.Path(__file__).resolve().parent.parent
COLUMNS = ["Open", "High", "Low", "Close", "Volume"]


def load_settings():
    with open(ROOT / "config" / "research.yaml") as f:
        return yaml.safe_load(f)


def download(ticker, start, end):
    if ticker.endswith("=F"):
        sys.exit(f"{ticker}: futures data is never downloaded in this project")
    # yfinance treats end as exclusive, so pass the day after the last date.
    raw = yf.download(
        ticker,
        start=start.isoformat(),
        end=(end + dt.timedelta(days=1)).isoformat(),
        interval="1d",
        auto_adjust=True,
        actions=False,
        progress=False,
        multi_level_index=False,
    )
    if raw is None or raw.empty:
        sys.exit(f"{ticker}: Yahoo returned no bars")
    df = raw[COLUMNS].copy()
    df.index = pd.to_datetime(df.index).tz_localize(None).normalize()
    bad = df[COLUMNS[:4]].isna().any(axis=1) | (df[COLUMNS[:4]] <= 0).any(axis=1)
    if bad.any():
        print(f"{ticker}: dropped {int(bad.sum())} rows with empty or non-positive prices")
        df = df[~bad]
    df = df[(df.index.date >= start) & (df.index.date <= end)]
    df = df.reset_index(names="date")
    df.columns = ["date", "open", "high", "low", "close", "volume"]
    df.insert(0, "ticker", ticker)
    df["date"] = df["date"].dt.date
    df["volume"] = df["volume"].fillna(0).astype("float64")
    return df


def report(df, tickers):
    etfs = [t for t in tickers if t != "BTC-USD"]
    etf_days = set(df[df.ticker.isin(etfs)].date)
    print(f"{'ticker':8} {'rows':>5} {'first':>11} {'last':>11} {'missing':>8}  missing dates")
    for t in tickers:
        d = df[df.ticker == t].date
        days = set(d)
        first, last = min(days), max(days)
        if t == "BTC-USD":
            expected = {first + dt.timedelta(days=i) for i in range((last - first).days + 1)}
        else:
            expected = {x for x in etf_days if first <= x <= last}
        missing = sorted(expected - days)
        shown = ", ".join(x.isoformat() for x in missing[:5]) + (" ..." if len(missing) > 5 else "")
        print(f"{t:8} {len(d):5d} {first} {last} {len(missing):8d}  {shown}")


def main():
    s = load_settings()
    start, end = s["data"]["start"], s["data"]["end"]
    tickers = list(s["study_tickers"])
    for t in s.get("bot1", {}).get("trade_as", {}).values():
        if t not in tickers:
            tickers.append(t)
    path = ROOT / s["data"]["file"]

    existing = pd.read_parquet(path) if path.exists() else None
    have = set(existing.ticker) if existing is not None else set()
    frames = [existing] if existing is not None else []
    for t in tickers:
        if t in have:
            continue
        frames.append(download(t, start, end))
        print(f"{t}: downloaded")
    df = pd.concat(frames, ignore_index=True).sort_values(["ticker", "date"])
    if df.duplicated(["ticker", "date"]).any():
        sys.exit("duplicate ticker and date rows")
    path.parent.mkdir(parents=True, exist_ok=True)
    df.to_parquet(path, index=False)
    print(f"\n{path.relative_to(ROOT)}: {len(df)} rows, {df.ticker.nunique()} tickers\n")
    report(df, tickers)


if __name__ == "__main__":
    main()
