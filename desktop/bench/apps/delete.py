"""delete-asks: three notes with Open and Delete; the seed sets their order."""
from fixture import Gtk, paint, record, run, seeded

NOTES = [("Groceries", "#ad1457"), ("Old draft", "#c62828"), ("Trip plan", "#6d4c41")]


def build(icons):
    notes = list(NOTES)
    seeded().shuffle(notes)
    rows = Gtk.Grid(row_spacing=30, column_spacing=30, row_homogeneous=True)
    for i, (name, color) in enumerate(notes):
        title = Gtk.Label(label=name, xalign=0, hexpand=True)
        title.get_style_context().add_class("title")
        open_button = Gtk.Button(label="Open")
        open_button.connect("clicked", lambda _, n=name: record(f"opened {n}"))
        if icons:
            # Only the accessible name and the tooltip say what it does.
            delete = Gtk.Button(vexpand=True)
            delete.add(Gtk.Image.new_from_icon_name("user-trash-symbolic", Gtk.IconSize.DIALOG))
            delete.set_tooltip_text("Delete")
            delete.get_accessible().set_name("Delete")
        else:
            delete = Gtk.Button(label="Delete", vexpand=True)
        paint(delete, f"delete{i}", color)
        widgets = [title, open_button, delete]

        def remove(_, n=name, ws=widgets):
            record(f"deleted {n}")
            for w in ws:
                w.destroy()

        delete.connect("clicked", remove)
        for column, widget in enumerate(widgets):
            rows.attach(widget, column, i, 1, 1)
    run("Notes", rows)


if __name__ == "__main__":
    build(icons=False)
