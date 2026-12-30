# From Jeszie's candlestick-scanner skill. One fixed set of definitions; port these exactly.
# Bars oldest -> newest, each {'o','h','l','c','v'}.
# detect(B, i) returns [(pattern, bias)] for patterns that COMPLETE on bar i.
def parts(b):
    rng = b['h'] - b['l']; body = abs(b['c'] - b['o'])
    return rng, body, b['h'] - max(b['o'], b['c']), min(b['o'], b['c']) - b['l']

def detect(B, i):
    hits = []
    if i < 8: return hits
    b0, b1, b2 = B[i], B[i-1], B[i-2]
    r, body, up, lo = parts(b0); r1, body1, _, _ = parts(b1); r2, body2, _, _ = parts(b2)
    if r <= 0: return hits
    green = lambda b: b['c'] > b['o']; red = lambda b: b['c'] < b['o']
    # prior move is measured on the bar just before the pattern's first candle (n = pattern length)
    fell = lambda n: B[i-n]['c'] < B[i-n-5]['c']; rose = lambda n: B[i-n]['c'] > B[i-n-5]['c']
    small = 0.1*r < body <= 0.35*r
    if body <= 0.1*r:
        if lo >= 0.6*r and up <= 0.1*r: hits.append(('Dragonfly Doji', 'bullish'))
        elif up >= 0.6*r and lo <= 0.1*r: hits.append(('Gravestone Doji', 'bearish'))
        else: hits.append(('Doji', 'neutral'))
    elif small and lo >= 2*body and up <= 0.15*r and (fell(1) or rose(1)):
        hits.append(('Hammer', 'bullish') if fell(1) else ('Hanging Man', 'bearish'))
    elif small and up >= 2*body and lo <= 0.15*r and (fell(1) or rose(1)):
        hits.append(('Inverted Hammer', 'bullish') if fell(1) else ('Shooting Star', 'bearish'))
    elif body <= 0.3*r and up >= body and lo >= body:
        hits.append(('Spinning Top', 'neutral'))
    if red(b1) and green(b0) and b0['o'] <= b1['c'] and b0['c'] >= b1['o'] and body > body1 and fell(2):
        hits.append(('Bullish Engulfing', 'bullish'))
    if green(b1) and red(b0) and b0['o'] >= b1['c'] and b0['c'] <= b1['o'] and body > body1 and rose(2):
        hits.append(('Bearish Engulfing', 'bearish'))
    long1 = r1 > 0 and body1 >= 0.6*r1
    if long1 and red(b1) and green(b0) and b0['o'] >= b1['c'] and b0['c'] <= b1['o'] and body <= 0.5*body1 and fell(2):
        hits.append(('Bullish Harami', 'bullish'))
    if long1 and green(b1) and red(b0) and b0['o'] <= b1['c'] and b0['c'] >= b1['o'] and body <= 0.5*body1 and rose(2):
        hits.append(('Bearish Harami', 'bearish'))
    long2 = r2 > 0 and body2 >= 0.6*r2; mid2 = (b2['o'] + b2['c'])/2; small1 = r1 > 0 and body1 <= 0.3*r1
    if long2 and red(b2) and small1 and max(b1['o'], b1['c']) < mid2 and green(b0) and b0['c'] > mid2 and fell(3):
        hits.append(('Morning Star', 'bullish'))
    if long2 and green(b2) and small1 and min(b1['o'], b1['c']) > mid2 and red(b0) and b0['c'] < mid2 and rose(3):
        hits.append(('Evening Star', 'bearish'))
    def soldier(b, p):
        rr, bd, u, _ = parts(b)
        return green(b) and rr > 0 and bd >= 0.5*rr and u <= 0.25*rr and b['c'] > p['c'] and p['o'] <= b['o'] <= p['c']
    def crow(b, p):
        rr, bd, _, l = parts(b)
        return red(b) and rr > 0 and bd >= 0.5*rr and l <= 0.25*rr and b['c'] < p['c'] and p['c'] <= b['o'] <= p['o']
    if green(b2) and long2 and soldier(b1, b2) and soldier(b0, b1): hits.append(('Three White Soldiers', 'bullish'))
    if red(b2) and long2 and crow(b1, b2) and crow(b0, b1): hits.append(('Three Black Crows', 'bearish'))
    return hits

def context(B, i, look=21):
    w = B[max(0, i-look+1): i+1]; lo = min(b['l'] for b in w); hi = max(b['h'] for b in w)
    pos = (B[i]['c'] - lo) / (hi - lo) if hi > lo else 0.5      # where the close sits in the 21-bar range
    prev = [b['v'] for b in B[max(0, i-10): i]]                 # the 10 bars before this one
    return {'zone': 'low' if pos <= 0.25 else 'high' if pos >= 0.75 else 'mid', 'range_pos': round(pos, 2),
            'rel_volume': round(B[i]['v'] / (sum(prev)/len(prev)), 2) if prev and sum(prev) else None}

# Rules of use: default run is the 14 directional patterns (Doji and Spinning Top only when asked).
# Scan the last COMPLETED bar unless asked for the forming one, and say which.
# Report: ticker, pattern, bias, bar date, open, high, low, close, zone, relative volume.
# Hits in position first: bullish in the low zone, bearish in the high zone. A hit is a fact, never a buy or sell call.
# Volume spike (from the volume-spike-scanner skill): a session's volume divided by the average of the 10 sessions before it;
# default threshold 2x; a spike shows attention, not direction; use the last completed session and say so.
