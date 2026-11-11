// Run inside a disposable GNOME Shell, never against a working desktop.
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import GLib from 'gi://GLib';

export async function run(extension) {
    let checks = 0;
    const check = (condition, message) => {
        checks++;
        if (!condition) throw new Error(message);
    };
    const settle = () => new Promise(resolve => GLib.timeout_add(GLib.PRIORITY_DEFAULT, 150, () => {
        resolve();
        return GLib.SOURCE_REMOVE;
    }));
    const tray = new PanelMenu.Button(0.5, 'SVMonitor regression tray', false);
    tray._indicator = {id: 'svmonitor'};
    tray.hide(); // SNI properties can finish loading after the actor is inserted.
    const unrelated = new PanelMenu.Button(0.5, 'Unrelated regression tray', false);
    unrelated._indicator = {id: 'svmonitor-helper'};
    const originalSetup = extension._setupAppIndicatorTakeover;
    try {
        check(Boolean(Main.panel.statusArea[extension.uuid]), 'cold startup creates native panel button');
        check(extension._dirRetryTimeoutId > 0, 'startup without daemon schedules cache directory discovery');
        Main.panel.addToStatusArea('svmonitor-regression-tray', tray);
        Main.panel.addToStatusArea('svmonitor-regression-other', unrelated);
        await settle();
        check(!tray.visible, 'late SNI wrapped button is hidden');
        check(unrelated.visible, 'unrelated SNI remains visible');
        tray.show();
        check(!tray.visible, 'SNI visibility updates cannot duplicate native icon');
        extension.disable();
        check(tray.visible, 'disable restores fallback');
        check(!Main.panel.statusArea[extension.uuid], 'disable removes native panel button');
        check(!extension._timers && !extension._fileMonitor && !extension._cancellable,
            'disable releases I/O and timers');
        check(extension._signals.length === 0, 'disable disconnects external signals');
        extension.enable();
        check(!tray.visible, 'enable takes over existing SNI');
        const staleGeneration = extension._cancellable;
        extension.disable();
        extension._setupAppIndicatorTakeover = function () {
            originalSetup.call(this);
            throw new Error('injected initialization failure');
        };
        let failed = false;
        try { extension.enable(); } catch { failed = true; }
        check(failed, 'initialization error propagates to GNOME');
        check(tray.visible && !Main.panel.statusArea[extension.uuid], 'failed enable restores fallback without native orphan');
        check(!extension._timers && !extension._cancellable && extension._signals.length === 0,
            'failed enable releases resources');
        extension._setupAppIndicatorTakeover = originalSetup;
        extension.enable();
        check(staleGeneration.is_cancelled() && extension._cancellable !== staleGeneration,
            're-enable owns a new I/O generation');
        check(!tray.visible && Boolean(Main.panel.statusArea[extension.uuid]), 're-enable recovers native UI');
        // The daemon may create its runtime directory only after Shell startup.
        GLib.mkdir_with_parents(extension._runtimeDir, 0o700);
        await new Promise(resolve => GLib.timeout_add(GLib.PRIORITY_DEFAULT, 4300, () => {
            resolve();
            return GLib.SOURCE_REMOVE;
        }));
        check(Boolean(extension._fileMonitor) && extension._dirRetryTimeoutId === 0,
            'late runtime directory is monitored without starting a daemon');
        return {checks, passed: true};
    } finally {
        extension._setupAppIndicatorTakeover = originalSetup;
        tray.destroy();
        unrelated.destroy();
    }
}
