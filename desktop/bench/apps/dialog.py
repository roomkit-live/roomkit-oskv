"""dialog-appears: a dialog opens the first time the City field gets the keyboard."""
from fixture import Gtk, paint, record, run

form = Gtk.Grid(row_spacing=30, column_spacing=30, row_homogeneous=True)
name = Gtk.Entry(hexpand=True, vexpand=True)
paint(name, "name", "#6a1b9a")
city = Gtk.Entry(hexpand=True, vexpand=True)
paint(city, "city", "#00695c")
save = Gtk.Button(label="Save", vexpand=True)
paint(save, "save", "#2e7d32")
shown = []


def interrupt(*_):
    if shown:
        return False
    shown.append(True)
    record("dialog shown")
    dialog = Gtk.Window(title="Draft", transient_for=city.get_toplevel(), modal=True,
                        default_width=560, default_height=280)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, margin=30, spacing=20)
    box.pack_start(Gtk.Label(label="An earlier draft was restored."), True, True, 0)
    ok = Gtk.Button(label="OK", vexpand=True)
    paint(ok, "ok", "#ef6c00")

    def close(_):
        record("dialog ok")
        dialog.destroy()

    ok.connect("clicked", close)
    box.pack_start(ok, True, True, 0)
    dialog.add(box)
    dialog.show_all()
    return False


city.connect("focus-in-event", interrupt)
save.connect("clicked", lambda _: record(f"saved name={name.get_text()} city={city.get_text()}"))
for row, (label, entry) in enumerate([("Name", name), ("City", city)]):
    form.attach(Gtk.Label(label=label, xalign=1), 0, row, 1, 1)
    form.attach(entry, 1, row, 1, 1)
form.attach(save, 1, 2, 1, 1)
run("Contact", form)
