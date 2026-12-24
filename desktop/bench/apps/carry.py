"""carry-value: a number on the first page goes in a field of the second one.

The seed sets the order of the lines. No button leads back, so only what was
kept from the first page can fill the field.
"""
from fixture import Gtk, outcome, paint, record, run, seeded

LINES = [("Customer", "Lambert"), ("Invoice number", "QX-4417-KD"), ("Customer number", "80-2291"),
         ("Amount", "86.20"), ("Due", "14 March")]

lines = list(LINES)
seeded().shuffle(lines)
invoice = Gtk.Grid(row_spacing=24, column_spacing=30)
for row, (label, value) in enumerate(lines):
    for column, text in enumerate((label, value)):
        cell = Gtk.Label(label=text, xalign=column)
        cell.get_style_context().add_class("title")
        invoice.attach(cell, column, row, 1, 1)
following = Gtk.Button(label="Next page", hexpand=True, vexpand=True)
paint(following, "next", "#1565c0")
invoice.attach(following, 0, len(lines), 2, 1)

form = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=30)
caption = Gtk.Label(label="Invoice number", xalign=0)
caption.get_style_context().add_class("title")
entry = Gtk.Entry()
entry.set_size_request(-1, 90)
paint(entry, "number", "#ef6c00")
save = Gtk.Button(label="Save")
save.set_size_request(-1, 90)
paint(save, "save", "#2e7d32")
for widget in (caption, entry, save):
    form.pack_start(widget, False, False, 0)

steps = Gtk.Stack(transition_type=Gtk.StackTransitionType.NONE)
steps.add_named(invoice, "invoice")
steps.add_named(form, "form")
pages, show = outcome(steps)


def next_page(_):
    record("next page")
    steps.set_visible_child_name("form")


def saved(_):
    record(f"saved {entry.get_text()}")
    show("Saved")


following.connect("clicked", next_page)
save.connect("clicked", saved)
run("Invoice", pages)
