#!/usr/bin/env bash
# Run the portal and all input inside a disposable GNOME session. This test
# never starts the OSKV UI, a model, a voice provider or a hardware monitor.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
    ""|--chrome) ;;
    *) echo "Usage: $0 [--chrome]" >&2; exit 2 ;;
esac
scale=${OSKV_TEST_SCALE:-1}
case "$scale" in 1|2) ;; *) echo "Expected OSKV_TEST_SCALE=1 or 2" >&2; exit 2 ;; esac
work=$(mktemp -d)
cleanup() {
    # The document portal unmounts asynchronously when the private bus exits.
    for _ in {1..40}; do
        if ! mountpoint -q "$work/run/doc"; then break; fi
        sleep .1
    done
    # Chrome can still write to its profile while it stops.
    for _ in {1..20}; do
        if rm -r --one-file-system -- "$work" 2>/dev/null; then return; fi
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
env -i PATH=/usr/bin:/bin HOME="$work" TMPDIR="$work" XDG_RUNTIME_DIR="$work/run" LANG=C.UTF-8 \
    XDG_CONFIG_HOME="$work/config" XDG_SESSION_TYPE=wayland XDG_SESSION_DESKTOP=gnome \
    XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_ID=oskv-fixture GSETTINGS_BACKEND=keyfile \
    GIO_USE_VFS=local GIO_USE_VOLUME_MONITOR=unix \
    timeout --kill-after=4 65 dbus-run-session -- bash -seu -- "$bin" "${1:-}" "$scale" <<'SESSION'
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
gsettings set org.gnome.desktop.media-handling automount false
gsettings set org.gnome.desktop.interface enable-animations false
gsettings set org.gnome.desktop.input-sources sources "[('xkb', 'ca')]"
if test -f /usr/share/gnome-shell/extensions/ubuntu-dock@ubuntu.com/metadata.json; then
    launch="/usr/bin/touch \"$HOME/opened\""
    if test "$2" = --chrome; then
        command -v google-chrome >/dev/null || { echo "Google Chrome is required" >&2; exit 1; }
        # Only the visible, focused test page paints the color checked in PipeWire.
        cat > "$HOME/fixture.html" <<'HTML'
<!doctype html><title>OSKV browser test</title><body>
<div id="pane" style="position:fixed;right:0;bottom:0;width:45vw;height:45vh;overflow:auto">
    <div style="height:50000px"></div>
</div>
<script>
function paint() {
    const offset = Math.min(239, Math.round(document.getElementById('pane').scrollTop / 50))
    document.body.style.background = document.hasFocus() && !document.hidden
        ? 'rgb(' + (16 + offset) + ', 207, 164)' : 'white'
    requestAnimationFrame(paint)
}
paint()
</script>
HTML
        launch="google-chrome --ozone-platform=wayland --start-maximized --no-first-run --no-default-browser-check"
        launch+=" --user-data-dir=\"$HOME/disposable\" --password-store=basic --disable-sync"
        launch+=" --disable-background-networking --disable-component-update --proxy-server=http://127.0.0.1:9"
        launch+=" \"file://$HOME/fixture.html\""
    fi
    mkdir -p "$HOME/.local/share/applications"
    cat > "$HOME/.local/share/applications/fixture-browser.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Test Browser
Icon=web-browser
Exec=$launch
EOF
    gsettings set org.gnome.shell favorite-apps "['fixture-browser.desktop']"
    gsettings set org.gnome.shell enabled-extensions "['ubuntu-dock@ubuntu.com']"
    gsettings set org.gnome.shell.extensions.dash-to-dock dock-position LEFT
    gsettings set org.gnome.shell.extensions.dash-to-dock dock-fixed true
    gsettings set org.gnome.shell.extensions.dash-to-dock dash-max-icon-size 48
    gsettings set org.gnome.shell.extensions.dash-to-dock extend-height true
elif test "$2" = --chrome; then
    echo "Ubuntu Dock is required for --chrome" >&2
    exit 1
fi
pipewire &
wireplumber -p policy &
gnome-shell --wayland --headless --virtual-monitor="$((1440 * $3))x$((900 * $3))" --wayland-display=oskv-fixture >"$HOME/shell" 2>&1 &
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
# Change only the virtual monitor on the private session bus.
if test "$3" = 2; then
    python3 - <<'PYTHON'
import dbus
name = 'org.gnome.Mutter.DisplayConfig'
config = dbus.Interface(dbus.SessionBus().get_object(name, '/org/gnome/Mutter/DisplayConfig'), name)
serial, (monitor,), _, _ = config.GetCurrentState()
mode = next(m for m in monitor[1] if m[6].get('is-current'))
assert mode[1:3] == (2880, 1800)
config.ApplyMonitorsConfig(serial, 1, [(0, 0, 2., 0, True, [(monitor[0][0], mode[0], {})])], {})
PYTHON
fi
busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.RemoteDesktop >/dev/null
sleep 2
python3 - <<'PY' &
from pathlib import Path
import time
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk

def record(value):
    with (Path.home() / "events").open("a") as handle:
        print(value, file=handle)

window = Gtk.Window(title="Test notes")
window.maximize()
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
button = Gtk.Button(label="Click here")
entry = Gtk.Entry()

def freeze():
    # An application that is too busy to describe its own controls.
    request = Path.home() / "freeze"
    if request.exists():
        request.unlink()
        time.sleep(1)
    return True

dialog = Gtk.Window(title="Old notes", transient_for=window)
dialog.set_default_size(400, 300)
content = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
bar, menu = Gtk.MenuBar(), Gtk.MenuItem(label="Edit the selected notes")
menu.set_submenu(Gtk.Menu())
for label in ["Rename", "Delete"]:
    menu.get_submenu().append(Gtk.MenuItem(label=label))
bar.append(menu)
content.pack_start(bar, False, False, 0)
content.pack_start(Gtk.Button(label="Delete"), True, True, 0)
dialog.add(content)
content.show_all()
menu.get_submenu().show_all()

def show_dialog():
    dialog.set_visible((Path.home() / "dialog").exists())
    return True

def refresh():
    if not (Path.home() / "refresh").exists():
        return True
    css = Gtk.CssProvider()
    css.load_from_data(b"button { background: #152546; }")
    button.get_style_context().add_provider(css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    return False

def advance(field):
    # A field that gives the keyboard to a button by itself.
    advancing = (Path.home() / "advance").exists() and len(field.get_text()) > 5
    button.set_label("Delete" if advancing else "Click here")
    if advancing:
        button.grab_focus()

GLib.timeout_add(50, refresh)
GLib.timeout_add(20, freeze)
GLib.timeout_add(20, show_dialog)
button.connect("clicked", lambda _: record("clicked"))
entry.connect("changed", advance)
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
        if not app or app.get_name() != "xdg-desktop-portal-gnome":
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
