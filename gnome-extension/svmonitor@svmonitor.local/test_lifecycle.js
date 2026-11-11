// Run inside a disposable GNOME Shell, never against a working desktop.
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import GLib from 'gi://GLib';
import Gio from 'gi://Gio';

const LEASE_NAME = 'io.github.MinhCYB.SVMonitor.NativeFrontend';
const DAEMON_NAME = 'io.github.MinhCYB.SVMonitor.Daemon';
const DAEMON_PATH = '/io/github/MinhCYB/SVMonitor/Daemon';
const DAEMON_IFACE = 'io.github.MinhCYB.SVMonitor.Daemon';

export async function run(extension) {
    let checks = 0;
    const check = (condition, message) => {
        checks++;
        if (!condition) throw new Error(message);
    };

    const settle = (ms = 150) => new Promise(resolve => GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
        resolve();
        return GLib.SOURCE_REMOVE;
    }));

    const isLeaseOwned = () => {
        try {
            const reply = Gio.DBus.session.call_sync(
                'org.freedesktop.DBus',
                '/org/freedesktop/DBus',
                'org.freedesktop.DBus',
                'NameHasOwner',
                new GLib.Variant('(s)', [LEASE_NAME]),
                new GLib.VariantType('(b)'),
                Gio.DBusCallFlags.NONE,
                -1,
                null
            );
            return reply.deepUnpack()[0];
        } catch {
            return false;
        }
    };

    const getLeaseOwner = () => {
        try {
            const reply = Gio.DBus.session.call_sync(
                'org.freedesktop.DBus',
                '/org/freedesktop/DBus',
                'org.freedesktop.DBus',
                'GetNameOwner',
                new GLib.Variant('(s)', [LEASE_NAME]),
                new GLib.VariantType('(s)'),
                Gio.DBusCallFlags.NONE,
                -1,
                null
            );
            return reply.deepUnpack()[0];
        } catch {
            return null;
        }
    };

    const origAcquire = extension._acquireLease;
    const origReconcile = extension._reconcileDaemon;
    let mockDaemonRegId = 0;
    let mockDaemonOwnerId = 0;

    try {
        // 1. Cold startup assertions
        const initialIndicator = Main.panel.statusArea[extension.uuid];
        check(Boolean(initialIndicator), 'cold startup creates native panel button');
        check(
            initialIndicator.visible && (initialIndicator.container ? initialIndicator.container.visible : true),
            'native button visible after readiness'
        );
        check(isLeaseOwned(), 'cold startup automatically takes session D-Bus lease');
        check(
            getLeaseOwner() === Gio.DBus.session.get_unique_name(),
            'session D-Bus lease owned by current Shell session connection'
        );
        check(
            extension._dirRetryTimeoutId > 0,
            'startup without daemon schedules cache directory discovery'
        );

        // 2. Disable releases native UI and D-Bus lease
        extension.disable();
        check(!Main.panel.statusArea[extension.uuid], 'disable removes native panel button');
        check(!isLeaseOwned(), 'disable releases session D-Bus lease name');
        check(
            !extension._timers && !extension._fileMonitor && !extension._cancellable,
            'disable releases I/O and timers'
        );
        check(!extension._hasLease && !extension._nameOwnerId, 'disable clears lease tracking state');

        // 3. Re-enable recovers native button and lease; repeated enable is safe
        await extension.enable();
        check(Boolean(Main.panel.statusArea[extension.uuid]), 'enable restores native button');
        check(Main.panel.statusArea[extension.uuid].visible, 'native button visible after enable');
        check(isLeaseOwned(), 'enable re-acquires session D-Bus lease');

        await extension.enable();
        check(
            Boolean(Main.panel.statusArea[extension.uuid]),
            'repeated enable is safe and keeps native button intact'
        );
        check(Main.panel.statusArea[extension.uuid].visible, 'native button visible after repeated enable');
        check(isLeaseOwned(), 'repeated enable maintains session D-Bus lease');

        // 4. Daemon handshake via ReconcileFrontend
        let reconcileCalled = 0;
        const introspectionXml = `
<node>
  <interface name="${DAEMON_IFACE}">
    <method name="ReconcileFrontend" />
  </interface>
</node>`;
        const nodeInfo = Gio.DBusNodeInfo.new_for_xml(introspectionXml);
        mockDaemonRegId = Gio.DBus.session.register_object(
            DAEMON_PATH,
            nodeInfo.interfaces[0],
            (_conn, _sender, _path, _iface, method, _params, invocation) => {
                if (method === 'ReconcileFrontend') {
                    reconcileCalled++;
                    invocation.return_value(null);
                }
            },
            null,
            null
        );

        await new Promise((resolve) => {
            mockDaemonOwnerId = Gio.bus_own_name(
                Gio.BusType.SESSION,
                DAEMON_NAME,
                Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
                null,
                () => resolve(),
                () => resolve()
            );
        });

        extension.disable();
        await extension.enable();
        check(reconcileCalled > 0, 'enable calls ReconcileFrontend on daemon when present');
        check(Boolean(Main.panel.statusArea[extension.uuid]), 'native button ready after daemon handshake');

        // Clean up mock daemon
        if (mockDaemonRegId) {
            Gio.DBus.session.unregister_object(mockDaemonRegId);
            mockDaemonRegId = 0;
        }
        if (mockDaemonOwnerId) {
            Gio.bus_unown_name(mockDaemonOwnerId);
            mockDaemonOwnerId = 0;
        }
        await settle(50);

        // 5. Injected lease acquisition failure
        extension.disable();
        extension._acquireLease = function () {
            return Promise.reject(new Error('injected lease failure'));
        };
        let failed = false;
        try {
            await extension.enable();
        } catch {
            failed = true;
        }
        check(failed, 'lease acquisition failure propagates');
        check(!Main.panel.statusArea[extension.uuid], 'failed enable cleans up native button');
        check(!isLeaseOwned(), 'failed enable does not retain lease name');
        check(
            !extension._timers && !extension._cancellable,
            'failed enable releases resources'
        );
        extension._acquireLease = origAcquire;

        // 6. Injected daemon handshake failure
        extension._reconcileDaemon = function () {
            return Promise.reject(new Error('injected handshake failure'));
        };
        failed = false;
        try {
            await extension.enable();
        } catch {
            failed = true;
        }
        check(failed, 'daemon handshake error propagates');
        check(!Main.panel.statusArea[extension.uuid], 'handshake failure cleans up native button');
        check(!isLeaseOwned(), 'handshake failure releases lease name');
        extension._reconcileDaemon = origReconcile;

        // 7. Clean re-enable owns a new generation
        await extension.enable();
        const activeGeneration = extension._cancellable;
        check(
            activeGeneration !== null && !activeGeneration.is_cancelled(),
            'clean enable creates active cancellable'
        );
        check(
            Boolean(Main.panel.statusArea[extension.uuid]),
            're-enable recovers native button UI'
        );
        check(
            Main.panel.statusArea[extension.uuid].visible,
            'native button visible after clean re-enable'
        );
        check(isLeaseOwned(), 're-enable recovers lease ownership');

        extension.disable();
        check(activeGeneration.is_cancelled(), 'disable cancels generation');
        await extension.enable();
        check(
            extension._cancellable !== activeGeneration && !extension._cancellable.is_cancelled(),
            're-enable owns a new I/O generation'
        );

        // 8. Stale pending enable then disable/re-enable regression test
        const staleGen = (extension._lifecycleGeneration ?? 0) + 1;
        let releaseStalePromise;
        const staleGate = new Promise((resolve) => { releaseStalePromise = resolve; });
        const hookOriginal = extension._acquireLease;

        extension._acquireLease = function (gen) {
            if (gen === staleGen) {
                return staleGate.then(() => hookOriginal.call(this, gen));
            }
            return hookOriginal.call(this, gen);
        };

        extension.disable();
        const pendingStaleEnable = extension.enable();

        // While pendingStaleEnable is waiting on staleGate, disable and re-enable a new generation
        extension.disable();
        await extension.enable();

        check(
            Boolean(Main.panel.statusArea[extension.uuid]),
            're-enable creates native button for new generation'
        );
        check(Main.panel.statusArea[extension.uuid].visible, 'new generation native button is visible');
        check(isLeaseOwned(), 'new generation owns session D-Bus lease');

        // Now unblock the stale pending enable
        releaseStalePromise();
        await pendingStaleEnable;

        // Verify that the completion of the stale cancelled enable did NOT tear down the new generation
        check(
            Boolean(Main.panel.statusArea[extension.uuid]),
            'stale enable completion does not tear down active generation button'
        );
        check(
            Main.panel.statusArea[extension.uuid].visible,
            'active generation button remains visible'
        );
        check(isLeaseOwned(), 'active generation retains D-Bus lease ownership');

        extension._acquireLease = origAcquire;

        // 9. Late runtime directory discovery
        GLib.mkdir_with_parents(extension._runtimeDir, 0o700);
        await settle(4300);
        check(
            Boolean(extension._fileMonitor) && extension._dirRetryTimeoutId === 0,
            'late runtime directory is monitored without starting a daemon'
        );

        return { checks, passed: true };
    } finally {
        extension._acquireLease = origAcquire;
        extension._reconcileDaemon = origReconcile;
        if (mockDaemonRegId) {
            try { Gio.DBus.session.unregister_object(mockDaemonRegId); } catch {}
        }
        if (mockDaemonOwnerId) {
            try { Gio.bus_unown_name(mockDaemonOwnerId); } catch {}
        }
    }
}
