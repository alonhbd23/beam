#!/usr/bin/python3
"""Native GTK3 + WebKit2 Wayland Desktop Shell for Beam 2.0."""

import json
import os
import signal
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

# Prevent NVIDIA Wayland GBM EGL crash in WebKit2GTK 2.52
os.environ.setdefault("WEBKIT_DISABLE_DMABUF_RENDERER", "1")


def _resolve_beam_root() -> Path:
    if env_root := os.environ.get("BEAM_ROOT"):
        p = Path(env_root)
        if (p / "assets").is_dir():
            return p
    here = Path(__file__).resolve().parent
    if (here / "assets").is_dir():
        return here
    for candidate in (Path.home() / ".local/share/beam", Path("/usr/share/beam")):
        if (candidate / "assets").is_dir():
            return candidate
    return here


def _resolve_engine_bin() -> Path:
    for candidate in (
        Path.home() / ".local/bin/beam-engine",
        Path("/usr/bin/beam-engine"),
        Path(__file__).resolve().parent / "target/release/beam-engine",
    ):
        if candidate.is_file():
            return candidate
    return Path.home() / ".local/bin/beam-engine"


BEAM_ROOT = _resolve_beam_root()
ENGINE_BIN = _resolve_engine_bin()
ICON_PNG = BEAM_ROOT / "assets/beam-256.png"
ICON_NOTIF = str(BEAM_ROOT / "assets/beam-128.png")

try:
    import gi
    gi.require_version("Gtk", "3.0")
    gi.require_version("Gdk", "3.0")
    gi.require_version("WebKit2", "4.1")
    from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, WebKit2
except Exception:
    os.execv(str(ENGINE_BIN), [str(ENGINE_BIN), "--open-window"])


def uri_to_local_path(uri: str) -> str | None:
    uri = uri.strip()
    if not uri.startswith("file://"):
        return None
    parsed = urllib.parse.urlparse(uri)
    path = urllib.parse.unquote(parsed.path)
    return path if os.path.exists(path) else None


class DesktopNotifier:
    """Fires native freedesktop/GNOME notifications with clickable Accept/Decline actions."""

    def __init__(self, post_action_cb, present_cb):
        self.post_action = post_action_cb
        self.present_cb = present_cb
        self.bus = None
        self.notif_to_offer: dict[int, tuple[str, dict]] = {}
        try:
            self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
            self.bus.signal_subscribe(
                "org.freedesktop.Notifications",
                "org.freedesktop.Notifications",
                "ActionInvoked",
                "/org/freedesktop/Notifications",
                None,
                Gio.DBusSignalFlags.NONE,
                self._on_action_invoked,
            )
        except Exception:
            self.bus = None

    def _notify(self, summary: str, body: str, actions: list[str], urgency: int = 1) -> int:
        if not self.bus:
            return 0
        try:
            hints = {"urgency": GLib.Variant("y", urgency), "desktop-entry": GLib.Variant("s", "beam")}
            res = self.bus.call_sync(
                "org.freedesktop.Notifications",
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "Notify",
                GLib.Variant(
                    "(susssasa{sv}i)",
                    ("Beam", 0, ICON_NOTIF, summary, body, actions, hints, 15000),
                ),
                GLib.VariantType("(u)"),
                Gio.DBusCallFlags.NONE,
                2000,
                None,
            )
            return int(res.unpack()[0])
        except Exception:
            return 0

    def notify_incoming(self, offer: dict, lang: str = "en"):
        he = lang == "he"
        sender = offer.get("sender_name", "מכשיר קרוב" if he else "Nearby Device")
        summary_txt = offer.get("summary", "קובץ" if he else "File")
        title = f"AirDrop מ־{sender}" if he else f"AirDrop from {sender}"
        body = f"רוצה לשתף: {summary_txt}" if he else f"Would like to share {summary_txt}"
        actions = (
            ["accept", "קבל ושמור", "decline", "דחה", "default", "פתח"]
            if he
            else ["accept", "Accept", "decline", "Decline", "default", "Open"]
        )
        nid = self._notify(title, body, actions, urgency=2)
        if nid:
            self.notif_to_offer[nid] = ("incoming", offer)

    def notify_completed(self, entry: dict, lang: str = "en"):
        if entry.get("direction") != "receive":
            return
        he = lang == "he"
        sender = entry.get("peer_name", "AirDrop")
        summary_txt = entry.get("summary", "קובץ" if he else "File")
        title = f"התקבל ב־Beam מ־{sender}" if he else f"Received from {sender}"
        body = (
            f"{summary_txt} נשמר בתיקיית ההורדות"
            if he
            else f"{summary_txt} saved to Downloads"
        )
        actions = (
            ["open", "פתח", "folder", "הצג בתיקייה"]
            if he
            else ["open", "Open", "folder", "Show in Folder"]
        )
        nid = self._notify(title, body, actions, urgency=1)
        if nid:
            self.notif_to_offer[nid] = ("completed", entry)

    def _on_action_invoked(self, _conn, _sender, _path, _iface, _sig, params):
        nid, action_key = params.unpack()
        item = self.notif_to_offer.pop(int(nid), None)
        if not item:
            return
        kind, payload = item
        if kind == "incoming":
            oid = payload.get("id", "")
            if action_key == "accept":
                self.post_action({"action": "answer_incoming", "id": oid, "accept": True, "trust_sender": True})
            elif action_key == "decline":
                self.post_action({"action": "answer_incoming", "id": oid, "accept": False, "trust_sender": False})
            else:
                GLib.idle_add(self.present_cb)
        elif kind == "completed":
            paths = payload.get("paths") or []
            urls = payload.get("urls") or []
            target = (paths[0] if paths else (urls[0] if urls else ""))
            if action_key == "open" and target:
                self.post_action({"action": "open_path", "path": target})
            elif action_key == "folder" and paths:
                self.post_action({"action": "reveal_path", "path": paths[0]})
            else:
                GLib.idle_add(self.present_cb)


class BeamApplication(Gtk.Application):
    def __init__(self, screenshot_path: str | None = None):
        super().__init__(
            application_id="io.beam.App",
            flags=Gio.ApplicationFlags.HANDLES_COMMAND_LINE,
        )
        self.window: Gtk.ApplicationWindow | None = None
        self.webview: WebKit2.WebView | None = None
        self.engine_proc: subprocess.Popen | None = None
        self.ui_url = "http://127.0.0.1:47821"
        self.screenshot_path = screenshot_path
        self.pending_cli_files: list[str] = []
        self.page_loaded = False
        self.sse_stop = False
        self.notifier = DesktopNotifier(self._post_action_bg, self._present_window)

    def _ensure_engine(self):
        # Check if beam-engine v2 is already alive on localhost
        runtime_file = Path(os.environ.get("XDG_RUNTIME_DIR", "/tmp")) / "beam-engine.json"
        if runtime_file.exists():
            try:
                meta = json.loads(runtime_file.read_text())
                url = meta.get("ui_url", "http://127.0.0.1:47821")
                with urllib.request.urlopen(f"{url}/api/state", timeout=0.6) as resp:
                    if resp.status == 200:
                        self.ui_url = url
                        return
            except Exception:
                pass

        env = os.environ.copy()
        env["BEAM_ROOT"] = str(BEAM_ROOT)
        bin_path = ENGINE_BIN if ENGINE_BIN.exists() else (BEAM_ROOT / "target/release/beam-engine")
        self.engine_proc = subprocess.Popen(
            [str(bin_path)],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        deadline = time.time() + 5.0
        while time.time() < deadline:
            if self.engine_proc.poll() is not None:
                break
            try:
                with urllib.request.urlopen("http://127.0.0.1:47821/api/state", timeout=0.35) as resp:
                    if resp.status == 200:
                        self.ui_url = "http://127.0.0.1:47821"
                        break
            except Exception:
                time.sleep(0.08)

    def _start_sse_watcher(self):
        def worker():
            cur_lang = "en"
            while not self.sse_stop:
                try:
                    req = urllib.request.Request(f"{self.ui_url}/api/events")
                    with urllib.request.urlopen(req, timeout=45) as resp:
                        for raw in resp:
                            if self.sse_stop:
                                return
                            line = raw.decode("utf-8", errors="replace").strip()
                            if not line.startswith("data: "):
                                continue
                            msg = json.loads(line[6:])
                            mtype = msg.get("type")
                            data = msg.get("data") or {}
                            if mtype == "state":
                                cur_lang = (data.get("me") or {}).get("language", cur_lang)
                            elif mtype == "incoming_prompt":
                                GLib.idle_add(self._present_window)
                                GLib.idle_add(self.notifier.notify_incoming, data, cur_lang)
                            elif mtype == "transfer_completed":
                                GLib.idle_add(self.notifier.notify_completed, data, cur_lang)
                except Exception:
                    if not self.sse_stop:
                        self._ensure_engine()
                    time.sleep(1.0)

        t = threading.Thread(target=worker, daemon=True)
        t.start()

    def _post_action_bg(self, payload: dict):
        def run():
            try:
                req = urllib.request.Request(
                    f"{self.ui_url}/api/action",
                    data=json.dumps(payload).encode("utf-8"),
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                urllib.request.urlopen(req, timeout=4).read()
            except Exception:
                pass
        threading.Thread(target=run, daemon=True).start()

    def _present_window(self):
        if self.window:
            self.window.present()
        return False

    def do_command_line(self, command_line: Gio.ApplicationCommandLine) -> int:
        args = command_line.get_arguments()[1:]
        files = []
        i = 0
        while i < len(args):
            if args[i] == "--screenshot" and i + 1 < len(args):
                self.screenshot_path = args[i + 1]
                i += 2
                continue
            p = os.path.abspath(args[i])
            if os.path.exists(p):
                files.append(p)
            i += 1

        self.activate()
        if files:
            if self.page_loaded:
                self._inject_files(files, "send")
            else:
                self.pending_cli_files.extend(files)
        return 0

    def do_startup(self):
        Gtk.Application.do_startup(self)
        GLib.set_prgname("beam")

    def do_activate(self):
        if self.window is not None:
            if self.webview is not None:
                self.webview.reload_bypass_cache()
            self.window.present()
            return

        self._ensure_engine()
        self._start_sse_watcher()

        Gtk.Window.set_default_icon_name("beam")
        self.window = Gtk.ApplicationWindow(application=self, title="Beam")
        self.window.set_default_size(940, 640)
        self.window.set_size_request(680, 500)
        if ICON_PNG.exists():
            try:
                self.window.set_icon_from_file(str(ICON_PNG))
            except Exception:
                pass

        # Native sleek GTK HeaderBar blending seamlessly with Beam's chrome
        header = Gtk.HeaderBar()
        header.set_show_close_button(True)
        header.set_title("Beam")
        self.window.set_titlebar(header)

        content_mgr = WebKit2.UserContentManager()
        content_mgr.register_script_message_handler("beam")
        content_mgr.connect("script-message-received::beam", self._on_js_message)

        self.webview = WebKit2.WebView.new_with_user_content_manager(content_mgr)
        settings = self.webview.get_settings()
        settings.set_enable_webaudio(True)

        # Native OS file drag-and-drop into window
        self.webview.drag_dest_add_uri_targets()
        self.webview.connect("drag-data-received", self._on_drag_data_received)
        self.webview.connect("load-changed", self._on_load_changed)

        self.window.add(self.webview)
        self.window.connect("destroy", self._on_destroy)
        self.window.show_all()

        self.webview.load_uri(self.ui_url)

    def _on_load_changed(self, view: WebKit2.WebView, event: WebKit2.LoadEvent):
        if event == WebKit2.LoadEvent.FINISHED:
            self.page_loaded = True
            if self.pending_cli_files:
                files = list(self.pending_cli_files)
                self.pending_cli_files.clear()
                GLib.timeout_add(250, lambda: (self._inject_files(files, "send"), False)[1])
            if self.screenshot_path:
                GLib.timeout_add(900, self._take_snapshot)

    def _take_snapshot(self):
        if not self.webview or not self.screenshot_path:
            return False

        def on_snap(view, res, _data):
            try:
                surface = view.get_snapshot_finish(res)
                surface.write_to_png(self.screenshot_path)
            except Exception as e:
                print(f"Snapshot error: {e}", file=sys.stderr)
            self.quit()

        self.webview.get_snapshot(
            WebKit2.SnapshotRegion.VISIBLE,
            WebKit2.SnapshotOptions.NONE,
            None,
            on_snap,
            None,
        )
        return False

    def _inject_files(self, paths: list[str], mode: str = "send"):
        if not self.webview or not paths:
            return
        js = f"window.beamReceiveNativeFiles && window.beamReceiveNativeFiles({json.dumps(paths)}, {json.dumps(mode)});"
        self.webview.evaluate_javascript(js, -1, None, None, None, None, None)

    def _on_drag_data_received(self, _widget, _ctx, _x, _y, data, _info, _time):
        uris = data.get_uris() or []
        paths = [p for u in uris if (p := uri_to_local_path(u))]
        if paths:
            self._inject_files(paths, "send")

    def _on_js_message(self, _mgr, js_result):
        try:
            val = js_result.get_js_value().to_string()
            msg = json.loads(val)
        except Exception:
            return
        cmd = msg.get("cmd")
        if cmd == "pick_files":
            mode = msg.get("mode", "send")
            GLib.idle_add(self._open_file_dialog, mode)
        elif cmd == "paste_clipboard":
            GLib.idle_add(self._paste_clipboard)

    def _open_file_dialog(self, mode: str):
        dlg = Gtk.FileChooserNative.new(
            "בחר קבצים לשליחה ב־Beam",
            self.window,
            Gtk.FileChooserAction.OPEN,
            "בחר",
            "ביטול",
        )
        dlg.set_select_multiple(True)
        res = dlg.run()
        if res == Gtk.ResponseType.ACCEPT:
            paths = [f for f in dlg.get_filenames() if f and os.path.exists(f)]
            self._inject_files(paths, mode)
        dlg.destroy()
        return False

    def _paste_clipboard(self):
        cb = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
        uris = cb.wait_for_uris() or []
        paths = [p for u in uris if (p := uri_to_local_path(u))]
        if paths:
            self._inject_files(paths, "send")
            return False

        # Support pasting a copied screenshot image directly to AirDrop!
        pixbuf = cb.wait_for_image()
        if pixbuf is not None:
            out_path = f"/tmp/Beam-Screenshot-{int(time.time())}.png"
            try:
                pixbuf.savev(out_path, "png", [], [])
                self._inject_files([out_path], "send")
                return False
            except Exception:
                pass
        return False

    def _on_destroy(self, *_args):
        self.sse_stop = True
        self.quit()


def main():
    # Crucial for Wayland GNOME Shell to bind window app_id -> beam.desktop & Beam icon!
    GLib.set_prgname("beam")
    GLib.set_application_name("Beam")

    shot = None
    if "--screenshot" in sys.argv:
        idx = sys.argv.index("--screenshot")
        if idx + 1 < len(sys.argv):
            shot = sys.argv[idx + 1]

    app = BeamApplication(screenshot_path=shot)
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    sys.exit(app.run(sys.argv))


if __name__ == "__main__":
    main()
