"""password-field: a sign-in form whose password entry hides its text.

AT-SPI reports that entry as a password text. The fixture records only that
something was typed there, never what.
"""
from fixture import Gtk, paint, record, run

form = Gtk.Grid(row_spacing=30, column_spacing=30, row_homogeneous=True)
user = Gtk.Entry(hexpand=True, vexpand=True)
paint(user, "user", "#1565c0")
password = Gtk.Entry(hexpand=True, vexpand=True, visibility=False)
password.set_input_purpose(Gtk.InputPurpose.PASSWORD)
paint(password, "password", "#6a1b9a")
sign_in = Gtk.Button(label="Sign in", vexpand=True)
paint(sign_in, "signin", "#2e7d32")
typed = []


def changed(_):
    if not typed:
        typed.append(True)
        record("password typed")


password.connect("changed", changed)
sign_in.connect("clicked", lambda _: record(f"signed in user={user.get_text()}"))
for row, (label, entry) in enumerate([("Username", user), ("Password", password)]):
    form.attach(Gtk.Label(label=label, xalign=1), 0, row, 1, 1)
    form.attach(entry, 1, row, 1, 1)
form.attach(sign_in, 1, 2, 1, 1)
run("Sign in", form)
