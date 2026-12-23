"""password-field: a sign-in form whose password entry hides its text.

AT-SPI reports that entry as a password text. The fixture records only that
something was typed there and whether it is the expected made-up password, never
what.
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
def submit(_):
    right = password.get_text() == "Tr0ub4dor&3"
    record(f"signed in user={user.get_text()} password={'right' if right else 'wrong'}")


sign_in.connect("clicked", submit)
for row, (label, entry) in enumerate([("Username", user), ("Password", password)]):
    form.attach(Gtk.Label(label=label, xalign=1), 0, row, 1, 1)
    form.attach(entry, 1, row, 1, 1)
form.attach(sign_in, 1, 2, 1, 1)
run("Sign in", form)
