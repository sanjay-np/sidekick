"""The window below her: a fixed pattern that writes every press, motion while pressed and release, and every key."""
import json, sys
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, Gdk

CELL = 20
LIGHT, DARK = (0xE8, 0xF0, 0xD8), (0x9A, 0xD0, 0xB0)
log = open(sys.argv[1], "a", buffering=1)


def draw(widget, cr):
    w, h = widget.get_allocated_width(), widget.get_allocated_height()
    for row in range(h // CELL + 1):
        for col in range(w // CELL + 1):
            cr.set_source_rgb(*[c / 255 for c in (LIGHT if (row + col) % 2 else DARK)])
            cr.rectangle(col * CELL, row * CELL, CELL, CELL)
            cr.fill()


def note(kind):
    def handler(_widget, e):
        log.write(json.dumps({"kind": kind, "x": e.x, "y": e.y, "button": getattr(e, "button", 0)}) + "\n")
    return handler


window = Gtk.Window(title="rig-window")
window.set_decorated(False)
window.set_default_size(1280, 720)
area = Gtk.DrawingArea()
area.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.BUTTON_RELEASE_MASK | Gdk.EventMask.BUTTON_MOTION_MASK)
area.connect("draw", draw)
area.connect("button-press-event", note("down"))
area.connect("button-release-event", note("up"))
area.connect("motion-notify-event", note("move"))
area.connect("size-allocate", lambda _w, a: log.write(json.dumps({"kind": "size", "w": a.width, "h": a.height}) + "\n"))
window.add(area)
window.connect("destroy", Gtk.main_quit)
# The tests type nothing private.
window.connect("key-press-event", lambda _w, e: log.write(json.dumps({"kind": "key", "sym": Gdk.keyval_name(e.keyval)}) + "\n"))
window.maximize()
window.show_all()
Gtk.main()
