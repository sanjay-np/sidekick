"""The checks, the same on every desktop. Runs inside the container; results go to /out."""
import hashlib, json, os, signal, subprocess, sys, threading, time
from pathlib import Path
import numpy as np
from PIL import Image

sys.path.insert(0, os.path.dirname(__file__))
from devices import H, W, open_devices, until

RIG, PACK, BIN = os.environ["RIG"], os.environ["PACK"], os.environ["BIN"]
SMOKE = os.environ["MODE"] == "smoke"
HERE, OUT = Path(__file__).parent, Path("/out")
for name in ("DISPLAY", "WAYLAND_DISPLAY"):
    if not os.environ.get(name):
        os.environ.pop(name, None)
PATTERN = ((0xE8, 0xF0, 0xD8), (0x9A, 0xD0, 0xB0))  # as in window.py
LAYER_SHELL = RIG in ("sway", "labwc", "kwin")
# Some checks measure how soon she naps, which must not depend on the hour.
CONFIG = Path.home() / ".config/sidekick/config.toml"
CONFIG.parent.mkdir(parents=True, exist_ok=True)
CONFIG.write_text('night = "off"\n')
WINDOW_ENV = {**os.environ, "GDK_BACKEND": "x11" if RIG.startswith("x11") else "wayland"}


class Skip(Exception):
    pass


class Lines:
    """A growing file of JSON lines."""
    def __init__(self, path):
        self.path, self.items, self.at = path, [], 0

    def read(self):
        if self.path.exists():
            with open(self.path) as f:
                f.seek(self.at)
                while (line := f.readline()).endswith("\n"):
                    self.at = f.tell()
                    try:
                        self.items.append(json.loads(line))
                    except ValueError:
                        self.items.append({"event": "not-json", "text": line.strip()})
        return self.items

    def since(self, mark, **want):
        return [i for i in self.read()[mark:] if all(i.get(k) == v for k, v in want.items())]


class App:
    count = 0

    def __init__(self, *args, settings="", env={}):
        App.count += 1
        base = OUT / f"app-{App.count}"
        self.log = Lines(base.with_suffix(".log"))
        self.err = base.with_suffix(".err")
        self.args = [BIN, "--pack", PACK, "--log", "--seed", "1", *args]
        # The computer's own battery and disk must not speak in between.
        base = OUT / "config/sidekick"
        base.mkdir(parents=True, exist_ok=True)
        (base / "config.toml").write_text("battery = false\ndisk = false\n" + settings)
        env = {**os.environ, "RUST_BACKTRACE": "1", "XDG_CONFIG_HOME": str(OUT / "config"), **env}
        self.began = time.monotonic()
        self.proc = subprocess.Popen(self.args, stdout=open(self.log.path, "w"), stderr=open(self.err, "w"), env=env)

    def alive(self):
        if self.proc.poll() is not None:
            raise RuntimeError(f"the app ended with code {self.proc.returncode}: {self.err.read_text()[-600:]}")
        return True

    def wait(self, seconds, what, mark=0, **want):
        return until(lambda: self.log.since(mark, **want) or (self.alive() and None), seconds, what)[-1]

    def start_line(self):
        return self.wait(10, "the start line", event="start")

    def mark(self):
        return len(self.log.read())

    def last(self):
        return self.log.since(0, event="state")[-1]

    def state(self, name, seconds=5, mark=0):
        names = (name,) if isinstance(name, str) else name
        return until(lambda: [s for s in self.log.since(mark, event="state") if s["state"] in names] or (self.alive() and None),
                     seconds, f"state {'/'.join(names)}; states so far {self.states(mark)}")[-1]

    def states(self, mark=0):
        out = []
        for s in self.log.since(mark, event="state"):
            if not out or out[-1] != s["state"]:
                out.append(s["state"])
        return out

    def rest(self, seconds=12):
        """Wait until she stands idle, and give her last state."""
        until(lambda: self.alive() and self.log.since(0, event="state") and self.last()["state"] == "idle", seconds,
              f"idle; states so far {self.states()}")
        time.sleep(0.3)
        return self.last()

    def open_menu(self):
        """Right-click her, and give the menu's items as the app logs them."""
        x, y, w, h = self.rest()["head"]
        mark = self.mark()
        rig.click(x + w / 2, y + h / 2 + 30, "right")
        items = self.wait(3, "the menu to open", mark, event="menu", open=True)["items"]
        time.sleep(0.3)
        return items

    def stop(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
        try:
            return self.proc.wait(5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
            return "no exit within 5 s"


def tell(*words, stdin=None, code=0):
    """Run a command that talks to the running app. Gives how long it took."""
    began = time.monotonic()
    done = subprocess.run([BIN, *words], input=stdin, capture_output=True, text=True, timeout=10)
    assert done.returncode == code, f"sidekick {' '.join(words)}: exit {done.returncode}, {done.stderr.strip()}"
    return time.monotonic() - began, done


def middle(box):
    x, y, w, h = box
    return x + w / 2, y + h / 2


def seen_in(box, shot, before):
    """Share of a box that is no longer as it was."""
    x, y, w, h = (round(v) for v in box)
    assert x >= 0 and y >= 0 and x + w <= W and y + h <= H, f"{box} is not inside the screen"
    return float(changed(shot, before)[y:y + h, x:x + w].mean())


results = []


def check(key, title, run):
    began = time.monotonic()
    try:
        result, detail = "PASS", run()
    except Skip as e:
        result, detail = "SKIPPED", str(e)
    except Exception as e:  # a failed check must not stop the others
        result, detail = "FAIL", f"{type(e).__name__}: {e}" if not isinstance(e, AssertionError) else str(e)
    results.append({"check": key, "title": title, "result": result, "detail": detail or "",
                    "seconds": round(time.monotonic() - began, 1)})
    print(f"  {result:8}{key:4}{title}: {detail or ''}", flush=True)
    return result == "PASS"


def save(name, shot):
    Image.fromarray(shot).save(OUT / f"{name}.png")


def crop(name, shot, box, pad=40):
    x, y, w, h = (round(v) for v in box)
    part = shot[max(0, y - pad):y + h + pad, max(0, x - pad):x + w + pad]
    img = Image.fromarray(part)
    img.resize((img.width * 3, img.height * 3), Image.NEAREST).save(OUT / f"{name}.png")


def changed(shot, before):
    return (np.abs(shot.astype(int) - before.astype(int)) > 14).any(axis=2)


def bounds(mask):
    ys, xs = np.where(mask)
    assert len(xs), "nothing changed on the screen: she is not visible"
    return int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1


def silhouettes(height=160):
    """Her outline in every resting frame, scaled as the app scales it, both ways round."""
    pack = json.loads((Path(PACK) / "pack.json").read_text())
    out = []
    for name in ("idle", "blink", "look"):
        if not (clip := pack["clips"].get(name)):
            continue
        sheet = Image.open(Path(PACK) / clip["sheet"]).convert("RGBA").getchannel("A")
        w, h = clip["cell"]
        k = height / pack["height"]
        for i in range(clip["frames"]):
            col, row = i % clip["columns"], i // clip["columns"]
            cell = sheet.crop((col * w, row * h, col * w + w, row * h + h)).resize((round(w * k), round(h * k)), Image.BOX)
            a = np.asarray(cell) > 100
            x0, y0, x1, y1 = bounds(a)
            out += [a[y0:y1, x0:x1], a[y0:y1, x0:x1][:, ::-1]]
    return out


def overlap(mask):
    """How well what is on the screen matches her best frame, 0 to 1."""
    x0, y0, x1, y1 = bounds(mask)
    seen, best = mask[y0:y1, x0:x1], 0
    for s in silhouettes():
        h, w = max(seen.shape[0], s.shape[0]), max(seen.shape[1], s.shape[1])
        a, b = np.zeros((h, w), bool), np.zeros((h, w), bool)
        a[h - seen.shape[0]:, :seen.shape[1]] = seen
        b[h - s.shape[0]:, :s.shape[1]] = s
        best = max(best, (a & b).sum() / (a | b).sum())
    return best


class Rig:
    def __init__(self):
        self.pointer, self.shot = open_devices(RIG)
        self.window = Lines(OUT / "window.log")
        self.offset = (0, 0)

    def move(self, x, y):
        self.pointer.move(x, y)

    def click(self, x, y, button="left"):
        self.move(x, y)
        time.sleep(0.06)
        self.pointer.button(button, True)
        time.sleep(0.05)
        self.pointer.button(button, False)

    def presses(self, mark):
        return [i for i in self.window.read()[mark:] if i["kind"] == "down"]

    def self_check(self):
        """The rig must work before the app is judged by it."""
        self.proc = subprocess.Popen(["python3", str(HERE / "window.py"), str(self.window.path)], env=WINDOW_ENV,
                                     stderr=open(OUT / "window.err", "w"))
        until(lambda: any(i["kind"] == "size" and i["w"] == W and i["h"] == H for i in self.window.read()) or None, 15,
              "the test window to fill the screen")
        def pattern():
            shot = self.shot()
            if shot is None or shot.shape[:2] != (H, W):
                return None
            colours = {tuple(shot[y, x]) for y in range(10, H, 40) for x in range(10, W, 40)}
            near = lambda c: any(max(abs(int(a) - b) for a, b in zip(c, want)) <= 4 for want in PATTERN)
            return [shot] if all(map(near, colours)) else None
        until(pattern, 10, "the pattern in a screenshot")
        # A first motion lets the window meet the pointer, which some desktops only create now.
        self.move(400, 300)
        time.sleep(0.5)
        mark = len(self.window.read())
        self.click(410, 310)
        until(lambda: self.presses(mark), 5, "the test window to get a click")
        hit = self.presses(mark)[-1]
        assert abs(hit["x"] - 410) < 2 and abs(hit["y"] - 310) < 2, f"clicked at 410,310 but the window saw {hit}"
        mark = len(self.window.read())
        self.click(420, 330, "right")
        until(lambda: [p for p in self.presses(mark) if p["button"] == 3], 5, "a right click")
        # A drag, as check e needs it.
        mark = len(self.window.read())
        self.move(300, 300)
        self.pointer.button("left", True)
        for i in range(10):
            self.move(300 + i * 10, 300 - i * 10)
            time.sleep(0.02)
        self.pointer.button("left", False)
        until(lambda: [i for i in self.window.read()[mark:] if i["kind"] == "up"], 5, "the end of a drag")
        assert [i for i in self.window.read()[mark:] if i["kind"] == "move"], "no motion during a drag"
        self.move(5, 5)
        time.sleep(0.3)
        self.empty = self.shot()
        save("0-empty", self.empty)
        protocols = ""
        if not RIG.startswith("x11"):
            from devices import Wayland
            g = (self.pointer if hasattr(self.pointer, "globals") else Wayland()).globals
            (OUT / "globals.txt").write_text("\n".join(f"{k} {v[1]}" for k, v in sorted(g.items())) + "\n")
            has = lambda n: n if n in g else f"no {n}"
            protocols = "; " + ", ".join(map(has, ("zwlr_layer_shell_v1", "ext_idle_notifier_v1")))
            assert ("zwlr_layer_shell_v1" in g) == LAYER_SHELL, f"layer-shell offered: {'zwlr_layer_shell_v1' in g}"
        return "pattern seen, clicks and a drag land where they should" + protocols

    def panel(self):
        """A real panel that reserves 40 pixels at the bottom."""
        before = self.shot()
        if LAYER_SHELL:
            cmd = ["waybar", "-c", str(HERE / "waybar.json"), "-s", str(HERE / "waybar.css")]
            env = WINDOW_ENV
        else:
            cmd = ["tint2", "-c", str(HERE / "tint2rc")]
            env = {k: v for k, v in os.environ.items() if k != "WAYLAND_DISPLAY"}
        proc = subprocess.Popen(cmd, env=env, stdout=open(OUT / "panel.err", "w"), stderr=subprocess.STDOUT)
        def there():
            assert proc.poll() is None, f"the panel ended: {(OUT / 'panel.err').read_text()[-300:]}"
            m = changed(self.shot(), before)
            return m[H - 30:H - 5].mean() > 0.8 or None
        until(there, 15, "the panel to show")
        # The maximised window makes room: proof that the space is reserved.
        until(lambda: [i for i in self.window.read()[-3:] if i["kind"] == "size" and i["h"] == H - 40] or None, 8,
              f"the window to shrink above the panel; it has {[i for i in self.window.read() if i['kind'] == 'size'][-1]}")
        time.sleep(0.5)
        return proc


rig = Rig()


def main_run():
    app = App("--still")
    spot = {}

    def a():
        start = app.start_line()
        want = "wayland" if LAYER_SHELL else "x11"
        assert start["backend"] == want, f"backend {start['backend']}, expected {want}"
        assert start["area"] == [W, H], f"area {start['area']}, expected {[W, H]}"
        app.rest()
        return f"backend {start['backend']}, idle {start.get('idle')}, area {start['area']}, scale {start['scale']}"

    def b():
        s = app.rest()
        shot = rig.shot()
        save("b-standing", shot)
        crop("b-close", shot, s["box"])
        mask = changed(shot, rig.empty)
        x0, y0, x1, y1 = bounds(mask)
        bx, by, bw, bh = s["box"]
        off = max(abs(x0 - bx), abs(y0 - by), abs(x1 - bx - bw), abs(y1 - by - bh))
        like = overlap(mask)
        spot["mask"] = mask
        detail = (f"seen at {[x0, y0, x1 - x0, y1 - y0]}, box {s['box']}, feet {H - y1} px above the edge, "
                  f"outline matches her art to {like:.1%}")
        assert off <= 8, "she is not where box says: " + detail
        assert abs(H - y1) <= 3, "she does not stand on the bottom: " + detail
        assert like >= 0.95, "what surrounds her is not transparent: " + detail
        return detail

    def c():
        s = app.rest()
        mask = changed(rig.shot(), rig.empty)
        bx, by, bw, bh = (round(v) for v in s["box"])
        # Free on all sides for 5 px, yet as near to her as that allows.
        grown = mask.copy()
        for axis in (0, 1):
            grown = np.any([np.roll(grown, d, axis) for d in range(-5, 6)], axis=0)
        free = [(x, y) for y in range(by + 1, by + bh - 1) for x in range(bx + 1, bx + bw - 1) if not grown[y, x]]
        assert free, "there is no free point inside her box to click"
        cx, cy = bx + bw / 2, by + bh / 2
        x, y = min(free, key=lambda p: (p[0] - cx) ** 2 + (p[1] - cy) ** 2)
        wmark, amark = len(rig.window.read()), app.mark()
        rig.click(x, y)
        until(lambda: rig.presses(wmark), 3, f"the window below to get the click at {x},{y} (box {s['box']})")
        assert not app.log.since(amark, event="input", kind="down"), f"the app also took the click at {x},{y}"
        wmark = len(rig.window.read())
        ix, iy = round(cx), round(cy + bh * 0.15)
        rig.click(ix, iy)
        app.wait(3, f"the app to log the click at {ix},{iy}", amark, event="input", kind="down")
        time.sleep(0.3)
        assert not rig.presses(wmark), f"the click on her at {ix},{iy} went through to the window"
        return f"{x},{y} reached the window, {ix},{iy} reached her"

    def head():
        x, y, w, h = app.rest()["head"]
        return x + w / 2, y + h / 2

    def d():
        x, y = head()
        mark = app.mark()
        rig.click(x, y)
        app.state("happy", 3, mark)
        save("d-happy", rig.shot())
        app.rest()
        time.sleep(1.5)
        x, y = head()
        mark = app.mark()
        for _ in range(5):
            rig.pointer.button("left", True)
            time.sleep(0.04)
            rig.pointer.button("left", False)
            time.sleep(0.08)
        app.state("annoyed", 4, mark)
        save("d-annoyed", rig.shot())
        return f"happy, then {app.states(mark)}"

    def drag(path, name):
        """Press on her, follow path, let go. Gives the states and her last line."""
        app.rest(20)
        x, y = head()
        mark = app.mark()
        rig.move(x, y)
        rig.pointer.button("left", True)
        time.sleep(0.05)
        for px, py in path(x, y):
            rig.move(px, py)
            time.sleep(0.016)
            x, y = px, py
        app.state("held", 3, mark)
        shot = None
        if name:
            time.sleep(0.4)
            shot = rig.shot()
            save(name, shot)
        rig.pointer.button("left", False)
        if name:
            x0, y0, x1, y1 = bounds(changed(shot, rig.empty))
            assert x0 - 5 <= x <= x1 + 5 and y0 - 5 <= y <= y1 + 5, f"held at {x},{y} but seen at {[x0, y0, x1, y1]}"
        app.state("land", 8, mark)
        app.state("idle", 8, mark)
        s = app.rest()
        assert abs(s["y"] - H) <= 1 and 0 <= s["x"] <= W, f"she ended at {s['x']},{s['y']}"
        got = app.states(mark)
        order = [n for n in got if n in ("held", "thrown", "fall", "land", "idle")]
        ends = order[order.index("held"):]
        assert ends[0] == "held" and ends[1] in ("thrown", "fall") and ends[-2:] == ["land", "idle"], f"states {got}"
        return got, s

    def e():
        up, s1 = drag(lambda x, y: [(x, y - i * 8) for i in range(1, 41)], "e-held")
        flick, s2 = drag(lambda x, y: [(x - i * 2, y - i * 8) for i in range(1, 26)] +
                         [(x - 50 + i * 30, y - 200 - i * 12) for i in range(1, 9)], None)
        shot = rig.shot()
        save("e-landed", shot)
        _, _, _, y1 = bounds(changed(shot, rig.empty))
        assert abs(H - y1) <= 3, f"after the throw her feet are seen at {y1}"
        return f"lifted: {up}, x {s1['x']}; flicked: {flick}, x {s2['x']}"

    def f():
        items = app.open_menu()
        mark = app.mark()
        rig.click(*middle(items["hide"]))
        app.wait(5, "the hidden line", mark, event="hidden")
        time.sleep(0.5)
        shot = rig.shot()
        save("f-hidden", shot)
        left = int(changed(shot, rig.empty).sum())
        assert left == 0, f"{left} pixels of her are still on the screen"
        mark = app.mark()
        tell("show")
        app.state("idle", 12, mark)
        assert changed(rig.shot(), rig.empty).any(), "she is not back"
        return "gone without a trace, back when called"

    if check("a", "starts, backend, start line", a):
        check("b", "visible, on the floor, transparent", b)
        check("c", "clicks pass beside her, not on her", c)
        check("d", "head click happy, five clicks annoyed", d)
        check("e", "lift, throw, land", e)
        check("f", "hides from her menu, comes back", f)
    code = app.stop()
    print(f"          (after f: exit {code})")
    rig.move(5, 5)


def around_run():
    """The bubble, the menu, and the commands behind them."""
    out = tell("say", "nobody hears this", code=1)[1]
    rig.move(5, 5)
    app = App("--still")

    def k():
        assert "running" in out.stderr, f"not a clear message: {out.stderr!r}"
        app.start_line()
        app.rest()
        mark = app.mark()
        tell("say", "--from", "make", "--for", "0", "Build finished:", "3 warnings")
        line = app.wait(5, "the bubble", mark, event="bubble", open=True)
        assert (line["text"], line["from"]) == ("Build finished: 3 warnings", "make"), f"{line}"
        time.sleep(0.4)
        shot = rig.shot()
        save("k-bubble", shot)
        crop("k-close", shot, line["box"], 60)
        share = seen_in(line["box"], shot, rig.empty)
        assert share > 0.85, f"only {share:.0%} of the bubble's box {line['box']} is drawn"
        app.state("wave", 3, mark)
        wmark, mark = len(rig.window.read()), app.mark()
        rig.click(*middle(line["box"]))
        app.wait(3, "the bubble to close", mark, event="bubble", open=False)
        time.sleep(0.4)
        left = seen_in(line["box"], rig.shot(), rig.empty)
        assert left < 0.02, f"{left:.0%} of the bubble's box is still drawn"
        assert not rig.presses(wmark), "the click on the bubble went through to the window"
        rig.click(*middle(line["box"]))
        until(lambda: rig.presses(wmark), 3, "the window to get a click where the bubble was")
        return f"box {line['box']}, {share:.0%} drawn, closed by a click"

    def l():
        app.rest()
        mark = app.mark()
        tell("say", "--key", "a", "--for", "0", "first")
        app.wait(5, "the first note", mark, event="bubble", open=True, text="first")
        tell("say", "--key", "a", "--for", "0", "second")
        app.wait(5, "its replacement", mark, event="bubble", open=True, text="second")
        tell("unsay", "a")
        app.wait(5, "the bubble to close", mark, event="bubble", open=False)
        tell("quiet")
        mark = app.mark()
        tell("say", "--for", "1", "-", stdin="held back\n")
        time.sleep(1.5)
        assert not app.log.since(mark, event="bubble"), "a note came through while quiet"
        tell("quiet", "off")
        app.wait(8, "the note held back", mark, event="bubble", open=True, text="held back")
        app.wait(8, "it to close by itself", mark, event="bubble", open=False)
        tell("say", code=2)
        return "replaced, taken back, held while quiet, closed by itself"

    def m():
        app.rest()
        mark = app.mark()
        items = app.open_menu()
        shot = rig.shot()
        save("m-menu", shot)
        assert set(items) == {"status", "focus", "hide", "quiet", "smaller", "larger", "settings", "quit"}, f"items {list(items)}"
        for name, box in items.items():
            assert seen_in(box, shot, rig.empty) > 0.9, f"{name} at {box} is not drawn"
        rig.click(*middle(items["larger"]))
        assert app.wait(5, "her to grow", mark, event="height")["height"] == 180
        assert not app.log.since(mark, event="menu", open=False), "the menu closed on a size button"
        rig.click(*middle(items["smaller"]))
        until(lambda: app.log.since(mark, event="height")[-1]["height"] == 160 or None, 5, "her to shrink")
        # Her settings are a second page of the same menu.
        page = app.mark()
        rig.click(*middle(items["settings"]))
        settings = app.wait(3, "her settings", page, event="menu", open=True)["items"]
        assert {"activity", "breaks", "attention", "back"} <= set(settings) and "quit" not in settings, f"settings {list(settings)}"
        time.sleep(0.3)
        shot = rig.shot()
        save("m-settings", shot)
        for name, box in settings.items():
            assert seen_in(box, shot, rig.empty) > 0.9, f"{name} at {box} is not drawn"
        for _ in range(2):  # off and on again
            tuned = app.mark()
            rig.click(*middle(settings["attention"]))
            app.wait(3, "the setting to change", tuned, event="setting", name="attention")
        page = app.mark()
        rig.click(*middle(settings["back"]))
        assert set(app.wait(3, "the first page", page, event="menu", open=True)["items"]) == set(items)
        assert not app.log.since(mark, event="menu", open=False), "the menu closed on a setting"
        rig.move(5, 5)
        time.sleep(0.7)
        assert not app.log.since(mark, event="menu", open=False), "the menu closed at once"
        app.wait(4, "the menu to close by itself", mark, event="menu", open=False)
        time.sleep(0.4)
        s = app.rest()
        shot = rig.shot()
        save("m-closed", shot)
        x, y, w, h = (round(v) for v in s["box"])
        rest = changed(shot, rig.empty)
        rest[max(0, y - 8):y + h + 8, max(0, x - 8):x + w + 8] = False
        assert not rest.any(), f"{int(rest.sum())} pixels of the menu are left at {bounds(rest)}, her box {s['box']}"
        return f"items {list(items)}, grows and shrinks, has a page of settings, closes when left alone"

    def n():
        app.rest()
        mark = app.mark()
        hook = {"session_id": "s1", "cwd": "/home/rig/secret-parent/my-project", "transcript_path": "/x/y.jsonl"}
        def send(name, **more):
            took, done = tell("hook", "claude", stdin=json.dumps({**hook, "hook_event_name": name, **more}))
            assert not done.stdout and not done.stderr, f"the hook said {done.stdout!r} {done.stderr!r}"
            return took
        times = [send("UserPromptSubmit", prompt="private words"),
                 send("PermissionRequest", tool_name="Bash", tool_input={"command": "private command"}),
                 send("Notification", notification_type="permission_prompt", message="private message")]
        line = app.wait(5, "Claude's note", mark, event="bubble", open=True)
        time.sleep(0.4)
        save("n-claude", rig.shot())
        said = json.dumps(line)
        assert "my-project" in said, f"no project name in {said}"
        assert "private" not in said and "secret" not in said, f"the hook passed on too much: {said}"
        times.append(send("Stop"))
        app.wait(5, "Claude's note to go", mark, event="bubble", open=False)
        return f"\"{line['text']}\" from {line['from']}, slowest hook {max(times) * 1000:.0f} ms"

    def o():
        items = app.open_menu()
        rig.click(*middle(items["quit"]))
        until(lambda: app.proc.poll() is not None or None, 5, "her to quit")
        assert app.proc.returncode == 0, f"exit {app.proc.returncode}: {app.err.read_text()[-300:]}"
        time.sleep(0.4)
        left = int(changed(rig.shot(), rig.empty).sum())
        assert left == 0, f"{left} pixels left on the screen after quitting"
        took, _ = tell("hook", "claude", stdin='{"hook_event_name":"Stop","session_id":"s1","cwd":"/a/b"}')
        assert not list(Path(os.environ["XDG_RUNTIME_DIR"]).glob("sidekick-*.sock")), "the socket is still there"
        return f"code 0; without her the hook takes {took * 1000:.0f} ms"

    check("k", "a note opens a bubble, a click closes it", k)
    check("l", "notes replace, wait and expire", l)
    check("m", "her menu", m)
    check("n", "Claude Code's hook", n)
    check("o", "quits from her menu", o)
    app.stop()
    rig.move(5, 5)


def measure(app, seconds, prefix=""):
    """CPU and memory of the app alone, also for result.json."""
    def cpu():
        fields = Path(f"/proc/{app.proc.pid}/stat").read_text().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")

    before, t = cpu(), time.monotonic()
    time.sleep(seconds)
    used = (cpu() - before) / (time.monotonic() - t)
    rollup = dict(line.split(":") for line in Path(f"/proc/{app.proc.pid}/smaps_rollup").read_text().splitlines()[1:])
    rss, pss = (int(rollup[k].split()[0]) / 1024 for k in ("Rss", "Pss"))
    app.alive()
    numbers.update({f"{prefix}cpu_percent": round(used * 100, 2), f"{prefix}rss_mb": round(rss, 1),
                    f"{prefix}pss_mb": round(pss, 1)})
    return f"{used:.2%} of one core over {seconds} s, RSS {rss:.1f} MB, PSS {pss:.1f} MB (the app alone)"


def idle_run():
    app = App("--still")

    def j():
        app.start_line()
        app.rest()
        time.sleep(1)
        return measure(app, 20)

    def i():
        app.alive()
        began = time.monotonic()
        code = app.stop()
        assert code == 0, f"exit {code}; {app.err.read_text()[-300:]}"
        time.sleep(0.4)
        left = int(changed(rig.shot(), rig.empty).sum())
        assert left == 0, f"{left} pixels left on the screen after the exit"
        return f"code 0 after {time.monotonic() - began - 0.4:.2f} s"

    check("j", "idle CPU and memory", j)
    check("i", "SIGTERM ends it with code 0", i)
    app.stop()


def has(clip):
    if clip not in json.loads((Path(PACK) / "pack.json").read_text())["clips"]:
        raise Skip(f"no pictures of \"{clip}\"")


def touch_run():
    """Stroking her head, and shaking her."""
    app = App("--still")

    def x():
        has("pat")
        app.start_line()
        hx, hy, w, h = app.rest()["head"]
        hx, hy = hx + w / 2, hy + h / 2
        mark = app.mark()
        for i in range(24):
            rig.move(hx + (14 if i % 2 else -14), hy)
            time.sleep(0.09)
        app.state("pat", 1, mark)
        shot = rig.shot()
        save("x-pat", shot)
        assert app.last()["state"] == "pat", f"states {app.states(mark)}"
        rig.move(5, 5)
        app.state("idle", 4, mark)
        got = [name for name in app.states(mark) if name not in ("blink", "look")]
        assert got[-2:] == ["pat", "idle"], f"states {got}"
        # Crossing her head once is nothing.
        app.rest()
        mark = app.mark()
        for i in range(-10, 11):
            rig.move(hx + i * 20, hy)
            time.sleep(0.02)
        time.sleep(0.5)
        assert "pat" not in app.states(mark), "she took a passing pointer for a hand"
        return f"{got}, and nothing when the pointer only passes"

    def x2():
        has("dizzy")
        hx, hy, w, h = app.rest()["head"]
        hx, hy = hx + w / 2, hy + h / 2
        mark = app.mark()
        rig.move(hx, hy)
        rig.pointer.button("left", True)
        for i in range(16):
            for step in range(3):
                side = 1 if i % 2 else -1
                rig.move(hx + side * (step - 1) * 60, hy - 150)
                time.sleep(0.03)
        time.sleep(0.3)
        rig.pointer.button("left", False)
        app.state("dizzy", 6, mark)
        time.sleep(1)
        save("x2-dizzy", rig.shot())
        rig.move(5, 5)
        app.state("idle", 6, mark)
        return f"{app.states(mark)}"

    def x3():
        for mood, state in (("glad", "cheer"), ("sad", "slump")):
            has(state)
            app.rest()
            mark = app.mark()
            tell("say", "--for", "3", "--mood", mood, f"{mood} news")
            app.state(state, 5, mark)
            time.sleep(0.9)
            save(f"x3-{state}", rig.shot())
            app.wait(6, "the bubble to close", mark, event="bubble", open=False)
            assert "wave" not in app.states(mark), f"states {app.states(mark)}"
        return "cheers at good news, hangs her head at bad news"

    check("x", "leans into a hand on her head", x)
    check("x2", "is dizzy when shaken", x2)
    check("x3", "good and bad news", x3)
    app.stop()


def finger_run():
    """A finger on the screen. Only KWin lets a test pretend one."""
    if not hasattr(rig.pointer, "finger"):
        return check("y", "a touchscreen", lambda: (_ for _ in ()).throw(Skip("this desktop has no pretended touchscreen")))
    finger = rig.pointer.finger
    app = App("--still")

    def y():
        app.start_line()
        x, top, w, h = app.rest()["head"]
        x, top = x + w / 2, top + h / 2
        mark, wmark = app.mark(), len(rig.window.read())
        finger(x, top)
        time.sleep(0.08)
        finger()
        app.state("happy", 2, mark)
        app.rest()
        mark = app.mark()
        finger(x, top)
        items = app.wait(2, "the menu to open", mark, event="menu", open=True)["items"]
        time.sleep(0.2)
        finger()
        time.sleep(2)
        assert not app.log.since(mark, event="menu", open=False), "the menu closed when the finger was lifted"
        save("y-menu", rig.shot())
        finger(*middle(items["larger"]))
        finger()
        app.wait(3, "her to grow", mark, event="height")
        finger(*middle(items["smaller"]))
        finger()
        time.sleep(0.3)
        x, top, w, h = app.last()["head"]
        finger(x + w / 2, top + h / 2)
        finger()
        app.wait(3, "a tap on her to close the menu", mark, event="menu", open=False)
        assert not rig.presses(wmark), f"the window below got {rig.presses(wmark)}"
        return "a tap pets her, holding still opens the menu, which stays, and its items can be tapped"

    def y2():
        x, top, w, h = app.rest()["head"]
        x, top, mark = x + w / 2, top + h / 2, app.mark()
        finger(x, top)
        for i in range(1, 16):
            finger(x + 12 * i, top - 14 * i)
            time.sleep(0.03)
        app.state("held", 2, mark)
        time.sleep(0.4)
        finger()
        app.state("land", 6, mark)
        moved = app.rest()["x"] - x
        assert moved > 60, f"she moved only {moved:.0f}"
        return f"{app.states(mark)}, carried {moved:.0f} pixels"

    check("y", "taps, and a menu by holding still", y)
    check("y2", "carried with a finger", y2)
    app.stop()


class Player:
    """A pretended media player on this container's session bus."""
    def __init__(self):
        self.proc = subprocess.Popen(["python3", str(HERE / "player.py")], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=open(OUT / "player.err", "a"), text=True)
        assert self.proc.stdout.readline() == "ready\n", f"no player: {(OUT / 'player.err').read_text()[-300:]}"

    def set(self, status):
        self.proc.stdin.write(status + "\n")
        self.proc.stdin.flush()

    def kill(self):
        self.proc.kill()
        self.proc.wait()


def music_run():
    rig.move(5, 5)
    app = App("--still")
    player = None

    def off(mark, began):
        """Wait until she has taken the headphones off, and give how long that took and the states."""
        app.state("headphones", 12, mark)
        took = time.monotonic() - began
        app.state("idle", 5, mark)
        got = app.states(mark)
        assert got[:2] == ["headphones", "idle"], f"states {got}"
        assert took >= 3.9, f"she took them off after only {took:.1f} s"
        return took

    def notes(shot):
        """How many pixels have the colour of the music notes. Nothing else here has it."""
        return int((np.abs(shot.astype(int) - (138, 98, 230)) <= 12).all(axis=2).sum())

    def p():
        nonlocal player
        app.start_line()
        app.rest()
        player = Player()
        mark, began = app.mark(), time.monotonic()
        player.set("Playing")
        app.state("headphones", 10, mark)
        took = time.monotonic() - began
        app.state("listen", 5, mark)
        got = [name for name in app.states(mark) if name not in ("blink", "look")]
        assert got[-2:] == ["headphones", "listen"], f"states {got}"
        assert took >= 1.9, f"she started after only {took:.1f} s"
        # Four pictures, since the notes come and go.
        time.sleep(4)
        seen = []
        for n in range(4):
            shot = rig.shot()
            save(f"p-listen-{n}", shot)
            seen.append(notes(shot))
            time.sleep(0.7)
        assert min(seen) >= 20 and len(set(seen)) > 1, f"no moving notes: {seen} pixels"
        assert not app.log.since(0, event="not-json") and "private" not in app.log.path.read_text(), "the log tells the title"
        return f"headphones after {took:.1f} s, notes of {min(seen)} to {max(seen)} pixels"

    def p2():
        return measure(app, 15, "music_")

    def p3():
        mark, began = app.mark(), time.monotonic()
        player.set("Paused")
        time.sleep(1.5)
        player.set("Playing")
        time.sleep(5)
        assert not app.states(mark), f"a short pause changed something: {app.states(mark)}"
        mark, began = app.mark(), time.monotonic()
        player.set("Paused")
        took = off(mark, began)
        time.sleep(0.4)
        shot = rig.shot()
        save("p-off", shot)
        left = notes(shot)
        assert left == 0, f"{left} pixels of the notes are left"
        return f"off {took:.1f} s after the pause; a pause of 1.5 s changes nothing"

    def p4():
        mark = app.mark()
        player.set("Playing")
        app.state("listen", 15, mark)
        mark, began = app.mark(), time.monotonic()
        player.kill()
        return f"off {off(mark, began):.1f} s after the player was killed"

    def q():
        nonlocal player
        app.start_line()
        app.rest()
        player = Player()
        mark = app.mark()
        player.set("Playing")
        time.sleep(8)
        got = app.states(mark)
        assert set(got) <= {"idle", "blink", "look"}, f"states {got}"
        shot = rig.shot()
        save("p-ignored", shot)
        assert notes(shot) == 0, "music notes are drawn"
        return "she has no pictures of listening, and music changes nothing"

    if "listen" not in json.loads((Path(PACK) / "pack.json").read_text())["clips"]:
        check("p", "ignores music", q)
    elif check("p", "headphones and notes with music", p):
        check("p2", "CPU and memory with music", p2)
        check("p3", "takes them off when it pauses", p3)
        check("p4", "and when the player dies", p4)
    if player:
        player.kill()
    app.stop()


def dance_run():
    """The only run with her own moves on, since `--still` keeps her from dancing."""
    if "dance" not in json.loads((Path(PACK) / "pack.json").read_text())["clips"]:
        return
    rig.move(5, 5)
    config = OUT / "dance-config"
    (config / "sidekick").mkdir(parents=True)
    (config / "sidekick/config.toml").write_text('activity = "lively"\nnight = "off"\n')
    app = App(env={"XDG_CONFIG_HOME": str(config)})
    player = Player()

    def r():
        app.start_line()
        player.set("Playing")
        dance = app.state("dance", 65)
        # Different moments of the dance, for people to look at.
        shots = []
        for n in range(4):
            time.sleep(0.8)
            shots.append(rig.shot())
            save(f"r-dance-{n}", shots[-1])
        assert app.last()["state"] == "dance", f"states {app.states()}"
        moved = [int(changed(a, b).sum()) for a, b in zip(shots, shots[1:])]
        assert min(moved) > 200, f"she hardly moves: {moved} pixels"
        mark = app.mark()
        app.state("listen", 25, mark)
        assert app.last()["box"][:2] == dance["box"][:2], "she moved away while she danced"
        return f"{min(moved)} to {max(moved)} pixels change; states {app.states()}"

    check("r", "dances to the music", r)
    player.kill()
    app.stop()


def alone_run():
    """She asks for attention, with the hour cut to seconds, and warns of a full disk."""
    rig.move(5, 5)
    config = OUT / "alone-config"
    (config / "sidekick").mkdir(parents=True)
    (config / "sidekick/config.toml").write_text(
        'attention_minutes = 0.1\nactivity = "calm"\nnight = "off"\nbattery = false\n')
    small = Path("/small")
    filler = small / "filler"
    # Full before she starts, since she looks at the disk only once a minute.
    filler.write_bytes(b"x" * 4_050_000)
    app = App(env={"XDG_CONFIG_HOME": str(config), "HOME": str(small)})
    begin = 0

    def s():
        app.state("sulk", 30, begin)
        got = [name for name in app.states(begin) if name not in ("idle", "blink", "look")]
        # With the hour cut this short, the second wave follows the first without a gap and shows as one.
        assert got == ["wave", "annoyed", "sulk"], f"states {got}"
        for n in range(3):
            time.sleep(1.5)
            save(f"t-sulk-{n}", rig.shot())
        assert app.last()["state"] == "sulk", f"states {app.states()}"
        x, y, w, h = app.last()["head"]
        mark = app.mark()
        rig.click(x + w / 2, y + h / 2)
        app.state("happy", 3, mark)
        rig.move(5, 5)
        return f"{got}, and happy when petted"

    def t():
        nonlocal begin
        app.start_line()
        bubble = app.wait(10, "the warning", event="bubble", open=True)
        assert bubble["from"] == "Disk" and "nearly full" in bubble["text"], str(bubble)
        time.sleep(0.5)
        save("s-disk", rig.shot())
        mark = app.mark()
        filler.unlink()
        app.wait(8, "the warning to go", mark, event="bubble", open=False)
        app.rest()
        begin = app.mark()
        return f"\"{bubble['text']}\", gone once there was room"

    check("s", "warns of a full disk", t)
    check("t", "waves, sulks, and is petted", s)
    app.stop()


def nap_run():
    rig.move(5, 5)
    app = App("--nap-after", "3")

    def asleep():
        app.state("sleep", 30)
        slept = time.monotonic() - app.began
        # X counts from the last input, which came just before the launch.
        assert slept >= 2.5, f"asleep after only {slept:.2f} s"
        clips = json.loads((Path(PACK) / "pack.json").read_text())["clips"]
        if "nod" in clips:
            assert app.states()[-3:] == ["sitdown", "nod", "sleep"], f"states {app.states()}"
        time.sleep(1)
        assert app.last()["state"] == "sleep", f"she woke without input: {app.states()}"
        save("g-asleep", rig.shot())
        return slept

    def g():
        idle = app.start_line().get("idle")
        if idle == "touch":
            raise Skip("this desktop offers no idle protocol the app knows (idle is 'touch'), "
                       "so she can't see input elsewhere; g2 tests the fallback")
        slept = asleep()
        mark = app.mark()
        for n in range(5):
            rig.move(40 + n * 10, 40)
            time.sleep(0.05)
        app.state("wake", 4, mark)
        return f"through {idle}: asleep {slept:.1f} s after the launch, awake on pointer motion elsewhere"

    def g2():
        slept = asleep()
        mark = app.mark()
        x, y, w, h = app.last()["head"]
        rig.click(x + w / 2, y + h / 2)
        app.state("wake", 4, mark)
        return f"asleep {slept:.1f} s after the launch, awake when clicked"

    check("g", "naps when idle, wakes on input", g)
    if results[-1]["result"] == "SKIPPED":
        check("g2", "naps when untouched, wakes when touched", g2)
    app.stop()


def panel_run():
    panel = None
    app = None

    def feet():
        shot = rig.shot()
        return shot, bounds(changed(shot, base)[:H - 40])[3]

    def h():
        nonlocal panel, app, base
        panel = rig.panel()
        base = rig.shot()
        app = App("--still")
        start = app.start_line()
        s = app.rest()
        shot, y1 = feet()
        save("h-panel", shot)
        crop("h-close", shot, s["box"], 60)
        detail = f"area {start['area']}, box {s['box']}, feet seen at {y1}, panel from {H - 40}"
        assert start["area"][1] == H - 40, "the area includes the panel: " + detail
        assert abs(y1 - (H - 40)) <= 3, "she does not stand on the panel: " + detail
        return detail

    def h2():
        nonlocal panel
        app.alive()
        panel.terminate()
        panel.wait()
        time.sleep(0.5)
        def down():
            m = changed(rig.shot(), rig.empty)
            return m.any() and abs(bounds(m)[3] - H) <= 3
        until(down, 6, f"her feet at {H} after the panel left; last line {app.last()}")
        panel = rig.panel()
        def up():
            y = bounds(changed(rig.shot(), base)[:H - 40])[3]
            return abs(y - (H - 40)) <= 3 and app.last()["y"] <= H - 39
        until(up, 6, f"her on the panel again; last line {app.last()}")
        app.alive()
        return "follows the panel going and coming back"

    base = None
    ok = check("h", "stands on a panel", h)
    if ok:
        check("h2", "follows a panel that goes and comes", h2)
    if app:
        app.stop()
    if panel and panel.poll() is None:
        panel.terminate()
        panel.wait()


def codex_run():
    """Exercise the packaged Codex commands and the desktop together, without a model."""
    app = App("--still", settings="agent_after_seconds = 0\n")
    hooks = json.loads(Path("/repo/packaging/codex-hooks.json").read_text())["hooks"]
    binary = Path.home() / ".local/bin/sidekick"
    binary.parent.mkdir(parents=True, exist_ok=True)
    binary.symlink_to(BIN)

    def send(name):
        command = hooks[name][0]["hooks"][0]["command"]
        event = {"session_id": "thread-1", "cwd": "/private/report", "hook_event_name": name,
                 "prompt": "secret", "tool_response": "secret", "last_assistant_message": "secret"}
        done = subprocess.run(["sh", "-c", command], input=json.dumps(event), text=True,
                              capture_output=True, timeout=2, check=True)
        assert not done.stdout and not done.stderr

    def codex():
        app.start_line()
        app.rest()
        for end in ("Interrupt", "SessionEnd", "Stop"):
            mark = app.mark()
            send("UserPromptSubmit")
            send("PermissionRequest")
            app.wait(5, "the Codex request", mark, event="bubble", open=True,
                     text="Codex needs your OK in report")
            if end == "Stop":
                send("PostToolUse")
            else:
                send(end)
            app.wait(3, "the request to clear", mark, event="bubble", open=False)
            if end == "Stop":
                send(end)
                app.wait(5, "the completion", mark, event="bubble", open=True,
                         text="Codex has finished in report")
            else:
                app.rest()
        assert all(word not in app.log.path.read_text() for word in ("secret", "private"))
        return "approval, tool completion, interrupt, session exit and long-turn completion"

    try:
        check("codex", "Codex activity", codex)
    finally:
        app.stop()
        binary.unlink()


def errand_run():
    """What she does for the user: reminders, focus sessions, and telling what is going on."""
    rig.move(5, 5)
    server, asked = pretend_opencode()
    app = App("--nap-after", "600", settings='chat = true\nnight = "off"\n', env={"LANG": "C.UTF-8"})
    bubble = lambda mark, what, seconds=12, **want: app.wait(seconds, what, mark, event="bubble", open=True, **want)
    listed = lambda: tell("reminders")[1].stdout.strip()

    def click_away(line):
        mark = app.mark()
        rig.click(*middle(line["box"]))
        rig.move(5, 5)
        app.wait(3, "the bubble to close", mark, event="bubble", open=False)

    def e1():
        app.start_line()
        app.rest()
        mark = app.mark()
        tell("remind", "soon", "tea", code=2)
        tell("forget", "7", code=1)
        tell("remind", "20m", "call", "Ram")
        assert tell("remind", "3s", "drink", "tea")[1].stdout.endswith("drink tea\n")
        assert "drink tea" in listed() and "call Ram" in listed(), listed()
        line = bubble(mark, "the reminder")
        assert (line["from"], line["text"]) == ("Reminder", "drink tea"), str(line)
        time.sleep(0.5)
        save("e-reminder", rig.shot())
        time.sleep(8)
        assert not app.log.since(mark, event="bubble", open=False), "it went away unseen"
        click_away(line)
        assert listed() == listed() and "drink tea" not in listed() and "call Ram" in listed(), listed()
        return "told in time, stays until it is clicked, and then it is done with"

    def e2():
        nonlocal app
        tell("remind", "1s", "never", "seen")
        bubble(app.mark() - 1, "the reminder", text="never seen")
        assert app.stop() == 0
        app = App("--still", settings="chat = true\n")
        line = bubble(0, "the reminder after a restart")
        assert line["text"] == "never seen" and "call Ram" in listed(), str(line)
        click_away(line)
        tell("forget", listed().split()[0])
        assert listed() == "nothing to remember", listed()
        return "one that nobody saw is told again after a restart"

    def e3():
        mark = app.mark()
        tell("focus", "1", "the", "report")
        tell("say", "--from", "make", "build finished")
        time.sleep(3)
        assert not app.log.since(mark, event="bubble", open=True), "a note came through"
        tell("status")
        line = bubble(mark, "what is going on")
        assert line["text"].startswith("Focus on the report: 1 minute left") and "holding a note" in line["text"], str(line)
        time.sleep(0.5)
        save("e-status", rig.shot())
        tell("focus", "end")
        bubble(mark, "the note that was held", 20, text="build finished")
        tell("focus", "end", code=1)
        return "notes are held, she tells how things stand, and then tells them"

    def e4():
        app.wait(20, "the bubble to close", app.mark() - 1, event="bubble", open=False)
        mark = app.mark()
        tell("ask", "remind", "me", "of", "my", "tea")
        app.wait(8, "the answer", mark, event="chat", open=True, turn="done")
        time.sleep(0.4)
        save("e-chat", rig.shot())
        assert "drink tea" in listed(), listed()
        count = len(asked.since(0, event="request", what="POST /api/session/ses_1/prompt"))
        tell("ask", "Remind me in 30 minutes to stretch")
        until(lambda: "stretch" in listed() or None, 3, "a plain wish to be granted")
        assert len(asked.since(0, event="request", what="POST /api/session/ses_1/prompt")) == count, "the model was asked"
        tell("chat")
        line = bubble(mark, "the reminder", 15)
        assert line["text"] == "drink tea", str(line)
        click_away(line)
        tell("forget", listed().split()[0])
        assert listed() == "nothing to remember", listed()
        return "an order in an answer is obeyed, a plain wish needs no model"

    def e5():
        nonlocal app
        has("sitlaptop")
        app.stop()
        app = App(settings='night = "off"\nactivity = "calm"\n')
        app.start_line()
        mark = app.mark()
        report = {"event": "start", "session": "ses_9", "folder": "/home/me/report"}
        tell("hook", "opencode", stdin=json.dumps(report))
        app.state("sitlaptop", 75, mark)
        time.sleep(1)
        save("e-works", rig.shot())
        tell("status")
        line = bubble(mark, "what is going on")
        assert line["text"].startswith("OpenCode is at work in report"), str(line)
        return "she takes her laptop while a coding agent works"

    if check("e1", "a reminder", e1):
        check("e2", "a reminder and a restart", e2)
        check("e3", "a focus session", e3)
        check("e4", "orders from the chat", e4)
    check("e5", "working along", e5)
    app.stop()
    server.terminate()


def pretend_opencode():
    asked = Lines(OUT / f"opencode-{App.count}.log")
    note = Path.home() / ".local/state/opencode/service.json"
    note.unlink(missing_ok=True)
    server = subprocess.Popen([sys.executable, str(HERE / "opencode.py"), str(note)], stdout=open(asked.path, "w"),
                              stderr=open(OUT / "opencode.err", "w"))
    until(note.exists, 5, "the pretended OpenCode server")
    return server, asked


def prompts(asked, mark=0):
    """What the user asked, as the server got it."""
    texts = [r["body"]["text"] for r in asked.since(mark, event="request") if r["what"].endswith("/prompt")]
    # What goes on is told first, for the model alone.
    assert all(text.startswith("[Now: ") for text in texts), str(texts)
    return [text.split("]\n\n", 1)[1] for text in texts]


def chat_run():
    """The chat box, typed into for real, with a pretended OpenCode server behind it."""
    rig.move(5, 5)
    server, asked = pretend_opencode()
    keyboard, app = rig.pointer, None

    def below(mark):
        return [e["sym"] for e in rig.window.read()[mark:] if e["kind"] == "key"]

    def questions(mark=0):
        return prompts(asked, mark)

    def press(*presses, layout=0):
        if keyboard.group != layout:
            keyboard.layout(layout)
        for names in presses:
            keyboard.tap(*([names] if isinstance(names, str) else names))

    def sent(want):
        """Press Enter, and see what the server was asked and that the window below got nothing of it."""
        mark, wmark, amark = len(asked.read()), len(rig.window.read()), app.mark()
        press("enter")
        until(lambda: questions(mark), 5, f"the server to be asked {want!r}")
        assert questions(mark) == [want], f"asked {questions(mark)}, not {want!r}"
        done = app.wait(8, "the answer", amark, event="chat", open=True, turn="done")
        assert not below(wmark), f"the window below got {below(wmark)}"
        time.sleep(0.3)
        return done

    def only_below(name="z"):
        wmark = len(rig.window.read())
        press(name)
        until(lambda: name in below(wmark), 2, f"the window below to get {name}")

    def opened(*words):
        mark = app.mark()
        tell(*(words or ("chat",)))
        line = app.wait(3, "the chat box to open", mark, event="chat", open=True)
        time.sleep(0.5)
        return line

    def closed(mark):
        app.wait(3, "the chat box to close", mark, event="chat", open=False)
        time.sleep(0.5)

    def v():
        nonlocal app
        wmark = len(rig.window.read())
        rig.click(400, 300)
        # Some desktops have no keyboard before the first key.
        press("shift")
        time.sleep(0.5)
        press("z")
        until(lambda: below(wmark), 3, "the window below to get a key before she runs")
        app = App("--still", settings="chat = true\n", env={"LANG": "C.UTF-8"})
        app.start_line()
        app.rest()
        only_below()
        box = opened()["box"]
        shot = rig.shot()
        save("v-chat", shot)
        share = seen_in(box, shot, rig.empty)
        assert share > 0.85, f"only {share:.0%} of the box {box} is drawn"
        press(*"hello", "space", ("shift", "t"), *"here")
        done = sent("hello There")
        shot = rig.shot()
        save("v-answer", shot)
        crop("v-close", shot, done["box"], 60)
        assert done["box"][3] > box[3] + 30, f"no room for the answer: {done['box']} after {box}"
        rules = [r["body"] for r in asked.since(0, event="request") if r["what"] == "POST /api/session"]
        assert len(rules) == 1, f"{rules}"
        effects = [(r["action"], r["resource"], r["effect"]) for r in rules[0]["permissions"]]
        assert effects == [("*", "*", "deny"), ("read", "*", "ask")], f"{rules}"
        return "opened by the command, typed into without a click, asked with no tool allowed, and answered"

    def v2():
        press("caps", "a", ("shift", "b"), "caps", "num", "kp7", "num", ("ctrl", "j"), ("alt", "j"), "x")
        press("home", "delete", "end", ("shift", "enter"), *"one", "space", *"two", ("ctrl", "backspace"), "c", "backspace", "left", "left", "o")
        sent("b7x\nonoe")
        press("compose", "quote", "e", "x")
        press("equal", "e", "minus", layout=2)
        press("k", layout=1)
        press("space", "k")
        sent("éxéßक k")
        press(*"gone", ("ctrl", "u"), *"kept")
        sent("kept")
        return "Caps and Num Lock, editing keys, new lines, Compose, a German dead key, Nepali"

    def v3():
        only = app.log.since(0, event="chat", open=True)[-1]
        press("a")
        rig.click(400, 300)
        time.sleep(0.4)
        only_below()
        x, y, w, h = only["box"]
        rig.click(x + 12, y + h / 2)
        time.sleep(0.4)
        press("b")
        sent("ab")
        return "a click elsewhere gives the keyboard to that window, a click on the box takes it again"

    def v4():
        press(*"long")
        box = sent("long")["box"]
        x, y, w, h = (round(v) for v in box)
        look = lambda: rig.shot()[y:y + h, x:x + w]
        end = look()
        rig.move(x + w / 2, y + h / 2)
        keyboard.wheel(-3)
        time.sleep(0.4)
        up = look()
        crop("v4-scrolled", rig.shot(), box)
        assert changed(up, end).mean() > 0.005, "the wheel scrolled nothing"
        keyboard.wheel(30)
        time.sleep(0.5)
        assert changed(look(), end).mean() < 0.002, "scrolling back does not show the end again"
        wmark = len(rig.window.read())
        rig.move(300, 300)
        keyboard.wheel(-2)
        time.sleep(0.4)
        assert changed(look(), end).mean() < 0.002, "it scrolls with the pointer elsewhere"
        return "the wheel scrolls a long answer, only with the pointer on it"

    def v5():
        press(*"dra")
        mark = app.mark()
        press("esc")
        closed(mark)
        only_below()
        opened()
        press(*"ft")
        sent("draft")
        mark = app.mark()
        tell("chat")
        closed(mark)
        only_below()
        left = seen_in(app.log.since(0, event="chat", open=True)[-1]["box"], rig.shot(), rig.empty)
        assert left < 0.12, f"{left:.0%} of the box is still drawn"
        return "Escape and the command close it, the window gets the keys again, and a draft is kept"

    def v6():
        mark = app.mark()
        tell("ask", "slow", "one")
        app.wait(3, "the chat box to open", mark, event="chat", open=True, turn="thinking")
        tell("chat")
        closed(mark)
        bubble = app.wait(12, "the answer in a bubble", mark, event="bubble", open=True)
        assert "slow" not in json.dumps(bubble), f"the log tells what was said: {bubble}"
        time.sleep(0.4)
        mark = app.mark()
        rig.click(*middle(bubble["box"]))
        app.wait(3, "the chat box to open", mark, event="chat", open=True, turn="done")
        rig.move(5, 5)
        time.sleep(0.5)
        press(*"on")
        sent("on")
        return "told in a bubble when the box is closed; a click on it opens the box"

    def v7():
        line = app.log.since(0, event="chat", open=True)[-1]
        mark, amark = app.mark(), len(asked.read())
        rig.click(*middle(line["spots"]["new"]))
        app.wait(3, "a new chat", mark, event="chat", open=True, turn="none")
        time.sleep(0.4)
        press(*"new")
        line = sent("new")
        count = [r["what"] for r in asked.since(amark, event="request")].count("POST /api/session")
        assert count == 1, f"{count} new sessions"
        mark = app.mark()
        rig.click(*middle(line["spots"]["close"]))
        closed(mark)
        only_below()
        x, y, w, h = app.rest()["head"]
        mark, body = app.mark(), (x + w / 2, y + h + 25)
        rig.click(*body)
        time.sleep(1.2)
        assert not app.log.since(mark, event="chat"), "one click opened the chat"
        rig.click(*body)
        rig.click(*body)
        app.wait(3, "the chat box to open", mark, event="chat", open=True)
        time.sleep(0.5)
        press("x", "backspace", "y")
        sent("y")
        mark = app.mark()
        tell("hide")
        closed(mark)
        only_below()
        tell("show")
        app.rest()
        return "New chat, the cross, a double click on her, and hiding"

    def v9():
        has("think")
        opened()
        app.rest()
        mark = app.mark()
        tell("ask", "slow", "two")
        app.state("think", 2, mark)
        time.sleep(1.2)
        save("v9-think", rig.shot())
        app.wait(8, "the answer", mark, event="chat", open=True, turn="done")
        app.state("idle", 4, mark)
        mark = app.mark()
        tell("chat")
        closed(mark)
        return "a hand at her chin until the answer came"

    def v10():
        text = "copied नमस्ते 🙂\r\nsecond line"
        (OUT / "copy.txt").write_text(text + "\n", newline="")
        rig.click(400, 300)
        time.sleep(0.4)
        press(("ctrl", "c"))
        time.sleep(0.3)
        opened()
        press("a", ("ctrl", "v"))
        time.sleep(0.6)
        press("b")
        sent("a" + text.replace("\r", "") + "b")
        press(("shift", "insert"))
        time.sleep(0.6)
        sent(text.replace("\r", ""))
        mark = app.mark()
        tell("chat")
        closed(mark)
        return "text of another window, with its line break, typed where the cursor is and not sent"

    def v11():
        if not hasattr(rig.pointer, "composer"):
            raise Skip("this desktop has no pretended input method")
        method = rig.pointer.composer()
        assert not method.is_active(), "an input method is wanted before the chat is open"
        before = opened()
        until(lambda: method.is_active() or None, 2, "her to ask for the input method")
        press("a", "b", "left")
        look = lambda: rig.shot()[tuple(slice(round(a), round(a + b)) for a, b in (before["box"][1::2], before["box"][::2]))]
        time.sleep(0.4)
        plain = look()
        method.compose("にほ")
        time.sleep(0.4)
        crop("v11-composing", rig.shot(), before["box"])
        assert changed(look(), plain).mean() > 0.001, "what is being composed isn't shown"
        method.compose("にほん")
        method.compose("", "日本")
        time.sleep(0.4)
        method.compose("x")
        method.compose("")
        sent("a日本b")
        mark = app.mark()
        method.compose("unsent")
        tell("chat")
        closed(mark)
        until(lambda: not method.is_active() or None, 2, "her to let the input method go")
        opened()
        press("k")
        sent("k")
        mark = app.mark()
        tell("chat")
        closed(mark)
        return "shows what is being composed, types what is finished, forgets what is not"

    def v8():
        """What the open box costs while nothing happens."""
        opened()
        rig.move(5, 5)
        time.sleep(2)
        cost = measure(app, 6, "chat_")
        assert numbers["chat_cpu_percent"] < 8, cost
        wrong = app.err.read_text()
        assert wrong == "", wrong[-300:]
        text = app.log.path.read_text()
        assert not any(q in text for q in ("hello", "draft", "kept", "no model behind", "copied", "日本", "unsent")), "the log tells what was said"
        return cost

    if check("v", "the chat opens, asks and answers", v):
        check("v2", "typing: locks, editing, Compose, other layouts", v2)
        check("v3", "losing the keyboard and taking it again", v3)
        check("v4", "scrolling", v4)
        check("v5", "closing it", v5)
        check("v6", "an answer after it was closed", v6)
        check("v7", "its buttons, and a double click", v7)
        check("v9", "thinks while an answer is on its way", v9)
        check("v10", "pasting", v10)
        check("v11", "an input method", v11)
        check("v8", "what it costs", v8)
    if app:
        app.stop()
    server.terminate()


def voice_run():
    """A spoken conversation: the real helper and models, but files for microphone and loudspeaker."""
    data = Path("/repo/work/try/data/sidekick/voice")
    tools = Path("/repo/tools/voice")
    if not data.exists():
        return check("w", "talking aloud", lambda: (_ for _ in ()).throw(Skip("no voice files; tools/voice/try.sh gets them")))
    rig.move(5, 5)
    server, asked = pretend_opencode()
    mine = Path.home() / ".local/share/sidekick/voice"
    mine.parent.mkdir(parents=True, exist_ok=True)
    mine.symlink_to(data)
    sound = OUT / "sound"
    sound.mkdir()
    (sound / "microphone.raw").write_bytes((tools / "question.raw").read_bytes())
    env = {"STAND_INS": str(sound), "PATH": f"{tools / 'stand-ins'}:{os.environ['PATH']}"}
    app = App("--still", settings="chat = true\nvoice = true\nvoice_name = 2\nvoice_pitch = 2.5\n", env=env)
    keyboard = rig.pointer
    plain = lambda text: "".join(c for c in text.lower() if c.isalnum() or c == " ")

    def running(name):
        return subprocess.run(["pgrep", "-f", f"stand-ins/{name}"], capture_output=True).returncode == 0

    def chat(mark, what, seconds=5, **want):
        return app.wait(seconds, what, mark, event="chat", open=True, **want)

    def silent(name, what):
        until(lambda: not running(name), 1, what)

    def w():
        app.start_line()
        app.rest()
        assert not running("pw-record"), "the microphone is open before anybody asked"
        mark = app.mark()
        tell("talk")
        box = chat(mark, "the microphone to open", ear="open")["box"]
        assert running("pw-record")
        time.sleep(1.2)
        shot = rig.shot()
        crop("w-listening", shot, box, 60)
        clips = json.loads((Path(PACK) / "pack.json").read_text())["clips"]
        if "hark" in clips:
            app.state("hark", 2, mark)
        chat(mark, "the question to end by itself", 15, ear="thinking")
        silent("pw-record", "the microphone to close")
        chat(mark, "her to speak", 25, speaking=True)
        texts = prompts(asked)
        assert [plain(t) for t in texts] == ["what is the difference between a cat and a dog"], f"she heard {texts}"
        time.sleep(0.3)
        crop("w-speaking", rig.shot(), app.log.since(mark, event="chat")[-1]["box"], 60)
        if "talk" in clips:
            app.state("talk", 3, mark)
        until(lambda: app.log.since(mark, event="chat")[-1]["speaking"] is False, 40, "her to finish")
        silent("pw-play", "the loudspeaker to be free")
        rate, size = int((sound / "speaker.rate").read_text()), (sound / "speaker.raw").stat().st_size
        seconds = size / 2 / rate
        assert 3 < seconds < 15, f"{seconds:.1f} s of speech"
        assert "difference" not in app.log.path.read_text(), "the log tells what was said"
        return f"heard {texts[0]!r}, and read {seconds:.1f} s of answer aloud"

    def w2():
        mark, before = app.mark(), (sound / "speaker.raw").stat().st_mtime
        for key in "typed":
            keyboard.tap(key)
        keyboard.tap("enter")
        chat(mark, "the answer", 8, turn="done")
        time.sleep(2.5)
        assert (sound / "speaker.raw").stat().st_mtime == before, "a typed question was answered aloud"
        return "a typed question is answered silently"

    def talk_mode():
        opened = (sound / "log").read_text().count("mic-open")
        for enabled in (True, False):
            mark = app.mark()
            keyboard.tap("esc")
            app.wait(3, "the chat to close", mark, event="chat", open=False)
            items = app.open_menu()
            rig.click(*middle(items["talk_mode"]))
            app.wait(3, "Talk mode to change", mark, event="setting", name="talk_mode")
            saved = json.loads((Path.home() / ".local/state/sidekick/voice_replies.json").read_text())
            assert saved["chosen"] == ("always" if enabled else "spoken")
            plays = lambda: (sound / "log").read_text().count("play-first")
            before = plays()
            rig.click(*middle(items["status"]))
            bubble = app.wait(4, "the status bubble", mark, event="bubble", open=True)
            assert bubble["text"] == "All quiet. Nothing needs you right now."
            if enabled:
                until(lambda: plays() > before, 8, "the status to be read aloud")
                if "talk" in json.loads((Path(PACK) / "pack.json").read_text())["clips"]:
                    app.state("talk", 3, mark)
            else:
                time.sleep(2)
                assert plays() == before, "the status was spoken with Talk mode off"
            rig.click(*middle(bubble["box"]))
            app.wait(3, "the status to close", mark, event="bubble", open=False)
            silent("pw-play", "dismissing the status to stop her voice")
            items = app.open_menu()
            rig.click(*middle(items["talk"]))
            chat(mark, "the chat to reopen")
            if enabled:
                for word in ("first", "second"):
                    mark = app.mark()
                    before = (sound / "speaker.raw").stat().st_mtime_ns
                    for key in word:
                        keyboard.tap(key)
                    keyboard.tap("enter")
                    chat(mark, "her to read a typed reply", 20, speaking=True)
                    until(lambda: app.log.since(mark, event="chat")[-1]["speaking"] is False,
                          25, "her to finish speaking")
                    assert (sound / "speaker.raw").stat().st_mtime_ns > before
            else:
                w2()
        assert (sound / "log").read_text().count("mic-open") == opened
        return "status and typed answers follow Talk mode without opening the microphone"

    def w3():
        for how in ("escape", "hide"):
            mark = app.mark()
            spots = app.log.since(0, event="chat", open=True)[-1]["spots"]
            rig.click(*middle(spots["microphone"]))
            chat(mark, "the microphone to open", ear="open")
            time.sleep(0.3)
            assert running("pw-record")
            count = len(asked.read())
            if how == "escape":
                keyboard.tap("esc")
                chat(mark, "it to close", 2, ear="off")
            else:
                tell("hide")
                app.wait(2, "the box to close", mark, event="chat", open=False)
            silent("pw-record", f"the microphone to close after {how}")
            time.sleep(1)
            assert len(asked.read()) == count, "something was sent"
        tell("show")
        app.rest()
        return "Escape and hiding close the microphone at once, and nothing is sent"

    def w4():
        mark = app.mark()
        tell("talk")
        chat(mark, "her to speak", 40, speaking=True)
        time.sleep(0.4)
        amark = app.mark()
        keyboard.tap("esc")
        chat(amark, "her to stop", 2, speaking=False)
        silent("pw-play", "the loudspeaker to be free")
        app.alive()
        keyboard.tap("esc")
        app.wait(2, "the box to close", amark, event="chat", open=False)
        return "Escape stops her voice, once more closes the box"

    def w7():
        opened = lambda: (sound / "log").read_text().count("mic-open")
        before = opened()
        (sound / "muted").touch()
        mark = app.mark()
        tell("talk")
        box = chat(mark, "a word about the muted microphone", 3, turn="failed", ear="off")["box"]
        time.sleep(0.3)
        crop("w-muted", rig.shot(), box, 60)
        assert opened() == before, "a muted microphone was opened"
        (sound / "muted").unlink()
        mark = app.mark()
        tell("talk")
        chat(mark, "the microphone to open", ear="open")
        keyboard.tap("esc")
        chat(mark, "it to close", 2, ear="off")
        return "she says so at once, and listens again when it is on"

    def w5():
        helper = lambda: subprocess.run(["pgrep", "-f", "voice-worker"], capture_output=True, text=True).stdout.split()
        assert helper(), "no helper to look at"
        assert app.stop() == 0
        until(lambda: not helper(), 2, "the helper to end with her")
        assert app.err.read_text() == "", app.err.read_text()[-300:]
        return "the helper ends with her"

    if check("w", "a spoken question and a spoken answer", w):
        check("w2", "a typed question", w2)
        check("w8", "Talk mode", talk_mode)
        check("w3", "closing the microphone", w3)
        check("w4", "stopping her voice", w4)
        check("w7", "a muted microphone", w7)
        check("w5", "quitting", w5)
    app.stop()
    mine.unlink()
    bare = App("--still", settings="chat = true\nvoice = true\n", env=env)

    def w6():
        bare.start_line()
        bare.rest()
        mark = bare.mark()
        tell("talk")
        bare.wait(5, "a word about the missing files", mark, event="chat", turn="failed", ear="off")
        assert not running("pw-record")
        return "without the voice files she says what to do"

    check("w6", "voice files missing", w6)
    bare.stop()
    server.terminate()


numbers = {}
BINARY = None if SMOKE else hashlib.sha256(Path(BIN).read_bytes()).hexdigest()
print(f"{RIG}:")
if check("0", "the rig itself", rig.self_check):
    if SMOKE:
        def smoke_panel():
            p = rig.panel()
            save("h-panel", rig.shot())
            p.terminate()
            p.wait()
            return "shown, and it reserves its space"
        check("h", "a panel", smoke_panel)
    else:
        for run in (main_run, around_run, idle_run, touch_run, finger_run, music_run, dance_run, alone_run, codex_run, errand_run, nap_run, panel_run, chat_run, voice_run):
            if os.environ.get("ONLY") in (None, "", run.__name__):
                run()
rig.proc.terminate()
(OUT / "result.json").write_text(json.dumps({"rig": RIG, "mode": os.environ["MODE"], "pack": PACK,
    "binary_sha256": BINARY, "checks": results, **numbers}, indent=1) + "\n")
count = {k: sum(r["result"] == k for r in results) for k in ("PASS", "FAIL", "SKIPPED")}
print(f"{RIG}: {count['PASS']} passed, {count['FAIL']} failed, {count['SKIPPED']} skipped")
sys.stdout.flush()
os._exit(1 if count["FAIL"] else 0)  # not sys.exit: GStreamer threads may crash a normal exit
