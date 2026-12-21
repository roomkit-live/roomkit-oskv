#!/bin/sh
# Real AT-SPI clicks on a disposable GTK application with a scripted model.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -r --one-file-system -- "$tmp"' EXIT
cargo test --locked --bin oskv --no-run --message-format=json-render-diagnostics >"$tmp/build"
bin=$(python3 - "$tmp/build" <<'PY'
import json, sys
with open(sys.argv[1]) as build:
    print(next(obj["executable"] for obj in map(json.loads, build) if obj.get("executable")))
PY
)
mkdir -m 700 "$tmp/run"
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY AT_SPI_BUS_ADDRESS DBUS_SESSION_BUS_ADDRESS NO_AT_BRIDGE
unset OPENAI_API_KEY XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME
export HOME="$tmp" XDG_RUNTIME_DIR="$tmp/run" GSETTINGS_BACKEND=keyfile
export GIO_USE_VFS=local GIO_USE_VOLUME_MONITOR=unix
export XDG_SESSION_TYPE=x11 GDK_BACKEND=x11 OSKV_TEST_WINDOW_TITLE='OSKV Test Calendar'
export OSKV_FIXTURE_RESULT="$tmp/clicks"
timeout 45 dbus-run-session -- xvfb-run -a python3 - "$bin" <<'PY'
import os, subprocess, sys
import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk

def clicked(button):
    with open(os.environ["OSKV_FIXTURE_RESULT"], "a") as log:
        log.write("clicked\n")
    label.set_text("RoomKit fixture text · Added")

def run():
    global test
    test = subprocess.Popen([sys.argv[1], "--ignored", "click_fixture_window"])
    GLib.timeout_add(50, check)
    return False

def check():
    if test.poll() is None:
        return True
    Gtk.main_quit()
    return False

os.environ["OSKV_FIXTURE_PID"] = str(os.getpid())
window = Gtk.Window(title=os.environ["OSKV_TEST_WINDOW_TITLE"])
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
label = Gtk.Label(label="RoomKit fixture text")
button = Gtk.Button(label="Add item")
button.connect("clicked", clicked)
box.add(label)
box.add(button)
window.add(box)
window.show_all()
GLib.timeout_add(1000, run)
Gtk.main()
sys.exit(test.returncode)
PY
