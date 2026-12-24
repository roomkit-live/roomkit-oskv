# OSKV Pointer for GNOME Shell 50

This optional extension supplies the pointer position over native Wayland windows when OSKV uses XWayland for its floating overlay. It does not capture images, report button or keyboard state, or control input.

The Linux package installs it for `/usr/bin/oskv`: only step 3 remains. From a source checkout:

1. Build OSKV with `cargo build --locked --release --bin oskv` from the project root.
2. Run `./scripts/install-gnome-pointer.sh`. Pass an absolute executable path if you use a different target directory.
3. Open Extensions, enable user extensions and enable **OSKV Pointer**. If it is missing, sign out and back in. Check `gnome-extensions info oskv-pointer@roomkit.live` for the active state.

GNOME Shell extensions run inside your desktop session. Inspect the source before installing. The extension only replies to local connections with the same user ID and the executable path recorded at installation. Keep that path under your control. If it changes, run the installer again, then turn the extension off and on so it reads the new path. If the extension itself changed, sign out and back in. Each request returns one X11 pixel position through `$XDG_RUNTIME_DIR/oskv-pointer.sock`. OSKV only requests samples while the overlay is visible.

To remove it, run `gnome-extensions disable oskv-pointer@roomkit.live` followed by `gnome-extensions uninstall oskv-pointer@roomkit.live`.
