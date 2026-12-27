"""Tells Mutter the keyboard layouts, in place of systemd's localed, which is where it asks."""
import os
from gi.repository import Gio, GLib

names = {"X11Layout": os.environ["XKB_DEFAULT_LAYOUT"], "X11Options": os.environ["XKB_DEFAULT_OPTIONS"],
         "X11Model": "pc105", "X11Variant": ",,"}
node = Gio.DBusNodeInfo.new_for_xml('<node><interface name="org.freedesktop.locale1">' + "".join(
    f'<property name="{name}" type="s" access="read"/>' for name in names) + "</interface></node>")
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
bus.register_object("/org/freedesktop/locale1", node.interfaces[0], None,
                    lambda _c, _s, _p, _i, name: GLib.Variant("s", names[name]), None)
Gio.bus_own_name_on_connection(bus, "org.freedesktop.locale1", 0, None, None)
GLib.MainLoop().run()
