#!/usr/bin/env python3
"""Exercise real GNOME 51 startup on an isolated bus/Wayland compositor.

Requires gnome-shell, gjs, gsettings, gnome-extensions, dbus-run-session.
Never restarts the user's Shell or modifies user configuration.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

UUID = 'svmonitor@svmonitor.local'
REPO = Path(__file__).resolve().parents[1]

DRIVER = r'''import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import GLib from 'gi://GLib';
import Gio from 'gi://Gio';
import Shell from 'gi://Shell';

export default class Driver extends Extension {
    enable() {
        if (this.started) return;
        this.started = true;
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 1500, () => {
            this.run();
            return GLib.SOURCE_REMOVE;
        });
    }
    disable() {}
    async run() {
        let result;
        try {
            const ext = Main.extensionManager.lookup('svmonitor@svmonitor.local');
            if (ext.state !== 1) throw Error(`Cold startup failed: ${ext.state} ${ext.error}`);
            const tests = await import('../svmonitor@svmonitor.local/test_lifecycle.js');
            result = await tests.run(ext.stateObj);

            const shotPath = GLib.getenv('SV_SCREENSHOT_PATH');
            if (shotPath) {
                const indicator = Main.panel.statusArea['svmonitor@svmonitor.local'];
                if (indicator?.menu) {
                    indicator.menu.open();
                }
                await new Promise(r => GLib.timeout_add(GLib.PRIORITY_DEFAULT, 400, () => {
                    r();
                    return GLib.SOURCE_REMOVE;
                }));
                await new Promise((resolve, reject) => {
                    try {
                        const file = Gio.File.new_for_path(shotPath);
                        const stream = file.replace(null, false, Gio.FileCreateFlags.NONE, null);
                        const screenshot = new Shell.Screenshot();
                        screenshot.screenshot(false, stream, (sc, res) => {
                            try {
                                sc.screenshot_finish(res);
                                stream.close(null);
                                resolve();
                            } catch (err) {
                                try { stream.close(null); } catch {}
                                reject(err);
                            }
                        });
                    } catch (e) {
                        reject(e);
                    }
                });
                if (indicator?.menu) {
                    indicator.menu.close();
                }
            }
        } catch (e) { result = {error: String(e), stack: e.stack}; }
        GLib.file_set_contents(GLib.getenv('SV_TEST_ROOT') + '/result.json', JSON.stringify(result));
    }
}'''

SESSION = r'''set -eu
test "$GSETTINGS_BACKEND" = keyfile
# Normal installation persists state before Shell has discovered the UUID.
"$SV_TEST_REPO/scripts/install-gnome-extension.sh"
gjs -c "const s = new imports.gi.Gio.Settings({schema_id: 'org.gnome.shell'}); const enabled = s.get_strv('enabled-extensions'); if (!enabled.includes('svmonitor@svmonitor.local')) throw Error('Installer did not persist enable'); enabled.push('svmonitor-test@local'); s.set_strv('enabled-extensions', enabled); imports.gi.Gio.Settings.sync();"
for session in 1 2; do
    gnome-shell --wayland --headless --virtual-monitor 1280x800 --no-x11 &
    shell=$!
    trap 'kill "$shell"; wait "$shell" || true' EXIT
    for i in $(seq 1 30); do
        if [ -f "$SV_TEST_ROOT/result.json" ]; then break; fi
        sleep 1
    done
    test -f "$SV_TEST_ROOT/result.json"
    gjs -c "
    const [ok, contents] = imports.gi.Gio.File.new_for_path('$SV_TEST_ROOT/result.json').load_contents(null);
    const res = JSON.parse(new TextDecoder().decode(contents));
    if (!res.passed) {
        printerr('Lifecycle regression check failed: ' + (res.error || 'unknown error'));
        if (res.stack) printerr(res.stack);
        imports.system.exit(1);
    }
    "
    if [ "$session" = 1 ]; then
        cat "$SV_TEST_ROOT/result.json"
        kill "$shell"
        wait "$shell" || true
        trap - EXIT
        mv "$SV_TEST_ROOT/result.json" "$SV_TEST_ROOT/first-result.json"
        rm -rf "$XDG_RUNTIME_DIR/svmonitor"
    fi
done

gnome-extensions disable svmonitor@svmonitor.local
sleep 1
gnome-extensions info svmonitor@svmonitor.local
gnome-extensions enable svmonitor@svmonitor.local
sleep 1
gnome-extensions info svmonitor@svmonitor.local

kill "$shell"
wait "$shell" || true
trap - EXIT

if [ "${SV_TEST_WITH_DAEMON:-0}" = "1" ]; then
    echo "=== Running integrated GNOME + daemon smoke test ==="
    mkdir -p "$XDG_CONFIG_HOME/svmonitor"
    cat << 'EOF' > "$XDG_CONFIG_HOME/svmonitor/config.toml"
[general]
refresh_interval = 60
servers = []
EOF

    # Disable test driver extension before third shell so regression tests and mock daemon do not conflict
    gjs -c "const s = new imports.gi.Gio.Settings({schema_id: 'org.gnome.shell'}); const enabled = s.get_strv('enabled-extensions').filter(id => id !== 'svmonitor-test@local'); s.set_strv('enabled-extensions', enabled); imports.gi.Gio.Settings.sync();"

    # Robust cleanup trap for background processes
    cleanup_integrated() {
        kill "${daemon_pid:-}" "${shell_integrated:-}" "${watcher_pid:-}" 2>/dev/null || true
        wait "${daemon_pid:-}" 2>/dev/null || true
        wait "${shell_integrated:-}" 2>/dev/null || true
        wait "${watcher_pid:-}" 2>/dev/null || true
    }
    trap cleanup_integrated EXIT INT TERM

    # Start mock StatusNotifierWatcher helper so ksni can register tray on headless GNOME
    gjs -c '
    const {Gio, GLib} = imports.gi;
    const loop = new GLib.MainLoop(null, false);
    const items = [];
    const xml = `
    <node>
      <interface name="org.kde.StatusNotifierWatcher">
        <method name="RegisterStatusNotifierItem"><arg type="s" name="service" direction="in"/></method>
        <method name="RegisterStatusNotifierHost"><arg type="s" name="service" direction="in"/></method>
        <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
        <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
        <property name="ProtocolVersion" type="i" access="read"/>
      </interface>
    </node>`;
    const node = Gio.DBusNodeInfo.new_for_xml(xml);
    Gio.DBus.session.register_object("/StatusNotifierWatcher", node.interfaces[0],
        (_c, sender, _p, _i, method, params, inv) => {
            if (method === "RegisterStatusNotifierItem") {
                const [s] = params.deepUnpack();
                const full = s.startsWith("/") ? sender + s : s;
                if (!items.includes(full)) items.push(full);
            }
            inv.return_value(null);
        },
        (_c, _s, _p, _i, prop) => {
            if (prop === "RegisteredStatusNotifierItems") return new GLib.Variant("as", items);
            if (prop === "IsStatusNotifierHostRegistered") return new GLib.Variant("b", true);
            if (prop === "ProtocolVersion") return new GLib.Variant("i", 0);
            return null;
        }, null);
    Gio.bus_own_name(Gio.BusType.SESSION, "org.kde.StatusNotifierWatcher", Gio.BusNameOwnerFlags.NONE, null, null, null);
    loop.run();
    ' &
    watcher_pid=$!

    has_sni() {
        gjs -c '
        const {Gio, GLib} = imports.gi;
        try {
            const reply = Gio.DBus.session.call_sync(
                "org.kde.StatusNotifierWatcher",
                "/StatusNotifierWatcher",
                "org.freedesktop.DBus.Properties",
                "Get",
                new GLib.Variant("(ss)", ["org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems"]),
                new GLib.VariantType("(v)"),
                Gio.DBusCallFlags.NONE,
                1000,
                null
            );
            const [variant] = reply.deepUnpack();
            const items = variant.deepUnpack();
            let found = false;
            for (const item of items) {
                let busName = item;
                let objPath = "/StatusNotifierItem";
                if (item.startsWith("/")) {
                    objPath = item;
                } else if (item.includes("/")) {
                    const idx = item.indexOf("/");
                    busName = item.slice(0, idx);
                    objPath = item.slice(idx);
                }
                try {
                    const idReply = Gio.DBus.session.call_sync(
                        busName,
                        objPath,
                        "org.freedesktop.DBus.Properties",
                        "Get",
                        new GLib.Variant("(ss)", ["org.kde.StatusNotifierItem", "Id"]),
                        new GLib.VariantType("(v)"),
                        Gio.DBusCallFlags.NONE,
                        1000,
                        null
                    );
                    const [idVal] = idReply.deepUnpack();
                    if (idVal.deepUnpack() === "svmonitor") {
                        found = true;
                        break;
                    }
                } catch {}
            }
            imports.system.exit(found ? 0 : 1);
        } catch {
            imports.system.exit(1);
        }
        '
    }

    has_native_lease() {
        gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.NameHasOwner io.github.MinhCYB.SVMonitor.NativeFrontend 2>/dev/null | grep -q "(true,)"
    }

    gnome-shell --wayland --headless --virtual-monitor 1280x800 --no-x11 &
    shell_integrated=$!
    sleep 3

    # Disable extension initially
    gnome-extensions disable svmonitor@svmonitor.local 2>/dev/null || true
    sleep 1

    # Scenario 1: Daemon started before extension
    "$SV_TEST_REPO/target/debug/svmonitor" &
    daemon_pid=$!
    sleep 2

    if ! has_sni; then
        echo "FAIL: Daemon did not register SNI tray before extension enable"
        exit 1
    fi
    echo "PASS: Daemon started before extension and registered SNI tray"

    # Enable extension -> acquires lease, calls ReconcileFrontend, daemon withdraws SNI
    gnome-extensions enable svmonitor@svmonitor.local
    sleep 2

    if ! has_native_lease; then
        echo "FAIL: Extension did not acquire native lease"
        exit 1
    fi
    if has_sni; then
        echo "FAIL: Daemon did not suppress SNI tray when extension acquired lease"
        exit 1
    fi
    echo "PASS: Extension acquired lease and daemon withdrew SNI tray"

    # Scenario 2: Extension disabled -> restores SNI tray
    gnome-extensions disable svmonitor@svmonitor.local
    sleep 2

    if has_native_lease; then
        echo "FAIL: Extension did not release lease on disable"
        exit 1
    fi
    if ! has_sni; then
        echo "FAIL: Daemon did not restore SNI tray after extension disable"
        exit 1
    fi
    echo "PASS: Disabling extension restored daemon SNI tray"

    # Scenario 3: Restart daemon while lease held
    gnome-extensions enable svmonitor@svmonitor.local
    sleep 2
    kill -TERM "$daemon_pid"
    wait "$daemon_pid" 2>/dev/null || true

    "$SV_TEST_REPO/target/debug/svmonitor" &
    daemon_pid=$!
    sleep 2

    if has_sni; then
        echo "FAIL: Daemon started with lease held but registered SNI tray"
        exit 1
    fi
    echo "PASS: Daemon started with active lease suppressed SNI tray on cold start"

    # Clean shutdown
    cleanup_integrated
    trap - EXIT INT TERM
    echo "PASS: All integrated daemon lifecycle checks passed"
fi
'''


def main():
    parser = argparse.ArgumentParser(description='SVMonitor GNOME 51 lifecycle test')
    parser.add_argument(
        '--with-daemon',
        action='store_true',
        help='Run integrated real daemon smoke test against target/debug/svmonitor',
    )
    parser.add_argument(
        '--screenshot',
        type=str,
        default=None,
        help='Path to save screenshot taken via Shell.Screenshot',
    )
    args = parser.parse_args()

    daemon_bin = REPO / 'target/debug/svmonitor'
    if args.with_daemon and not daemon_bin.exists():
        raise SystemExit(
            f'Error: {daemon_bin} does not exist. Build the daemon first (cargo build).'
        )

    with tempfile.TemporaryDirectory(prefix='svmonitor-shell-test-') as tmp:
        root = Path(tmp)
        for directory in ['data/gnome-shell/extensions', 'config', 'cache', 'runtime']:
            (root / directory).mkdir(parents=True, mode=0o700)
        driver = root / 'data/gnome-shell/extensions/svmonitor-test@local'
        driver.mkdir()
        (driver / 'metadata.json').write_text(json.dumps({
            'uuid': driver.name, 'name': 'Disposable lifecycle test',
            'description': 'SVMonitor regression driver', 'shell-version': ['51'],
        }))
        (driver / 'extension.js').write_text(DRIVER)
        # Test modules are intentionally not part of the normal installation.
        env = dict(
            os.environ,
            HOME=tmp,
            GSETTINGS_BACKEND='keyfile',
            NO_AT_BRIDGE='1',
            XDG_DATA_HOME=str(root / 'data'),
            XDG_CONFIG_HOME=str(root / 'config'),
            XDG_CACHE_HOME=str(root / 'cache'),
            XDG_RUNTIME_DIR=str(root / 'runtime'),
            SV_TEST_ROOT=tmp,
            SV_TEST_REPO=str(REPO),
            SV_TEST_WITH_DAEMON='1' if args.with_daemon else '0',
            SV_SCREENSHOT_PATH=str(Path(args.screenshot).resolve()) if args.screenshot else '',
        )
        # Copy tests before install; installer leaves this test-only module alone.
        extension = root / 'data/gnome-shell/extensions' / UUID
        extension.mkdir()
        shutil.copyfile(REPO / 'gnome-extension' / UUID / 'test_lifecycle.js',
                        extension / 'test_lifecycle.js')
        timeout_val = 120 if args.with_daemon else 80
        run = subprocess.run(['dbus-run-session', '--', 'sh', '-c', SESSION], env=env,
                             text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             timeout=timeout_val)
        result_path = root / 'result.json'
        result = json.loads(result_path.read_text()) if result_path.exists() else {}
        first_path = root / 'first-result.json'
        first = json.loads(first_path.read_text()) if first_path.exists() else {}
        if run.returncode or not result.get('passed') or not first.get('passed'):
            raise SystemExit(f'{run.stdout}\n{result}')
        if args.with_daemon:
            for line in run.stdout.splitlines():
                if line.startswith('===') or line.startswith('PASS:') or line.startswith('FAIL:'):
                    print(line)
        print(json.dumps({'first_startup': first, 'second_startup': result}))
        print('GNOME 51 Wayland: two cold startups and lifecycle passed; no daemon launched.' if not args.with_daemon else 'GNOME 51 Wayland: cold startups and integrated daemon lifecycle passed.')


if __name__ == '__main__':
    main()
