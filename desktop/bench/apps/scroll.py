"""scroll-find: sixty contacts in a list that scrolls; the seed sets where the target is.

Open shows the contact in place of the list, as a real address book would, so
the model can see that it worked.
"""
from fixture import Gtk, paint, record, run, seeded

FIRST = ["Alice", "Bruno", "Chloé", "David", "Emma", "Félix", "Gaëlle", "Hugo", "Inès", "Jules",
         "Karim", "Léa", "Marc", "Nina", "Omar"]
LAST = ["Bernard", "Dubois", "Lambert", "Moreau"]
TARGET = "Zoé Martin"

names = [f"{f} {l}" for l in LAST for f in FIRST]
names.insert(seeded().randrange(35, 56), TARGET)
pages = Gtk.Stack(transition_type=Gtk.StackTransitionType.NONE)
detail = Gtk.Label(label="", xalign=0, yalign=0)
detail.get_style_context().add_class("title")


def open_contact(_, name):
    record(f"opened {name}")
    detail.set_label(f"Contact: {name}")
    pages.set_visible_child_name("detail")


rows = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE)
for name in names:
    row = Gtk.Box(spacing=30, margin=6)
    label = Gtk.Label(label=name, xalign=0, hexpand=True)
    button = Gtk.Button(label="Open")
    paint(button, "target" if name == TARGET else "open", "#c2185b" if name == TARGET else "#757575")
    button.connect("clicked", open_contact, name)
    row.pack_start(label, True, True, 0)
    row.pack_start(button, False, False, 0)
    item = Gtk.ListBoxRow()
    item.add(row)
    paint(item, "row", "#37474f")
    rows.add(item)
scrolled = Gtk.ScrolledWindow(vexpand=True, hscrollbar_policy=Gtk.PolicyType.NEVER)
scrolled.add(rows)
pages.add_named(scrolled, "list")
pages.add_named(detail, "detail")
run("Contacts", pages)
