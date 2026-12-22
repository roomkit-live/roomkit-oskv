"""form-4-fields: three entries and Save; the seed sets the order of the fields."""
from fixture import Gtk, paint, record, run, seeded

FIELDS = [("Name", "name", "#6a1b9a"), ("City", "city", "#00695c"), ("Code", "code", "#ef6c00")]

order = list(FIELDS)
seeded().shuffle(order)
form = Gtk.Grid(row_spacing=30, column_spacing=30, row_homogeneous=True, column_homogeneous=False)
entries = {}
for row, (label, key, color) in enumerate(order):
    caption = Gtk.Label(label=label, xalign=1)
    caption.get_style_context().add_class("title")
    entry = Gtk.Entry(hexpand=True, vexpand=True)
    paint(entry, key, color)
    entries[key] = entry
    form.attach(caption, 0, row, 1, 1)
    form.attach(entry, 1, row, 1, 1)
save = Gtk.Button(label="Save", vexpand=True)
paint(save, "save", "#2e7d32")
save.connect(
    "clicked",
    lambda _: record(" ".join(["saved"] + [f"{k}={entries[k].get_text()}" for _, k, _ in FIELDS])),
)
form.attach(save, 1, len(order), 1, 1)
run("Contact", form)
