"""A pointer, a keyboard and a camera for each desktop. All of them speak to the desktop inside the container."""
import ctypes, io, os, subprocess, threading, time
import numpy as np
from PIL import Image, ImageGrab

# Xvfb reports a 1280x1024 monitor whatever size it is given, so the X11 rigs use that.
W, H = (1280, 1024) if os.environ.get("RIG", "").startswith("x11") else (1280, 720)
CODES = {"left": 0x110, "right": 0x111, "middle": 0x112}
# The kernel's numbers of the keys, named as on a US keyboard.
KEYS = {"esc": 1, "minus": 12, "equal": 13, "backspace": 14, "enter": 28, "ctrl": 29, "quote": 40, "shift": 42, "alt": 56,
        "space": 57, "caps": 58, "num": 69, "scroll": 70, "kp7": 71, "kpenter": 96, "home": 102, "left": 105, "delete": 111,
        "end": 107, "insert": 110, "compose": 127, **{c: first + i for first, row in ((2, "1234567890"), (16, "qwertyuiop"), (30, "asdfghjkl"), (44, "zxcvbnm"))
                           for i, c in enumerate(row)}}


class Keys:
    """What all keyboards have. `key` presses or releases one; the subclass brings it."""
    group = 0

    def tap(self, *names):
        """The last key, with the others held down."""
        for name in names:
            self.key(KEYS[name], True)
            time.sleep(0.015)
        for name in reversed(names):
            self.key(KEYS[name], False)
            time.sleep(0.015)

    def layout(self, number):
        while self.group != number:
            self.tap("scroll")
            self.group = (self.group + 1) % 3
        time.sleep(0.15)


class Wayland:
    """The desktop's own protocol list, plus one interface to use from it."""
    def __init__(self):
        from pywayland.client import Display
        self.display = Display()
        self.display.connect()
        self.registry = self.display.get_registry()
        self.globals = {}
        self.registry.dispatcher["global"] = lambda _r, name, iface, version: self.globals.__setitem__(iface, (name, version))
        self.display.roundtrip()

    def bind(self, cls, version):
        name, offered = self.globals[cls.name]
        return self.registry.bind(name, cls, min(version, offered))


def virtual_keyboard_manager():
    """zwp_virtual_keyboard_v1, which no package here describes: only the requests used below."""
    from pywayland.protocol_core import Argument, ArgumentType as T, Global, Interface, Proxy
    from rigproto.wayland import WlSeat

    class Keyboard(Interface):
        name, version = "zwp_virtual_keyboard_v1", 1

    class KeyboardProxy(Proxy):
        interface = Keyboard

        @Keyboard.request(Argument(T.Uint), Argument(T.FileDescriptor), Argument(T.Uint))
        def keymap(self, format, fd, size):
            self._marshal(0, format, fd, size)

        @Keyboard.request(Argument(T.Uint), Argument(T.Uint), Argument(T.Uint))
        def key(self, time, key, state):
            self._marshal(1, time, key, state)

        @Keyboard.request(Argument(T.Uint), Argument(T.Uint), Argument(T.Uint), Argument(T.Uint))
        def modifiers(self, depressed, latched, locked, group):
            self._marshal(2, depressed, latched, locked, group)

    class Manager(Interface):
        name, version = "zwp_virtual_keyboard_manager_v1", 1

    class ManagerProxy(Proxy):
        interface = Manager

        @Manager.request(Argument(T.Object, interface=WlSeat), Argument(T.NewId, interface=Keyboard))
        def create_virtual_keyboard(self, seat):
            return self._marshal_constructor(0, Keyboard, seat)

    class ManagerGlobal(Global):
        interface = Manager

    for interface, proxy in ((Keyboard, KeyboardProxy), (Manager, ManagerProxy)):
        interface._gen_c()
        interface.proxy_class = proxy
    Manager.global_class = ManagerGlobal
    return Manager


def input_method_manager():
    """zwp_input_method_v2, the other end of what input methods do: only what is used below."""
    from pywayland.protocol_core import Argument, ArgumentType as T, Global, Interface, Proxy
    from rigproto.wayland import WlSeat

    class Method(Interface):
        name, version = "zwp_input_method_v2", 1

    class MethodProxy(Proxy):
        interface = Method

        @Method.request(Argument(T.String))
        def commit_string(self, text):
            self._marshal(0, text)

        @Method.request(Argument(T.String), Argument(T.Int), Argument(T.Int))
        def set_preedit_string(self, text, begin, end):
            self._marshal(1, text, begin, end)

        @Method.request(Argument(T.Uint), Argument(T.Uint))
        def delete_surrounding_text(self, before, after):
            self._marshal(2, before, after)

        @Method.request(Argument(T.Uint))
        def commit(self, serial):
            self._marshal(3, serial)

        @Method.event()
        def activate(self):
            self._post_event(0)

        @Method.event()
        def deactivate(self):
            self._post_event(1)

        @Method.event(Argument(T.String), Argument(T.Uint), Argument(T.Uint))
        def surrounding_text(self, text, cursor, anchor):
            self._post_event(2, text, cursor, anchor)

        @Method.event(Argument(T.Uint))
        def text_change_cause(self, cause):
            self._post_event(3, cause)

        @Method.event(Argument(T.Uint), Argument(T.Uint))
        def content_type(self, hint, purpose):
            self._post_event(4, hint, purpose)

        @Method.event()
        def done(self):
            self._post_event(5)

        @Method.event()
        def unavailable(self):
            self._post_event(6)

    class Manager(Interface):
        name, version = "zwp_input_method_manager_v2", 1

    class ManagerProxy(Proxy):
        interface = Manager

        @Manager.request(Argument(T.Object, interface=WlSeat), Argument(T.NewId, interface=Method))
        def get_input_method(self, seat):
            return self._marshal_constructor(0, Method, seat)

    class ManagerGlobal(Global):
        interface = Manager

    for interface, proxy in ((Method, MethodProxy), (Manager, ManagerProxy)):
        interface._gen_c()
        interface.proxy_class = proxy
    Manager.global_class = ManagerGlobal
    return Manager


class Composer:
    """A pretended input method: it writes when it is told to."""
    def __init__(self, wayland):
        from rigproto.wayland import WlSeat
        self.display, self.serial, self.active, self.wants = wayland.display, 0, False, False
        manager = wayland.bind(input_method_manager(), 1)
        self.method = manager.get_input_method(wayland.bind(WlSeat, 1))
        self.method.dispatcher["activate"] = lambda _m: setattr(self, "wants", True)
        self.method.dispatcher["deactivate"] = lambda _m: setattr(self, "wants", False)
        self.method.dispatcher["done"] = self._done
        self.display.roundtrip()

    def _done(self, _method):
        self.serial, self.active = self.serial + 1, self.wants

    def is_active(self):
        self.display.roundtrip()
        return self.active

    def compose(self, unfinished="", finished=""):
        self.display.roundtrip()
        if finished:
            self.method.commit_string(finished)
        size = len(unfinished.encode())
        self.method.set_preedit_string(unfinished, size, size)
        self.method.commit(self.serial)
        self.display.roundtrip()


class WlrPointer(Wayland, Keys):
    def composer(self):
        return Composer(self)

    MODS = {42: 1, 29: 4, 56: 8}
    LOCKS = {58: 2, 69: 16}
    keyboard = None

    def key(self, code, pressed):
        """The desktop leaves it to a virtual keyboard to say which modifiers are on."""
        if not self.keyboard:
            self._plug_in()
        self.keyboard.key(self._now(), code, int(pressed))
        self.depressed = self.depressed & ~self.MODS.get(code, 0) | (self.MODS.get(code, 0) if pressed else 0)
        self.locked ^= self.LOCKS.get(code, 0) if pressed else 0
        if code in self.MODS or code in self.LOCKS:
            self.keyboard.modifiers(self.depressed, 0, self.locked, self.group)
        self.display.roundtrip()

    def _plug_in(self):
        from rigproto.wayland import WlSeat
        self.depressed = self.locked = 0
        self.keyboard = self.bind(virtual_keyboard_manager(), 1).create_virtual_keyboard(self.bind(WlSeat, 1))
        keymap = subprocess.run(["xkbcli", "compile-keymap", "--layout", os.environ["XKB_DEFAULT_LAYOUT"], "--options",
                                 os.environ["XKB_DEFAULT_OPTIONS"]], check=True, stdout=subprocess.PIPE).stdout + b"\0"
        fd = os.memfd_create("keymap")
        os.write(fd, keymap)
        self.keyboard.keymap(1, fd, len(keymap))
        self.display.roundtrip()
        time.sleep(0.3)

    def layout(self, number):
        self.group = number
        self.keyboard.modifiers(self.depressed, 0, self.locked, number)
        self.display.roundtrip()
        time.sleep(0.15)

    def wheel(self, steps):
        self.pointer.axis_source(0)
        self.pointer.axis_discrete(self._now(), 0, 15.0 * steps, steps)
        self.pointer.frame()
        self.display.roundtrip()

    def __init__(self):
        super().__init__()
        from rigproto.wlr_virtual_pointer_unstable_v1 import ZwlrVirtualPointerManagerV1
        self.pointer = self.bind(ZwlrVirtualPointerManagerV1, 2).create_virtual_pointer(None)
        self.display.roundtrip()

    def _now(self):
        return int(time.monotonic() * 1000) & 0xFFFFFFFF

    def move(self, x, y):
        self.pointer.motion_absolute(self._now(), round(x), round(y), W, H)
        self.pointer.frame()
        self.display.roundtrip()

    def button(self, name, pressed):
        self.pointer.button(self._now(), CODES[name], int(pressed))
        self.pointer.frame()
        self.display.roundtrip()


class KwinPointer(Wayland, Keys):
    def key(self, code, pressed):
        self.fake.keyboard_key(code, int(pressed))
        self.display.roundtrip()

    def wheel(self, steps):
        self.fake.axis(0, 15.0 * steps)
        self.display.roundtrip()

    def __init__(self):
        super().__init__()
        from rigproto.fake_input import OrgKdeKwinFakeInput
        self.fake = self.bind(OrgKdeKwinFakeInput, 4)
        self.fake.authenticate("sidekick test rig", "pointer for the tests")
        self.display.roundtrip()

    def move(self, x, y):
        self.fake.pointer_motion_absolute(x, y)
        self.display.roundtrip()

    def button(self, name, pressed):
        self.fake.button(CODES[name], int(pressed))
        self.display.roundtrip()

    def finger(self, *place):
        """Puts a finger there, moves it there, or lifts it without a place."""
        if not place:
            self.fake.touch_up(1)
        elif self.touching:
            self.fake.touch_motion(1, *place)
        else:
            self.fake.touch_down(1, *place)
        self.touching = bool(place)
        self.fake.touch_frame()
        self.display.roundtrip()

    touching = False


class XPointer(Keys):
    def __init__(self):
        # Not xdotool for keys: it goes back to the first layout with each of them.
        self.x, self.xtest = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
        self.x.XOpenDisplay.restype = ctypes.c_void_p
        self.display = ctypes.c_void_p(self.x.XOpenDisplay(None))

    def key(self, code, pressed):
        self.xtest.XTestFakeKeyEvent(self.display, code + 8, int(pressed), 0)
        self.x.XSync(self.display, 0)

    def wheel(self, steps):
        for _ in range(abs(steps)):
            self._do("click", 5 if steps > 0 else 4)

    def _do(self, *args):
        subprocess.run(["xdotool", *map(str, args)], check=True)

    def move(self, x, y):
        self._do("mousemove", round(x), round(y))

    def button(self, name, pressed):
        self._do("mousedown" if pressed else "mouseup", {"left": 1, "middle": 2, "right": 3}[name])


class Mutter(Keys):
    """GNOME's remote desktop session: its pointer, and its screencast as the camera."""
    def __init__(self):
        import gi
        gi.require_version("Gst", "1.0")
        gi.require_version("GstApp", "1.0")
        from gi.repository import Gio, GLib, Gst, GstApp  # noqa: F401
        self.Gio, self.GLib, self.Gst = Gio, GLib, Gst
        Gst.init(None)
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        rd, sc = "org.gnome.Mutter.RemoteDesktop", "org.gnome.Mutter.ScreenCast"
        self.session, = self.call(rd, "/org/gnome/Mutter/RemoteDesktop", rd, "CreateSession")
        sid, = self.call(rd, self.session, "org.freedesktop.DBus.Properties", "Get",
                         GLib.Variant("(ss)", (rd + ".Session", "SessionId")))
        cast, = self.call(sc, "/org/gnome/Mutter/ScreenCast", sc, "CreateSession",
                          GLib.Variant("(a{sv})", ({"remote-desktop-session-id": GLib.Variant("s", sid)},)))
        self.stream, = self.call(sc, cast, sc + ".Session", "RecordMonitor",
                                 GLib.Variant("(sa{sv})", ("", {"cursor-mode": GLib.Variant("u", 0)})))
        node = []
        loop = GLib.MainLoop()
        self.bus.signal_subscribe(sc, sc + ".Stream", "PipeWireStreamAdded", self.stream, None, 0,
                                  lambda *a: node.append(a[5].unpack()[0]))
        threading.Thread(target=loop.run, daemon=True).start()
        self.call(rd, self.session, rd + ".Session", "Start")
        until(lambda: node, 10, "Mutter's screencast stream")
        self.last = None
        self.pipe = Gst.parse_launch(f"pipewiresrc path={node[0]} ! videoconvert ! video/x-raw,format=RGB ! "
                                     "appsink name=sink emit-signals=true sync=false max-buffers=1 drop=true")
        self.pipe.get_by_name("sink").connect("new-sample", self._frame)
        self.pipe.set_state(Gst.State.PLAYING)
        until(lambda: self.last is not None, 10, "the first screencast frame")

    def call(self, dest, path, iface, method, args=None):
        return self.bus.call_sync(dest, path, iface, method, args, None, 0, 5000, None).unpack()

    def _frame(self, sink):
        sample = sink.emit("pull-sample")
        s, buf = sample.get_caps().get_structure(0), sample.get_buffer()
        w, h = s.get_value("width"), s.get_value("height")
        ok, m = buf.map(self.Gst.MapFlags.READ)
        if ok:
            a = np.frombuffer(m.data, np.uint8)
            stride = len(a) // h
            self.last = a.reshape(h, stride)[:, :w * 3].reshape(h, w, 3).copy()
            buf.unmap(m)
        return self.Gst.FlowReturn.OK

    def _notify(self, method, sig, *args):
        self.call("org.gnome.Mutter.RemoteDesktop", self.session, "org.gnome.Mutter.RemoteDesktop.Session",
                  method, self.GLib.Variant(sig, args))

    def move(self, x, y):
        self._notify("NotifyPointerMotionAbsolute", "(sdd)", self.stream, float(x), float(y))

    def button(self, name, pressed):
        self._notify("NotifyPointerButton", "(ib)", CODES[name], pressed)

    def key(self, code, pressed):
        self._notify("NotifyKeyboardKeycode", "(ub)", code, pressed)

    def wheel(self, steps):
        self._notify("NotifyPointerAxisDiscrete", "(ui)", 0, steps)

    def shot(self):
        return self.last


def until(ready, seconds, what):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if (value := ready()):
            return value
        time.sleep(0.02)
    raise TimeoutError(f"waited {seconds} s for {what}")


def grim():
    png = subprocess.run(["grim", "-"], check=True, stdout=subprocess.PIPE).stdout
    return np.asarray(Image.open(io.BytesIO(png)).convert("RGB"))


def kwin_shot():
    from gi.repository import Gio, GLib
    r, w = os.pipe()
    data = []
    def read():
        with os.fdopen(r, "rb") as f:
            data.append(f.read())
    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    fds = Gio.UnixFDList.new()
    fds.append(w)
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    name = "org.kde.KWin.ScreenShot2"
    reply, _ = bus.call_with_unix_fd_list_sync("org.kde.KWin", "/org/kde/KWin/ScreenShot2", name, "CaptureWorkspace",
                                               GLib.Variant("(a{sv}h)", ({}, 0)), None, 0, 5000, fds, None)
    os.close(w)
    for fd in fds.steal_fds():  # the list holds its own copy, and the reader waits for the last one to close
        os.close(fd)
    reader.join(5)
    m = reply.unpack()[0]
    a = np.frombuffer(data[0], np.uint8).reshape(m["height"], m["stride"])[:, :m["width"] * 4]
    a = a.reshape(m["height"], m["width"], 4)
    # Qt's image formats: 16 to 18 are stored as RGBA, 4 to 6 as BGRA.
    if m["format"] in (16, 17, 18):
        return a[:, :, :3].copy()
    assert m["format"] in (4, 5, 6), f"unknown screenshot format {m['format']}"
    return a[:, :, 2::-1].copy()


def xgrab():
    return np.asarray(ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).convert("RGB"))


def open_devices(rig):
    """(pointer, camera) for this rig."""
    if rig in ("sway", "labwc"):
        return WlrPointer(), grim
    if rig == "kwin":
        return KwinPointer(), kwin_shot
    if rig == "mutter":
        m = Mutter()
        return m, m.shot
    return XPointer(), xgrab
