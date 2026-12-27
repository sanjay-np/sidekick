"""A pretended media player on the session bus. Each line on stdin is its new PlaybackStatus."""
import sys
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

OBJECT, PLAYER = "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player"
NODE = Gio.DBusNodeInfo.new_for_xml(f"""<node><interface name="{PLAYER}">
  <property name="PlaybackStatus" type="s" access="read"/><property name="Metadata" type="a{{sv}}" access="read"/>
</interface></node>""")
values = {"PlaybackStatus": GLib.Variant("s", "Stopped"),
          "Metadata": GLib.Variant("a{sv}", {"xesam:title": GLib.Variant("s", "a private title")})}
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
loop = GLib.MainLoop()


def order(source, _condition):
    if not (line := source.readline()):
        loop.quit()
        return False
    values["PlaybackStatus"] = GLib.Variant("s", line.strip())
    news = GLib.Variant("(sa{sv}as)", (PLAYER, values, []))
    bus.emit_signal(None, OBJECT, "org.freedesktop.DBus.Properties", "PropertiesChanged", news)
    return True


bus.register_object(OBJECT, NODE.interfaces[0], None, lambda _bus, _to, _path, _interface, name: values[name], None)
Gio.bus_own_name_on_connection(bus, "org.mpris.MediaPlayer2.rig", Gio.BusNameOwnerFlags.NONE,
                               lambda *_: print("ready", flush=True), lambda *_: loop.quit())
GLib.io_add_watch(sys.stdin, GLib.IO_IN | GLib.IO_HUP, order)
loop.run()
