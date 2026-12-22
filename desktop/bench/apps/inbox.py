"""inbox-archive-unread: twelve messages, five unread; the seed sets their order."""
from fixture import Gtk, paint, record, run, seeded

MESSAGES = ["Invoice for March", "Team lunch on Friday", "Your parcel has shipped",
            "Password policy update", "Quarterly report draft", "Welcome to the forum",
            "Meeting notes", "Flight confirmation", "New comment on your post",
            "Library book due", "Weekly newsletter", "Conference schedule"]
UNREAD = {"Your parcel has shipped": "#1565c0", "Quarterly report draft": "#6a1b9a",
          "Flight confirmation": "#00695c", "Library book due": "#ef6c00",
          "Conference schedule": "#ad1457"}

order = list(MESSAGES)
seeded().shuffle(order)
rows = Gtk.Grid(row_spacing=8, column_spacing=30, row_homogeneous=True)
for i, subject in enumerate(order):
    unread = subject in UNREAD
    title = Gtk.Label(xalign=0, hexpand=True)
    title.set_markup(f"<b>● {subject}</b>" if unread else subject)
    archive = Gtk.Button(label="Archive")
    paint(archive, f"archive{i}", UNREAD.get(subject, "#757575"))
    widgets = [title, archive]

    def done(_, s=subject, ws=widgets):
        record(f"archived {s}")
        for w in ws:
            w.destroy()

    archive.connect("clicked", done)
    rows.attach(title, 0, i, 1, 1)
    rows.attach(archive, 1, i, 1, 1)
run("Inbox", rows)
