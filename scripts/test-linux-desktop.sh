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
source scripts/fixture-session.sh
fixture_prepare
fixture_session 65 "$fixture_bin" "${1:-}" "$scale" <<'SESSION'
fixture_settings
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
fixture_desktop "$3"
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
fixture_consent &
"$1" --ignored --exact platform::linux::tests::isolated_portal --nocapture
SESSION
