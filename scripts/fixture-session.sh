# Shared by scripts/test-linux-desktop.sh and scripts/bench-linux.sh. Source it from bash.
# It runs a disposable GNOME Shell with its own session bus, PipeWire and portal, so
# nothing reaches the real desktop. This file only defines functions: it is also read
# inside the session.

# Build the test binary and create the private home. Sets fixture_work and fixture_bin.
fixture_prepare() {
    fixture_work=$(mktemp -d)
    trap fixture_cleanup EXIT
    cargo test --locked --bin oskv --no-run --message-format=json-render-diagnostics >"$fixture_work/build"
    fixture_bin=$(python3 - "$fixture_work/build" <<'PY'
import json, sys
with open(sys.argv[1]) as build:
    print(next(obj["executable"] for obj in map(json.loads, build) if obj.get("executable")))
PY
)
    mkdir -m 700 "$fixture_work/run" "$fixture_work/config" "$fixture_work/config/oskv"
    touch "$fixture_work/fixture"
}

fixture_cleanup() {
    # The document portal unmounts asynchronously when the private bus exits.
    for _ in {1..40}; do
        if ! mountpoint -q "$fixture_work/run/doc"; then break; fi
        sleep .1
    done
    # Chrome can still write to its profile while it stops.
    for _ in {1..20}; do
        if rm -r --one-file-system -- "$fixture_work" 2>/dev/null; then return; fi
        sleep .1
    done
    rm -r --one-file-system -- "$fixture_work"
}

# fixture_session SECONDS ARG... runs the bash script on standard input in a clean
# environment and a private session bus, with ARG... as its positional parameters.
# The functions below are defined there. Open file descriptors are inherited.
fixture_session() {
    local seconds=$1 library=${BASH_SOURCE[0]}
    shift
    { cat "$library"; echo "trap 'kill \$(jobs -p) 2>/dev/null || true' EXIT"; cat; } |
        env -i PATH=/usr/bin:/bin HOME="$fixture_work" TMPDIR="$fixture_work" \
            XDG_RUNTIME_DIR="$fixture_work/run" LANG=C.UTF-8 XDG_CONFIG_HOME="$fixture_work/config" \
            XDG_SESSION_TYPE=wayland XDG_SESSION_DESKTOP=gnome XDG_CURRENT_DESKTOP=GNOME \
            XDG_SESSION_ID=oskv-fixture GSETTINGS_BACKEND=keyfile GIO_USE_VFS=local \
            GIO_USE_VOLUME_MONITOR=unix \
            timeout --kill-after=4 "$seconds" dbus-run-session -- bash -seu -- "$@"
}

# Inside the session: settings that every fixture needs, before GNOME Shell starts.
fixture_settings() {
    gsettings set org.gnome.desktop.media-handling automount false
    gsettings set org.gnome.desktop.interface enable-animations false
    gsettings set org.gnome.desktop.input-sources sources "[('xkb', 'ca')]"
}

# Inside the session: start PipeWire and a headless GNOME Shell at scale 1 or 2, then wait
# for XWayland and the portal.
fixture_desktop() {
    local scale=$1
    pipewire &
    wireplumber -p policy &
    gnome-shell --wayland --headless --virtual-monitor="$((1440 * scale))x$((900 * scale))" \
        --wayland-display=oskv-fixture >"$HOME/shell" 2>&1 &
    for _ in {1..50}; do
        if test -S "$XDG_RUNTIME_DIR/oskv-fixture"; then break; fi
        sleep .2
    done
    test -S "$XDG_RUNTIME_DIR/oskv-fixture"
    sleep 1
    export WAYLAND_DISPLAY=oskv-fixture GDK_BACKEND=wayland
    DISPLAY=$(sed -n 's/.*Using public X11 display \(:[0-9]*\),.*/\1/p' "$HOME/shell" | head -1)
    XAUTHORITY=$(find "$XDG_RUNTIME_DIR" -name '.mutter-Xwaylandauth.*' | head -1)
    test -n "$DISPLAY" && test -f "$XAUTHORITY" || return 1
    export DISPLAY XAUTHORITY
    dbus-update-activation-environment DISPLAY XAUTHORITY WAYLAND_DISPLAY GDK_BACKEND
    # Change only the virtual monitor on the private session bus.
    if test "$scale" = 2; then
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
    busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop \
        org.freedesktop.portal.RemoteDesktop >/dev/null
    sleep 2
}

# Inside the session: grant the first portal prompt on the private bus, then exit.
fixture_consent() {
    python3 - <<'PY'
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
}
