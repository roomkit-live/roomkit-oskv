import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

export default class OskvPointer extends Extension {
    enable() {
        // The installer pins one executable. A client cannot choose its path.
        const pin = this.dir.get_child('oskv-path');
        if (!pin.query_exists(null))
            return;
        const [, bytes] = pin.load_contents(null);
        this._allowed = new TextDecoder().decode(bytes).trim();
        if (!GLib.path_is_absolute(this._allowed))
            return;

        // Mutter owns this bus name in the shell process. Never query it
        // synchronously, even when the first client arrives.
        const cancel = new Gio.Cancellable();
        this._cancel = cancel;
        Gio.DBusProxy.new(Gio.DBus.session, Gio.DBusProxyFlags.DO_NOT_AUTO_START,
            null, 'org.gnome.Mutter.X11', '/org/gnome/Mutter/X11',
            'org.gnome.Mutter.X11', cancel, (_source, result) => {
                if (cancel.is_cancelled())
                    return;
                try {
                    this._proxy = Gio.DBusProxy.new_finish(result);
                } catch {
                    // XWayland may be unavailable.
                }
            });

        this._path = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'oskv-pointer.sock']);
        this._service = new Gio.SocketService();
        this._service.connect('incoming', (_service, connection) => {
            try {
                this._reply(connection.get_socket());
            } catch {
                // The client may exit at any point during a sample.
            } finally {
                connection.close(null);
            }
            return true;
        });
        GLib.unlink(this._path);
        this._service.add_address(Gio.UnixSocketAddress.new(this._path),
            Gio.SocketType.STREAM, Gio.SocketProtocol.DEFAULT, null);
        this._service.start();
    }

    _reply(socket) {
        const peer = socket.get_credentials();
        if (peer.get_unix_user() !== new Gio.Credentials().get_unix_user())
            return;
        const pid = peer.get_unix_pid();
        if (GLib.file_read_link(`/proc/${pid}/exe`) !== this._allowed)
            return;
        const scale = this._proxy?.get_cached_property('UiScalingFactor')?.unpack();
        if (!Number.isInteger(scale) || scale < 1)
            return;
        const [x, y] = global.get_pointer();
        socket.set_blocking(false);
        socket.send(new TextEncoder().encode(`${Math.round(x * scale)} ${Math.round(y * scale)}\n`), null);
    }

    disable() {
        this._cancel?.cancel();
        this._service?.stop();
        this._service?.close();
        if (this._path)
            GLib.unlink(this._path);
        this._service = this._path = this._proxy = this._cancel = this._allowed = null;
    }
}
