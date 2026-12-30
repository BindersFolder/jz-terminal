import io
import pathlib
import sys

import pandas as pd
import requests
import yaml

ROOT = pathlib.Path(__file__).resolve().parent.parent
SOURCE = "https://fred.stlouisfed.org/graph/fredgraph.csv?id=VIXCLS"


def main():
    s = yaml.safe_load(open(ROOT / "config" / "research.yaml"))
    start, end = s["data"]["start"], s["data"]["end"]
    out = ROOT / "data" / "fred.parquet"
    if out.exists():
        sys.exit("data/fred.parquet already exists; it is written once")
    text = requests.get(SOURCE, headers={"User-Agent": "research-script/1.0"}, timeout=60).text
    df = pd.read_csv(io.StringIO(text))
    df.columns = ["date", "value"]
    df["value"] = pd.to_numeric(df["value"], errors="coerce")
    blank = int(df["value"].isna().sum())
    df = df.dropna()
    df["date"] = pd.to_datetime(df["date"]).dt.date
    df = df[(df.date >= start) & (df.date <= end)]
    bars = pd.DataFrame({"ticker": "VIXCLS", "date": df.date, "open": df.value, "high": df.value,
                         "low": df.value, "close": df.value, "volume": 0.0})
    bars.to_parquet(out, index=False)
    print(f"VIXCLS from {SOURCE}: {len(bars)} values, first {bars.date.min()}, last {bars.date.max()}, {blank} blank days dropped")


if __name__ == "__main__":
    main()
