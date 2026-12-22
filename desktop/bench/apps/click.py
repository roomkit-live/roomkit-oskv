"""click-one: six labelled buttons; the seed sets their places."""
from fixture import Gtk, paint, record, run, seeded

COLORS = {
    "Continue": "#1565c0",
    "Back": "#5d4037",
    "Help": "#00838f",
    "Later": "#6a1b9a",
    "Close": "#455a64",
    "More": "#9e6b00",
}

labels = list(COLORS)
seeded().shuffle(labels)
grid = Gtk.Grid(row_spacing=40, column_spacing=40, row_homogeneous=True, column_homogeneous=True)
for i, label in enumerate(labels):
    button = Gtk.Button(label=label, hexpand=True, vexpand=True)
    paint(button, label.lower(), COLORS[label])
    button.connect("clicked", lambda _, name=label: record(f"clicked {name}"))
    grid.attach(button, i % 3, i // 3, 1, 1)
run("Choices", grid)
