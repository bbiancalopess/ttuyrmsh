#!/usr/bin/env python3
"""The memory each notification style costs in the GUI.

Runs the GUI offline on an offscreen display, with a private D-Bus session
bus and a stub notification service, sends made-up notifications through
the real notification code and compares PSS before and after. Prints
numbers only.

    cargo build --release -p ttuyrmsh-cli -p ttuyrmsh-gui
    python3 -I bench/notify.py [--runs 3] [--notifications 10] [--settle 4]
"""
import argparse, json, os, shutil, sqlite3, statistics, subprocess, sys, tempfile, threading, time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import memory_kb, tree  # noqa: E402
from gui import READY, offscreen  # noqa: E402, F401
import gui  # noqa: E402

STYLES = ["grouped", "latest", "separate"]
BASE = "48:notes"


# ---- stub notification service (this file re-run with --daemon) --------------------

def daemon(logpath):
    import dbus
    import dbus.mainloop.glib
    import dbus.service
    from gi.repository import GLib

    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    name = dbus.service.BusName("org.freedesktop.Notifications", bus, do_not_queue=True)

    class Notifications(dbus.service.Object):
        def __init__(self):
            super().__init__(bus, "/org/freedesktop/Notifications")
            self.next_id = 1

        @dbus.service.method("org.freedesktop.Notifications", in_signature="susssasa{sv}i", out_signature="u")
        def Notify(self, app_name, replaces_id, app_icon, summary, body, actions, hints, expire_timeout):
            replaces = int(replaces_id)
            nid = replaces or self.next_id
            if not replaces:
                self.next_id += 1
            with open(logpath, "a") as f:
                f.write(json.dumps({"id": nid, "replaces": replaces, "summary": str(summary), "body": str(body), "actions": len(actions)}) + "\n")
                f.flush()
            return dbus.UInt32(nid)

        @dbus.service.method("org.freedesktop.Notifications", in_signature="u", out_signature="")
        def CloseNotification(self, id):
            pass

        @dbus.service.method("org.freedesktop.Notifications", out_signature="as")
        def GetCapabilities(self):
            return dbus.Array(["body", "actions"], signature="s")

        @dbus.service.method("org.freedesktop.Notifications", out_signature="ssss")
        def GetServerInformation(self):
            return ("ttuyrmsh-bench", "ttuyrmsh", "1.0", "1.2")

    svc = Notifications()
    print("ready", flush=True)
    GLib.MainLoop().run()
    _ = (name, svc)


def start_bus():
    p = subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    addr = p.stdout.readline().strip()
    if not addr:
        p.terminate()
        raise RuntimeError("no private session bus")
    return p, addr


def start_daemon(addr, logpath):
    p = subprocess.Popen([sys.executable, "-I", os.path.abspath(__file__), "--daemon", logpath], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                         env=dict(os.environ, DBUS_SESSION_BUS_ADDRESS=addr))
    line = p.stdout.readline().strip()
    if line != "ready":
        err = p.stderr.read()
        p.terminate()
        raise RuntimeError(f"stub notification service failed: {err}")
    return p


# ---- one GUI run ---------------------------------------------------------------

def prepare_data_home(root, style):
    # the app's cache lives under XDG_DATA_HOME too: keep the real one,
    # only WebKit's storage (localStorage) is per run
    real = Path(os.path.expanduser("~/.local/share/ttuyrmsh"))
    if real.exists():
        os.symlink(real, Path(root) / "ttuyrmsh")
    base = Path(root) / "dev.ttuyrmsh.gui" / "localstorage"
    base.mkdir(parents=True, exist_ok=True)
    db = base / "tauri_localhost_0.localstorage"
    con = sqlite3.connect(db)
    con.execute("CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB NOT NULL ON CONFLICT FAIL)")
    con.execute("INSERT INTO ItemTable (key, value) VALUES (?, ?)", ("notifyStyle", style.encode("utf-16-le")))
    con.commit()
    con.close()
    return root


def pss_mb(pid):
    return round(memory_kb(tree(pid))[0] / 1024, 2)


def main_pss_mb(pid):
    return round(memory_kb([pid])[0] / 1024, 2)


def one_run(a, style, bus_addr, logpath):
    open(logpath, "w").close()
    data_home = tempfile.mkdtemp(prefix=f"ttuyrmsh-notify-{style}-")
    prepare_data_home(data_home, style)
    env = dict(os.environ,
               TTUYRMSH_GUI_OPEN=BASE, TTUYRMSH_GUI_SCROLL="0", TTUYRMSH_GUI_SEND="0",
               TTUYRMSH_GUI_NO_BACKFILL="1", TTUYRMSH_GUI_OFFLINE="1",
               TTUYRMSH_GUI_NOTIFY_TEST=str(a.notifications), TTUYRMSH_GUI_NOTIFY_DELAY=str(a.delay),
               XDG_DATA_HOME=data_home, DBUS_SESSION_BUS_ADDRESS=bus_addr, **gui.DISPLAY_ENV)
    env.pop("TTUYRMSH_GUI_NO_NOTIFY", None)
    p = subprocess.Popen([a.bin], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    marks, lock = {}, threading.Lock()

    def read():
        for line in p.stderr:
            m = READY.search(line)
            if m:
                with lock:
                    marks[m.group(1)] = float(m.group(2))
    threading.Thread(target=read, daemon=True).start()

    def wait_mark(name, timeout=90):
        end = time.time() + timeout
        while time.time() < end:
            with lock:
                if name in marks:
                    return marks[name]
            time.sleep(0.02)
        raise TimeoutError(f"no mark {name!r}")

    try:
        wait_mark("chat open")
        wait_mark("notify test ready")
        # the page keeps settling a little: compare medians over a window
        before, before_main = [], []
        for _ in range(8):
            before.append(pss_mb(p.pid))
            before_main.append(main_pss_mb(p.pid))
            time.sleep(0.1)
        wait_mark("notify test start")
        peak, peak_main = max(before), max(before_main)
        done = False
        while not done:
            time.sleep(0.05)
            peak = max(peak, pss_mb(p.pid))
            peak_main = max(peak_main, main_pss_mb(p.pid))
            with lock:
                done = "notify test done" in marks
        end = time.time() + a.settle
        while time.time() < end:
            time.sleep(0.1)
            peak = max(peak, pss_mb(p.pid))
            peak_main = max(peak_main, main_pss_mb(p.pid))
        after, after_main = [], []
        for _ in range(8):
            after.append(pss_mb(p.pid))
            after_main.append(main_pss_mb(p.pid))
            time.sleep(0.1)
        before = statistics.median(before)
        after = statistics.median(after)
        before_main = statistics.median(before_main)
        after_main = statistics.median(after_main)
    finally:
        p.terminate()
        try:
            p.wait(timeout=10)
        except subprocess.TimeoutExpired:
            p.kill()
        shutil.rmtree(data_home, ignore_errors=True)
    notes = [json.loads(line) for line in open(logpath) if line.strip()]
    grouped_lines = any(("\u2029" in n["body"] or "\n" in n["body"]) for n in notes)
    return {
        "before_pss_mb": round(before, 2),
        "after_pss_mb": round(after, 2),
        "extra_mb": round(after - before, 2),
        "peak_mb": round(peak, 2),
        "peak_extra_mb": round(peak - before, 2),
        "before_main_mb": round(before_main, 2),
        "after_main_mb": round(after_main, 2),
        "extra_main_mb": round(after_main - before_main, 2),
        "peak_main_extra_mb": round(peak_main - before_main, 2),
        "notifications": len(notes),
        "cards": len({n["id"] for n in notes}),
        "replaced": sum(1 for n in notes if n["replaces"]),
        "multi_line_body": grouped_lines,
    }


def main():
    if len(sys.argv) >= 3 and sys.argv[1] == "--daemon":
        daemon(sys.argv[2])
        return
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--notifications", type=int, default=10)
    ap.add_argument("--delay", type=int, default=20, help="seconds from window built until the test notifications")
    ap.add_argument("--settle", type=float, default=4, help="seconds after the notifications before the final PSS")
    ap.add_argument("--bin", default=os.path.join(here, "..", "target", "release", "ttuyrmsh-gui"))
    ap.add_argument("--json")
    a = ap.parse_args()
    display = offscreen()
    bus, bus_addr = start_bus()
    logpath = tempfile.mktemp(prefix="ttuyrmsh-notify-", suffix=".jsonl")
    stub = start_daemon(bus_addr, logpath)
    out = {}
    try:
        for style in STYLES:
            runs = [one_run(a, style, bus_addr, logpath) for _ in range(a.runs)]
            out[style] = runs
            extra = statistics.median(r["extra_mb"] for r in runs)
            peak = statistics.median(r["peak_extra_mb"] for r in runs)
            before = statistics.median(r["before_pss_mb"] for r in runs)
            after = statistics.median(r["after_pss_mb"] for r in runs)
            extra_main = statistics.median(r["extra_main_mb"] for r in runs)
            first = runs[0]
            expected = 10 if style == "separate" else 2
            if first["notifications"] != a.notifications or first["cards"] != expected:
                raise RuntimeError(f"{style}: unexpected notifications/cards: {first}")
            if first["multi_line_body"] != (style == "grouped"):
                raise RuntimeError(f"{style}: unexpected body shape: {first}")
            print(f"{style:8s} before {before:.1f} MB, after {after:.1f} MB, extra {extra:+.1f} MB (peak {peak:+.1f} MB), "
                  f"main process extra {extra_main:+.1f} MB, {first['notifications']} notifications in "
                  f"{first['cards']} cards ({first['replaced']} replaced), multi-line {first['multi_line_body']}", flush=True)
    finally:
        stub.terminate()
        bus.terminate()
        try:
            os.remove(logpath)
        except OSError:
            pass
        if display:
            display.terminate()
    if a.json:
        json.dump(out, open(a.json, "w"), indent=1)


if __name__ == "__main__":
    main()
