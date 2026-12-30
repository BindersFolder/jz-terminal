# Makes candle_bars.json, the bars the parity test feeds through both the
# detector (candlestick_detector.py) and its Rust port. Deterministic.
# Run once: python3 make_candle_bars.py > candle_bars.json
import json, random
random.seed(20261127)
B = []
p = 50.0
def bar(o, h, l, c, v):
    B.append({"o": round(o, 4), "h": round(h, 4), "l": round(l, 4), "c": round(c, 4), "v": v})
for k in range(1600):
    shape = random.random()
    o = p * (1 + random.gauss(0, 0.004))
    if shape < 0.06:          # doji family
        c = o + random.choice([0, 0.001, -0.001]) * p
        h = max(o, c) + random.choice([0.0, 0.002, 0.02]) * p
        l = min(o, c) - random.choice([0.0, 0.002, 0.02]) * p
    elif shape < 0.12:        # long lower or upper shadow
        c = o + random.gauss(0, 0.002) * p
        if random.random() < 0.5:
            h = max(o, c) + 0.001 * p; l = min(o, c) - 0.02 * p
        else:
            h = max(o, c) + 0.02 * p; l = min(o, c) - 0.001 * p
    elif shape < 0.14:        # a flat bar (no range)
        o = c = h = l = p
    else:
        c = o * (1 + random.gauss(0, 0.015))
        h = max(o, c) * (1 + abs(random.gauss(0, 0.004)))
        l = min(o, c) * (1 - abs(random.gauss(0, 0.004)))
    v = 0 if random.random() < 0.01 else random.choice([random.randint(1000, 5000), random.randint(5000, 40000)])
    bar(o, h, l, c, v)
    p = c
# Ties for the rounding: closes exactly 1/8, 3/8 of a 21-bar range, and a
# volume exactly 1.125 times the average.
for k in range(21):
    bar(100, 108, 100, 104, 1000)
bar(101, 101, 100, 101, 1125)   # range 100..108, close 101: pos 0.125
bar(103, 104, 102, 103, 1000)   # close 103: pos 0.375
print(json.dumps(B))
