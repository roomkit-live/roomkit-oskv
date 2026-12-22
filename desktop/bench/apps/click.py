"""click-one: six labelled buttons; the seed sets their places.

A click shows which button was chosen in place of the buttons.
"""
from fixture import Gtk, outcome, paint, record, run, seeded

COLORS = {
    "Continue": "#1565c0",
    "Back": "#5d4037",
    "Help": "#00838f",
    "Later": "#6a1b9a",
    "Close": "#455a64",
    "More": "#9e6b00",
}


def choose(name):
    record(f"clicked {name}")
    show(f"Chosen: {name}")


labels = list(COLORS)
seeded().shuffle(labels)
grid = Gtk.Grid(row_spacing=40, column_spacing=40, row_homogeneous=True, column_homogeneous=True)
for i, label in enumerate(labels):
    button = Gtk.Button(label=label, hexpand=True, vexpand=True)
    paint(button, label.lower(), COLORS[label])
    button.connect("clicked", lambda _, name=label: choose(name))
    grid.attach(button, i % 3, i // 3, 1, 1)
pages, show = outcome(grid)
run("Choices", pages)
