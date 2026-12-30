import csv
import pathlib
import re
import sys
from collections import Counter

import requests
import yaml
from bs4 import BeautifulSoup

ROOT = pathlib.Path(__file__).resolve().parent.parent
BASE = "https://www.federalreserve.gov"
PAGES = [
    BASE + "/monetarypolicy/fomccalendars.htm",
    BASE + "/monetarypolicy/fomchistorical2020.htm",
]
H = {"User-Agent": "research-script/1.0"}


def statement(url):
    r = requests.get(url, headers=H, timeout=30)
    r.encoding = "utf-8"
    soup = BeautifulSoup(r.text, "lxml")
    title = soup.find("h3", class_="title") or soup.find("title")
    if not title or "FOMC statement" not in title.get_text():
        return None
    art = soup.find("div", id="article")
    paras = [p.get_text(" ", strip=True) for p in art.find_all("p")]
    body = []
    for p in paras:
        if p.startswith("Implementation Note") or p.startswith("For media inquiries"):
            break
        if p.startswith("For release at") or re.fullmatch(r"[A-Z][a-z]+ \d{1,2}, \d{4}", p):
            continue
        if p:
            body.append(p)
    return "\n\n".join(body)


def main():
    s = yaml.safe_load(open(ROOT / "config" / "research.yaml"))
    first, last = s["windows"]["training"]["start"], s["windows"]["gate_test"]["end"]
    out = ROOT / "data" / "fed"
    out.mkdir(parents=True, exist_ok=True)
    dates = set()
    for page in PAGES:
        html = requests.get(page, headers=H, timeout=30).text
        dates |= set(re.findall(r"/newsevents/pressreleases/monetary(\d{8})a\.htm", html))
    dates = sorted(dates)
    iso = lambda d: f"{d[:4]}-{d[4:6]}-{d[6:]}"
    inside = [d for d in dates if first.isoformat() <= iso(d) <= last.isoformat()]
    before = [d for d in dates if iso(d) < first.isoformat()]
    rows = []
    for d in ([before[-1]] if before else []) + inside:
        url = f"{BASE}/newsevents/pressreleases/monetary{d}a.htm"
        text = statement(url)
        if text is None:
            print(f"{iso(d)}: not an FOMC statement, skipped")
            continue
        (out / f"{iso(d)}.txt").write_text(text + "\n")
        rows.append({"date": iso(d), "url": url, "role": "previous only" if iso(d) < first.isoformat() else "replay"})
    with open(out / "sources.csv", "w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=["date", "url", "role"])
        w.writeheader()
        w.writerows(rows)
    for y, n in sorted(Counter(r["date"][:4] for r in rows).items()):
        print(f"{y}: {n}")
    print(f"{len(rows)} statements; replayed {sum(r['role'] == 'replay' for r in rows)}")
    if not rows:
        sys.exit("no statements found")


if __name__ == "__main__":
    main()
