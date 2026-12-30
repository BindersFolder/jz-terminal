# Runs Jeszie's detector (candlestick_detector.py, verbatim) over every bar
# of a bars file and prints, per bar, its hits and its context, unrounded
# beside rounded. The parity test compares this with the Rust port.
import importlib.util, json, sys, os
here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("det", os.path.join(here, "candlestick_detector.py"))
det = importlib.util.module_from_spec(spec); spec.loader.exec_module(det)
B = json.load(open(sys.argv[1]))
out = []
for i in range(len(B)):
    ctx = det.context(B, i)
    w = B[max(0, i - 21 + 1): i + 1]; lo = min(b['l'] for b in w); hi = max(b['h'] for b in w)
    pos = (B[i]['c'] - lo) / (hi - lo) if hi > lo else 0.5
    prev = [b['v'] for b in B[max(0, i - 10): i]]
    rel = B[i]['v'] / (sum(prev) / len(prev)) if prev and sum(prev) else None
    # Every number as Python's own repr, so the other side reads it exactly.
    r = lambda x: None if x is None else repr(float(x))
    out.append({"bar": [r(B[i][k]) for k in "ohlcv"], "hits": [list(h) for h in det.detect(B, i)], "zone": ctx["zone"],
                "range_pos": r(ctx["range_pos"]), "rel_volume": r(ctx["rel_volume"]), "pos_raw": r(pos), "rel_raw": r(rel)})
print(json.dumps(out))
