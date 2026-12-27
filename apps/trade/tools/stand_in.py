#!/usr/bin/env python3
"""Stand-in for Alpaca and xaus.com (gold), for test builds (--features selftest, GALAXY_TRADE_TEST=<port>). Prices are invented.

stand_in.py <port> [--closed] [--no-key] [--down] [--split SYMBOL] [--shift SECONDS]
"""
import datetime as dt, json, math, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

A = sys.argv
BASE = {"AAPL": 273.4, "MSFT": 512.8, "NVDA": 201.3, "SPY": 694.1, "GOOGL": 318.0, "AMZN": 241.7, "TSLA": 455.2, "AMD": 228.9, "BRK.B": 498.0,
        "BTC/USD": 49670.0, "ETH/USD": 1584.0, "SOL/USD": 71.4, "XRP/USD": 0.9123, "DOGE/USD": 0.0712, "XAU/USD": 3637.0}
DAY = 86400
# another time than now; start the app with GALAXY_TRADE_SHIFT set to the same
SHIFT = int(A[A.index("--shift") + 1]) if "--shift" in A else 0
iso = lambda t: dt.datetime.fromtimestamp(t, dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
when = lambda s: dt.datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp()

def price(s, t):
    b, k = BASE[s], sum(map(ord, s))
    d = 8 if b < 1 else 2
    return round(b * (1 + 0.004 * math.sin(t / 700 + k) + 0.009 * math.sin(t / 5300 + k) + 0.02 * math.sin(t / 61000 + k * 2) + 0.12 * math.sin(t / 4e6 + k)), d)

def bar(s, t, n):
    p = [price(s, t + n * i / 8) for i in range(9)]
    return {"t": iso(t), "o": p[0], "h": max(p), "l": min(p), "c": p[-1], "v": 1000, "n": 9, "vw": p[4]}

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): print(self.command, self.path[:170], "key" if self.headers.get("APCA-API-KEY-ID") else "-", flush=True)
    def give(self, v, code=200):
        b = json.dumps(v).encode()
        self.send_response(code); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def gold(self, what, q, now):
        # without its weekend; the chart is 9 dollars above spot, like the futures it follows
        g = "XAU/USD"; ok = {"status": "fresh", "as_of": iso(now)}
        if what == "spot": return self.give({"xau": {"price": price(g, now // 30 * 30), "currency": "USD", "unit": "troy_oz"}, "price_as_of": iso(now // 30 * 30), "data_state": ok})
        if what == "intraday" and "--no-points" in sys.argv: return self.give({"points": [], "data_state": {"status": "unavailable"}})
        if what == "intraday": return self.give({"points": [{"t": t, "p": price(g, t)} for t in range(int(now) - int(q["hours"]) * 3600, int(now), 303)], "data_state": ok})
        if what == "history": return self.give({"points": [{"d": iso(d * DAY)[:10], "c": bar(g, d * DAY, DAY)["c"], "h": bar(g, d * DAY, DAY)["h"], "l": bar(g, d * DAY, DAY)["l"]} for d in range(int(now // DAY) - 1825, int(now // DAY) + 1) if (d + 4) % 7 not in (0, 6)], "data_state": ok})
        if what == "chart":
            n = {"1m": 60, "5m": 300, "15m": 900, "30m": 1800, "1h": 3600}[q["interval"]]; back = {"1d": 1, "5d": 7, "1mo": 30, "3mo": 91}[q["range"]] * DAY
            out = [bar(g, t, n) for t in range(int((now - back) // n * n), int(now), n)]
            return self.give({"points": [{"t": int(when(b["t"])), "o": b["o"] + 9, "h": b["h"] + 9, "l": b["l"] + 9, "c": b["c"] + 9, "v": 5} for b in out], "data_state": ok})
        self.give({"error": "?"}, 400)
    def do_GET(self):
        u = urlparse(self.path); q = {k: v[0] for k, v in parse_qs(u.query).items()}; now = time.time() + SHIFT
        coin = "crypto" in u.path
        if "--down" in A: return self.give({}, 503)
        if u.path.startswith("/api/v1/"): return self.gold(u.path[8:], q, now)
        if not coin and ("--no-key" in A or not self.headers.get("APCA-API-KEY-ID")): return self.give({"message": "forbidden."}, 401)
        syms = [s for s in q.get("symbols", "").split(",") if s in BASE]
        if u.path.endswith("/snapshots"):
            day = now // DAY * DAY
            out = {}
            for s in syms:
                p = price(s, now); t = now - 1 if coin or "--closed" not in A else now - 2 * DAY
                out[s] = {"latestTrade": {"t": iso(t), "p": p}, "latestQuote": {"t": iso(t), "bp": round(p * 0.9999, 8), "ap": round(p * 1.0001, 8)}, "minuteBar": bar(s, now // 60 * 60, 60), "dailyBar": bar(s, day, DAY), "prevDailyBar": bar(s, day - DAY, DAY)}
            return self.give({"snapshots": out} if coin else out)
        if u.path.endswith("/bars"):
            n = {"1Min": 60, "5Min": 300, "15Min": 900, "30Min": 1800, "1Hour": 3600, "2Hour": 7200, "4Hour": 14400, "1Day": DAY, "1Week": 7 * DAY}[q["timeframe"]]
            a, b = when(q["start"]), when(q["end"]); a = math.ceil(a / n) * n
            if "page_token" in q: a = int(q["page_token"])
            # like the real one: a page has at most 10,000 bars, or for steps below a day what 10,000 minutes make
            most = 10000 if n >= DAY else max(1, 600000 // n // len(syms)); left = int((b - a) // n + 1)
            return self.give({"bars": {s: [bar(s, a + i * n, n) for i in range(min(left, most))] for s in syms}, "next_page_token": str(int(a + most * n)) if left > most else None})
        if u.path == "/v1/corporate-actions":
            sp = A[A.index("--split") + 1] if "--split" in A else None
            return self.give({"corporate_actions": {"forward_splits": [{"id": "s1", "symbol": sp, "new_rate": 4, "old_rate": 1, "ex_date": q["end"]}]} if sp in syms else {}, "next_page_token": None})
        if u.path == "/v2/assets": return self.give([{"symbol": s, "name": n, "tradable": True} for s, n in [("AAPL", "Apple Inc. Common Stock"), ("BTC", "Grayscale Bitcoin Mini Trust ETF"), ("ETH", "Grayscale Ethereum Staking Mini ETF Shares"), ("BTM", "Bitcoin Depot Inc."), ("MSFT", "Microsoft Corporation Common Stock"), ("APLE", "Apple Hospitality REIT, Inc."), ("BRK.B", "Berkshire Hathaway Inc. Class B"), ("NVDA", "NVIDIA Corporation Common Stock")]])
        if u.path == "/v2/calendar":
            a, b = (dt.date.fromisoformat(q[k]) for k in ("start", "end"))
            days = [a + dt.timedelta(i) for i in range((b - a).days + 1)]
            return self.give([{"date": str(d), "open": "09:30" if "--closed" in A else "00:00", "close": "16:00" if "--closed" in A else "23:59"} for d in days if "--closed" not in A or d.weekday() < 5])
        self.give({"message": "not found"}, 404)

ThreadingHTTPServer(("127.0.0.1", int(A[1])), H).serve_forever()
