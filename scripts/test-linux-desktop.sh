#!/usr/bin/env bash
# Run the portal and all input inside a disposable GNOME session. This test
# never starts the OSKV UI, a model, a voice provider or a hardware monitor.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
cleanup() {
    # The document portal unmounts asynchronously when the private bus exits.
    for _ in {1..40}; do
        if ! mountpoint -q "$work/run/doc"; then break; fi
        sleep .1
    done
    rm -r --one-file-system -- "$work"
}
trap cleanup EXIT
cargo test --locked --bin oskv --no-run --message-format=json-render-diagnostics >"$work/build"
bin=$(python3 - "$work/build" <<'PY'
import json, sys
with open(sys.argv[1]) as build:
    print(next(obj["executable"] for obj in map(json.loads, build) if obj.get("executable")))
PY
)
mkdir -m 700 "$work/run" "$work/config" "$work/config/oskv"
touch "$work/fixture"
env -i PATH=/usr/bin:/bin HOME="$work" XDG_RUNTIME_DIR="$work/run" LANG=C.UTF-8 \
    XDG_CONFIG_HOME="$work/config" XDG_SESSION_TYPE=wayland XDG_SESSION_DESKTOP=gnome \
    XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_ID=oskv-fixture GSETTINGS_BACKEND=keyfile \
    GIO_USE_VFS=local GIO_USE_VOLUME_MONITOR=unix \
    timeout --kill-after=4 65 dbus-run-session -- bash -seu -- "$bin" <<'SESSION'
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
gsettings set org.gnome.desktop.media-handling automount false
gsettings set org.gnome.desktop.interface enable-animations false
gsettings set org.gnome.desktop.input-sources sources "[('xkb', 'ca')]"
pipewire &
wireplumber -p policy &
gnome-shell --wayland --headless --virtual-monitor=1440x900 --wayland-display=oskv-fixture >"$HOME/shell" 2>&1 &
for i in {1..50}; do
    if test -S "$XDG_RUNTIME_DIR/oskv-fixture"; then break; fi
    sleep .2
done
test -S "$XDG_RUNTIME_DIR/oskv-fixture"
sleep 1
export WAYLAND_DISPLAY=oskv-fixture GDK_BACKEND=wayland
DISPLAY=$(sed -n 's/.*Using public X11 display \(:[0-9]*\),.*/\1/p' "$HOME/shell" | head -1)
XAUTHORITY=$(find "$XDG_RUNTIME_DIR" -name '.mutter-Xwaylandauth.*' | head -1)
test -n "$DISPLAY" && test -f "$XAUTHORITY" || exit 1
export DISPLAY XAUTHORITY
dbus-update-activation-environment DISPLAY XAUTHORITY WAYLAND_DISPLAY GDK_BACKEND
busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.RemoteDesktop >/dev/null
sleep 2
python3 - <<'PY' &
from pathlib import Path
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk

def record(value):
    with (Path.home() / "events").open("a") as handle:
        print(value, file=handle)

window = Gtk.Window(title="Test notes")
window.fullscreen()
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
button = Gtk.Button(label="Click here")
entry = Gtk.Entry()
button.connect("clicked", lambda _: record("clicked"))
entry.connect("activate", lambda field: record(field.get_text()))
for widget in [button, entry]:
    box.pack_start(widget, True, True, 0)
window.add(box)
window.show_all()
button.grab_focus()
Gtk.main()
PY
sleep 1
# Respond only to the first prompt on the private test bus.
python3 - <<'PY' &
from pathlib import Path
import os, time, gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi as A

assert (Path.home() / "fixture").exists()
assert os.environ["WAYLAND_DISPLAY"] == "oskv-fixture"
A.init()

def controls(node, depth=0):
    if not node or depth > 22:
        return
    yield node
    for i in range(min(35, node.get_child_count())):
        yield from controls(node.get_child_at_index(i), depth+1)

desktop = A.get_desktop(0)
for _ in range(25):
    time.sleep(.25)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        if app.get_name() != "xdg-desktop-portal-gnome":
            continue
        for node in controls(app):
            if node.get_role_name() == "switch" and node.get_name() == "Allow Remote Interaction":
                if node.get_n_actions() and not node.get_state_set().contains(A.StateType.CHECKED):
                    assert node.do_action(0)
                    time.sleep(.35)
            elif node.get_role_name() == "button" and node.get_name() == "Share":
                assert node.do_action(0)
                raise SystemExit
raise SystemExit("No test portal dialog")
PY
"$1" --ignored --exact platform::linux::tests::isolated_portal --nocapture
SESSION
