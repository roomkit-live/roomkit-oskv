"""keypad: a code entered on an on-screen keypad, then OK.

OK shows the code it took in place of the keypad.
"""
from fixture import Gtk, outcome, paint, record, run

COLORS = {"1": "#1a237e", "2": "#1b5e20", "3": "#e65100", "4": "#4a148c", "5": "#006064",
          "6": "#f9a825", "7": "#3e2723", "8": "#880e4f", "9": "#01579b", "0": "#b71c1c",
          "Clear": "#455a64", "OK": "#00c853"}

display = Gtk.Label(label="", xalign=0.5)
display.get_style_context().add_class("title")
code = []


def press(_, key):
    if key == "OK":
        record(f"entered {''.join(code)}")
        show(f"Code entered: {''.join(code)}")
        return
    elif key == "Clear":
        code.clear()
    else:
        code.append(key)
    display.set_label("".join(code))


pad = Gtk.Grid(row_spacing=16, column_spacing=16, row_homogeneous=True, column_homogeneous=True)
for i, key in enumerate(["1", "2", "3", "4", "5", "6", "7", "8", "9", "Clear", "0", "OK"]):
    button = Gtk.Button(label=key, hexpand=True, vexpand=True)
    paint(button, f"key{i}", COLORS[key])
    button.connect("clicked", press, key)
    pad.attach(button, i % 3, i // 3, 1, 1)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=20)
box.pack_start(display, False, False, 0)
box.pack_start(pad, True, True, 0)
pages, show = outcome(box)
run("Keypad", pages)
