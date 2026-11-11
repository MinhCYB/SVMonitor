#!/usr/bin/env python3
"""Exercise real GNOME 51 startup on an isolated bus/Wayland compositor.

Requires gnome-shell, gjs, gsettings, gnome-extensions, dbus-run-session.
Never restarts the user's Shell or launches a monitoring daemon.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

UUID = 'svmonitor@svmonitor.local'
REPO = Path(__file__).resolve().parents[1]
DRIVER = '''import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import GLib from 'gi://GLib';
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
        } catch (e) { result = {error: String(e), stack: e.stack}; }
        GLib.file_set_contents(GLib.getenv('SV_TEST_ROOT') + '/result.json', JSON.stringify(result));
    }
}'''
SESSION = '''set -eu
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
    if [ "$session" = 1 ]; then
        cat "$SV_TEST_ROOT/result.json"
        kill "$shell"
        wait "$shell" || true
        trap - EXIT
        mv "$SV_TEST_ROOT/result.json" "$SV_TEST_ROOT/first-result.json"
        rmdir "$XDG_RUNTIME_DIR/svmonitor"
    fi
done
gnome-extensions disable svmonitor@svmonitor.local
sleep 1
gnome-extensions info svmonitor@svmonitor.local
gnome-extensions enable svmonitor@svmonitor.local
sleep 1
gnome-extensions info svmonitor@svmonitor.local
'''


def main():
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
        env = dict(os.environ, HOME=tmp, GSETTINGS_BACKEND='keyfile', NO_AT_BRIDGE='1',
                   XDG_DATA_HOME=str(root / 'data'), XDG_CONFIG_HOME=str(root / 'config'),
                   XDG_CACHE_HOME=str(root / 'cache'), XDG_RUNTIME_DIR=str(root / 'runtime'),
                   SV_TEST_ROOT=tmp, SV_TEST_REPO=str(REPO))
        # Copy tests before install; installer leaves this test-only module alone.
        extension = root / 'data/gnome-shell/extensions' / UUID
        extension.mkdir()
        shutil.copyfile(REPO / 'gnome-extension' / UUID / 'test_lifecycle.js',
                        extension / 'test_lifecycle.js')
        run = subprocess.run(['dbus-run-session', '--', 'sh', '-c', SESSION], env=env,
                             text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             timeout=80)
        result_path = root / 'result.json'
        result = json.loads(result_path.read_text()) if result_path.exists() else {}
        first_path = root / 'first-result.json'
        first = json.loads(first_path.read_text()) if first_path.exists() else {}
        if run.returncode or not result.get('passed') or not first.get('passed'):
            raise SystemExit(f'{run.stdout}\n{result}')
        print(json.dumps({'first_startup': first, 'second_startup': result}))
        print('GNOME 51 Wayland: two cold startups and lifecycle passed; no daemon launched.')


if __name__ == '__main__':
    main()
