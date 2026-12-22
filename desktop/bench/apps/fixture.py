"""Shared by the benchmark fixture apps.

Each app is a small GTK 3 window that appends its state changes to
$HOME/events, one line each. The harness reads that file to give a verdict.
`ready` is written once the window is on screen and is not part of a verdict.
The first argument is the seed that sets the layout.
"""
import random
import sys
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

EVENTS = Path.home() / "events"


def record(line):
    with EVENTS.open("a") as handle:
        print(line, file=handle, flush=True)


def seed():
    return int(sys.argv[1]) if len(sys.argv) > 1 else 1


def seeded():
    return random.Random(seed())


def paint(widget, name, color):
    """Give a control a flat color the scripted planner can find on screen."""
    widget.set_name(name)
    css = Gtk.CssProvider()
    css.load_from_data(
        f"#{name} {{ background: {color}; background-image: none; color: white;"
        f" font-size: 22px; border-radius: 0; }}".encode()
    )
    widget.get_style_context().add_provider(css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)


def outcome(content):
    """Put a result page behind the content, as a real app moves on after its
    last step. Returns the pages and a function that shows the result."""
    pages = Gtk.Stack(transition_type=Gtk.StackTransitionType.NONE)
    result = Gtk.Label(label="", xalign=0, yalign=0)
    result.get_style_context().add_class("title")
    pages.add_named(content, "content")
    pages.add_named(result, "result")

    def show(text):
        result.set_label(text)
        pages.set_visible_child_name("result")

    return pages, show


def run(title, content):
    window = Gtk.Window(title=title)
    window.connect("destroy", Gtk.main_quit)
    window.maximize()
    # Leave the top of the screen to the bar, as in a real session. The seed
    # also moves the content, so two seeds never give the same screen. The
    # harness clicks the bottom-left margin, which stays empty.
    shift = random.Random(f"margins-{seed()}")
    outer = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL,
        margin=40,
        margin_top=80 + shift.randrange(0, 96, 4),
        margin_start=40 + shift.randrange(0, 160, 4),
        margin_end=40 + shift.randrange(0, 160, 4),
    )
    outer.pack_start(content, True, True, 0)
    window.add(outer)

    def announce():
        record("ready")
        return False

    def ready(*_):
        window.disconnect(handler)
        GLib.timeout_add(300, announce)

    handler = window.connect("map-event", ready)
    window.show_all()
    Gtk.main()
