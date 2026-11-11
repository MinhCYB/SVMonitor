# Native GNOME 51 dashboard

Target: current CachyOS GNOME 51.1 Wayland session only. No GTK window in this path.

## Install

```sh
cargo build --release --bin svmonitor
install -m755 target/release/svmonitor ~/.local/bin/svmonitor.new
mv ~/.local/bin/svmonitor.new ~/.local/bin/svmonitor
scripts/install-gnome-extension.sh
```

The native extension reads the daemon's cached `state.json`. Actions invoke the typed `svmonitor ui` CLI asynchronously; only Check/Refresh All requests a probe. Existing SSH config, keys, notifications and monitoring remain managed by Rust.

## Persistent registration and startup

The installer installs the standard per-user extension directory and persists this UUID in
GNOME's `org.gnome.shell enabled-extensions`, removing it from `disabled-extensions` (which
takes precedence). Other UUIDs and the global user-extension switch are preserved. GNOME
discovers the directory and initializes `extension.js` at each normal user-session startup.
No Looking Glass registration, D-Bus Eval, unsafe mode, or login helper is required.

For an extension already known to the running Shell, installation requests immediate enable.
A newly installed UUID may require the next normal login for discovery; the installer reports
that condition instead of restarting Wayland Shell. Updated ES modules also take effect at
the next login, since GNOME caches imports. Do not log out or reboot while other work runs.

Upgrade the daemon binary and extension together. Installing files does not replace an
already running daemon or GNOME's cached extension module. Without restarting the working
desktop, the complete new pairing takes effect at the next normal login. Do not use Looking
Glass or a differently named module to bypass Shell's module cache.

The extension does not start `svmonitor run` or install another autostart process. Keep the
existing daemon service or XDG autostart configuration. A healthy native frontend owns
`io.github.MinhCYB.SVMonitor.NativeFrontend` on the session D-Bus. The daemon checks that
ownership before creating a StatusNotifierItem and watches ownership changes. While native
is active, no legacy SNI is exported; no AppIndicator actors or other apps are touched.

At enable, the native button stays hidden until ownership is acquired and the daemon has
acknowledged tray shutdown through `ReconcileFrontend`. If the daemon is not running yet,
it observes the ownership on startup and starts without a tray. The same rule applies after
daemon restart. Monitoring, notifications, cache and SSH commands use the same Rust engine.
Disable removes the native button and releases ownership; the running daemon recreates its
tray without restart. Shell/session exit also releases the D-Bus name automatically.

`svmonitor run --headless` explicitly forbids tray creation, including fallback. It is not the
automatic GNOME mode: use ordinary `svmonitor run` if automatic legacy fallback is wanted.
`--no-notify` remains independent. Other desktops retain the native tray by default.

If GNOME's global user-extension switch is off, installation cannot override that deliberate
setting. Likewise, manually disabling SVMonitor keeps it disabled across login until enabled
again. The legacy AppIndicator remains the fallback in those cases.

## Persistence regression checks

Run `python3 tests/test_installer.py` for isolated installer regressions and
`python3 scripts/test-gnome-lifecycle.py` for real GNOME 51 Wayland lifecycle checks.
The Shell runner uses a temporary XDG home, explicit keyfile GSettings backend and private
D-Bus. It never restarts or logs out the working desktop. Expected initialization-error logs
come from fault injection. A cold disposable Shell is not a physical reboot.

Ownership validation on GNOME 51.1 Wayland: two disposable cold startups passed 37 lifecycle
assertions each. The integrated real-daemon runner (`--with-daemon`) verified daemon-first
startup, SNI withdrawal after handshake, tray restoration on disable, and daemon restart with
the native lease already held. `--screenshot PATH` captures the opened native popup. Rust
private-bus regressions additionally cover spurious reconcile calls, rapid ownership changes,
explicit headless mode and engine continuity. Desktop D-Bus tests exercise notifications;
`native_ui` and `daemon_lifecycle` tests exercise CLI/SSH dispatch and cache/reload behavior.

The installed working daemon was deliberately not restarted during deployment; the verified
release binary and extension files are staged for the next normal login. Do not interpret
the old in-memory extension as a hot-loaded verification of this upgrade.

The physical reboot/login acceptance check still requires an authorized reboot. After that
login, `gnome-extensions info svmonitor@svmonitor.local` must report `ACTIVE`, opening the
panel icon must show the native popup, and `systemctl --user show svmonitor.service -p MainPID`
must identify the single existing daemon. No registration command should be run.

## Rollback

```sh
gnome-extensions disable svmonitor@svmonitor.local
```

The extension destroys its panel button, cancels I/O/timers and releases its D-Bus ownership. The running daemon restores the legacy SNI without restarting its engine (unless explicitly started with `--headless`). The previous menu and optional `svmonitor-popup` remain available. No AppIndicator files or global settings are modified.

## Desktop behavior

One click opens a native panel popup. Outside click or Escape closes it. Header/footer stay fixed; only the server list scrolls. CPU/RAM are equal-width columns. Current throughput is not displayed for stale/offline data. Expanded rows expose SSH, Check, Pause/Resume and management actions. Settings opens the existing config; it does not launch a second monitoring engine.

Collapsed cards contain server/status, CPU, RAM, network and check age; Disk is never rendered there.
Expanded details add SSH/Tailscale, system, uptime and the most-used filesystem's Disk label,
used/total GiB, percentage and progress bar before the actions. Offline cards retain these last-known
values with a stale marker instead of presenting current throughput.

CPU, RAM and Disk share the same 5 px height, 3 px corner radius and horizontal LTR layout.
Fill width follows the allocated track width; 0% hides the fill and 100% fills the track.
`St.Bin` centered its child even with `x_align: START`; horizontal `St.BoxLayout` fixes the allocation
rather than offsetting the fill with CSS. No animation or per-bar timer is used.

Disk alone stretches across the available Details width; CPU/RAM keep their 180 px tracks.
The Disk mount and percentage share a header, used/total GiB sit below, and the full-width track
is last. Detail text opacity is raised without changing the theme foreground or popup geometry.

## Verified on the current desktop

- GNOME 51.1 Wayland, two live server caches: native panel popup, two cards, CPU/RAM columns, RX/TX and details. Direct Shell screenshots avoid portal screenshot UI closing the popup.
- Check, Refresh All, Pause/Resume and SSH launcher exercised through the extension; SSH terminal process observed. Settings launched the default editor. Manage drawer exposes removal; real server removal deliberately not exercised.
- Offline presentation uses last-known values, suppresses current throughput; isolated fixtures never interrupt a server. Sixteen-server fixture: list height 520 logical px, menu 614 px, footer 52 px.
- Native/legacy coordination now uses session D-Bus ownership rather than hiding AppIndicator actors. Legacy actor-takeover checks from the previous implementation are superseded by frontend ownership regressions.
- Current monitor geometry: 1920×1080 and 2560×1440. Shell theme scale switched to 2 and restored to 1; this is a runtime smoke check, not exhaustive fractional-scaling or alternate-monitor visual verification.
- GJS presentation regressions: 76 passed. Rust `native_ui` integration checks: 3 passed. Only GNOME 51 is declared supported by this extension.
- Final polish: `test_widgets.js` checks real Shell actors at 0/1/5/10/50/90/99/100%, collapsed/expanded, offline/stale and sixteen servers: 124 checks passed in each dark/light theme. Disk width equals its Details resource width; CPU/RAM remain 180 px. Original theme restored.
- Pre-merge review caught missed same-directory atomic cache renames. The monitor now matches both source and destination filenames. `test_cache.js` exercises three successive real Gio atomic replacements without reopening the popup; no daemon writes or server actions are involved.

### Widget regression runner

These checks require the actual Shell/St runtime, not standalone `gjs`. From Looking Glass in a
development session with the extension already active, run (replace the source path):

```js
(async () => { const tests = await import('file:///absolute/path/SVMonitor/gnome-extension/svmonitor@svmonitor.local/test_widgets.js'); return await tests.run(Main.extensionManager.lookup('svmonitor@svmonitor.local').stateObj._indicator); })()
```

Expected: `{checks: 124, failures: []}`. The runner creates temporary fixture actors, invokes no server
actions, restores indicator state and destroys the fixtures. Reloaded test modules need a fresh URI
because Shell caches ES modules; no Shell restart or unsafe-mode switch is required.

The same Shell runner can import `test_cache.js` and call `run(extension)` with the active extension
object instead of its indicator. Expected: `passed: true`, with three strictly increasing reload
counts. Its temporary directory and monitor are removed after the check.

See [benchmarks](BENCHMARKS.md) for whole-Shell measurements; these cannot establish extension-private RSS or CPU.

## Final screenshots

![GNOME native dashboard, dark](images/gnome-dashboard-dark.png)

![GNOME native dashboard, light](images/gnome-dashboard-light.png)

Actual GNOME 51 Wayland captures with live cached metrics. Server aliases replaced in memory with
`server-01`/`server-02` before capture; metrics unchanged. Only popup pixels are retained, without
desktop content or image metadata. The UI snapshot and theme were restored afterward.
