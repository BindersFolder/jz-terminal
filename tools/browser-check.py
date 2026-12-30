#!/usr/bin/env python3
import base64, json, shutil, socket, subprocess, sys, time, urllib.request

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

class WD:
    def __init__(self, port, width, height, touch):
        self.base = f"http://127.0.0.1:{port}"
        self.proc = subprocess.Popen(["geckodriver", "--port", str(port)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(100):
            try:
                urllib.request.urlopen(self.base + "/status", timeout=1); break
            except Exception:
                time.sleep(0.1)
        prefs = {"dom.w3c_touch_events.enabled": 1} if touch else {}
        caps = {"capabilities": {"alwaysMatch": {"browserName": "firefox", "moz:firefoxOptions": {"args": ["-headless"], "prefs": prefs}}}}
        self.sid = self.req("POST", "/session", caps)["value"]["sessionId"]
        self.s("/window/rect", {"width": width, "height": height})
    def req(self, method, path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        rq = urllib.request.Request(self.base + path, data=data, method=method, headers={"content-type": "application/json"})
        try:
            with urllib.request.urlopen(rq, timeout=60) as r:
                return json.loads(r.read())
        except urllib.error.HTTPError as e:
            return json.loads(e.read())
    def s(self, path, body=None, method="POST"):
        return self.req(method, f"/session/{self.sid}{path}", body)
    def go(self, url): self.s("/url", {"url": url})
    def js(self, script, *a): return self.s("/execute/sync", {"script": script, "args": list(a)}).get("value")
    def ajs(self, script, *a): return self.s("/execute/async", {"script": script, "args": list(a)}).get("value")
    def pointer(self, kind, moves):
        acts = []
        for i, (x, y) in enumerate(moves):
            acts.append({"type": "pointerMove", "x": int(x), "y": int(y), "origin": "viewport", "duration": 0 if i == 0 else 120})
            if i == 0:
                acts.append({"type": "pointerDown", "button": 0})
        acts.append({"type": "pointerUp", "button": 0})
        self.s("/actions", {"actions": [{"type": "pointer", "id": "p", "parameters": {"pointerType": kind}, "actions": acts}]})
    def quit(self):
        try: self.s("", method="DELETE")
        finally: self.proc.terminate()

LOGIN = """const done = arguments[arguments.length-1];
const post = (p) => fetch(p, {method:'POST', headers:{'content-type':'application/json','x-station':'1'}, body: JSON.stringify({password: arguments[0]})});
post('/api/setup/password').then(r => r.status === 409 ? post('/api/login') : r).then(r => done(r.status)).catch(e => done(String(e)));"""

def count(w): return w.js("const t=[...document.querySelectorAll('.draw-info .num.sourced')].map(e=>e.textContent.trim()).find(t=>/^\\d+ of 100 drawings$/.test(t)); return t ? t.split(' ')[0] : null")

def tool(w, name): w.js("[...document.querySelectorAll('.draw-bar button')].find(b=>b.textContent===arguments[0]).click()", name)

def layer_point(w, fx, fy):
    r = json.loads(w.js("const l=document.querySelector('.draw-layer'); l.scrollIntoView({block:'center'}); const r=l.getBoundingClientRect(); return JSON.stringify({x:r.x,y:r.y,w:r.width,h:r.height})"))
    return r["x"] + r["w"] * fx, r["y"] + r["h"] * fy

def main():
    if not (shutil.which("firefox") and shutil.which("geckodriver")):
        print("browser check: skipped (no Firefox or geckodriver here)"); return 0
    port = free_port()
    sandbox = subprocess.Popen([sys.argv[1], str(port)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    base = f"http://127.0.0.1:{port}"
    fails = []
    def check(ok, what):
        print(("ok    " if ok else "FAIL  ") + what)
        if not ok: fails.append(what)
    try:
        for _ in range(100):
            try:
                urllib.request.urlopen(base + "/api/session", timeout=1); break
            except Exception:
                time.sleep(0.1)
        for label, width, height, kind in [("desktop, mouse", 1440, 900, "mouse"), ("phone, touch", 390, 844, "touch")]:
            w = WD(free_port(), width, height, kind == "touch")
            try:
                w.go(base + "/"); w.ajs(LOGIN, "a sandbox phrase 12345"); w.go(base + "/")
                for _ in range(50):
                    if w.js("return !!document.querySelector('.draw-layer')") and count(w) is not None: break
                    time.sleep(0.2)
                start = int(count(w) or 0)
                tool(w, "Level"); time.sleep(0.2)
                w.pointer(kind, [layer_point(w, 0.5, 0.4)]); time.sleep(1.0)
                check(int(count(w) or 0) == start + 1, f"{label}: a Level is drawn and saved")
                tool(w, "Line"); time.sleep(0.2)
                a = layer_point(w, 0.3, 0.6); b = layer_point(w, 0.7, 0.3)
                w.pointer(kind, [a, ((a[0]+b[0])/2, (a[1]+b[1])/2), b]); time.sleep(1.0)
                check(int(count(w) or 0) == start + 2, f"{label}: a Line is drawn and saved")
                w.go(base + "/")
                for _ in range(50):
                    if count(w) is not None: break
                    time.sleep(0.2)
                check(int(count(w) or 0) == start + 2, f"{label}: both come back after a reload")
            finally:
                w.quit()
        w = WD(free_port(), 1440, 900, False)
        try:
            w.go(base + "/"); w.ajs(LOGIN, "a sandbox phrase 12345"); w.go(base + "/market?symbol=NOBARS")
            time.sleep(3)
            text = w.js("return document.body.textContent") or ""
            check("another session" in text, "no bars (error 162): the chart says why")
            dis = w.js("return [...document.querySelectorAll('.draw-bar button')].map(b=>b.disabled)") or []
            check(len(dis) > 0 and all(dis), "no bars: the tools show, not usable")
            w.go(base + "/market?symbol=ERR162")
            time.sleep(3)
            check(bool(w.js("return !!document.querySelector('.draw-layer')")), "error 162 on as-traded bars: the adjusted bars are charted and can be drawn on")
        finally:
            w.quit()
    finally:
        sandbox.terminate()
    print("browser check: " + ("passed" if not fails else f"{len(fails)} failed"))
    return 1 if fails else 0

if __name__ == "__main__":
    sys.exit(main())
