//! System tray and native extension frontend coordination over D-Bus.
//!
//! Handles lease tracking for `io.github.MinhCYB.SVMonitor.NativeFrontend`,
//! exports `io.github.MinhCYB.SVMonitor.Daemon` with `ReconcileFrontend()`,
//! and manages dynamic startup, suppression, restoration, and fallback
//! of the StatusNotifierItem tray icon.

use crate::config::{self, Config, Paths};
use crate::engine::Handle;
use crate::model::Snapshot;
use crate::tray::{self, SvTray};
use ksni::blocking::TrayMethods;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use zbus::MatchRule;
use zbus::blocking::MessageIterator;
use zbus::message::Type;
use zbus::names::BusName;

/// Well-known D-Bus session bus name owned exclusively by the enabled GNOME extension.
pub const NATIVE_FRONTEND_NAME: &str = "io.github.MinhCYB.SVMonitor.NativeFrontend";

/// Well-known D-Bus session bus name owned by the SVMonitor daemon.
pub const DAEMON_NAME: &str = "io.github.MinhCYB.SVMonitor.Daemon";

/// D-Bus object path where the daemon interface is exposed.
pub const DAEMON_PATH: &str = "/io/github/MinhCYB/SVMonitor/Daemon";

/// D-Bus interface name for daemon frontend reconciliation.
pub const DAEMON_INTERFACE: &str = "io.github.MinhCYB.SVMonitor.Daemon";

/// D-Bus interface exposed by the daemon to coordinate frontend state.
struct DaemonInterface {
    coordinator: Arc<FrontendCoordinator>,
}

#[zbus::interface(name = "io.github.MinhCYB.SVMonitor.Daemon")]
impl DaemonInterface {
    /// Synchronously reconcile tray state against NativeFrontend name ownership.
    ///
    /// If NativeFrontend is owned, shuts down the SNI tray and waits for
    /// de-registration to complete before returning.
    #[zbus(name = "ReconcileFrontend")]
    fn reconcile_frontend(&self) {
        self.coordinator.reconcile();
    }
}

/// Coordinates frontend tray lifecycle and D-Bus lease status.
pub struct FrontendCoordinator {
    engine: Handle,
    paths: Paths,
    cfg: Config,
    headless: bool,
    active_tray: Arc<Mutex<Option<ksni::blocking::Handle<SvTray>>>>,
    transition_lock: Mutex<()>,
    query_conn: Mutex<Option<zbus::blocking::Connection>>,
    is_shutdown: AtomicBool,
    is_started: AtomicBool,
}

impl FrontendCoordinator {
    pub(crate) fn new(engine: Handle, paths: Paths, cfg: Config, headless: bool) -> Arc<Self> {
        Arc::new(Self {
            engine,
            paths,
            cfg,
            headless,
            active_tray: Arc::new(Mutex::new(None)),
            transition_lock: Mutex::new(()),
            query_conn: Mutex::new(None),
            is_shutdown: AtomicBool::new(false),
            is_started: AtomicBool::new(false),
        })
    }

    pub(crate) fn set_query_connection(&self, conn: zbus::blocking::Connection) {
        let mut guard = self.query_conn.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(conn);
    }

    pub(crate) fn set_started(&self, started: bool) {
        self.is_started.store(started, Ordering::Release);
    }

    /// Whether the coordinator has been shut down.
    pub fn is_shutdown(&self) -> bool {
        self.is_shutdown.load(Ordering::Acquire)
    }

    /// Whether the SNI tray icon is currently active.
    pub fn is_tray_running(&self) -> bool {
        self.active_tray.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub(crate) fn active_tray(&self) -> Arc<Mutex<Option<ksni::blocking::Handle<SvTray>>>> {
        self.active_tray.clone()
    }

    /// Check whether the native frontend lease name is currently owned on D-Bus.
    pub fn is_native_frontend_owned(&self) -> bool {
        let guard = self.query_conn.lock().unwrap_or_else(|e| e.into_inner());
        let Some(conn) = &*guard else {
            return false;
        };
        let Ok(proxy) = zbus::blocking::fdo::DBusProxy::new(conn) else {
            return false;
        };
        let Ok(name) = BusName::try_from(NATIVE_FRONTEND_NAME) else {
            return false;
        };
        proxy.name_has_owner(name).unwrap_or(false)
    }

    /// Reconcile tray state against native lease ownership.
    ///
    /// Serialized by a mutex to prevent duplicate transition overlaps.
    pub fn reconcile(&self) {
        let _lock = self.transition_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_shutdown.load(Ordering::Acquire) {
            return;
        }

        let native_active = self.is_native_frontend_owned();
        if native_active {
            // Extension owns the lease: shut down active tray and wait for unregistration
            let tray_opt = self.active_tray.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(tray) = tray_opt {
                tray.shutdown().wait();
            }
        } else if !self.headless {
            // Extension absent and not headless: restore SNI tray if not already running
            let is_running = self.active_tray.lock().unwrap_or_else(|e| e.into_inner()).is_some();
            if !is_running {
                let cfg = config::load(&self.paths.config).unwrap_or_else(|_| self.cfg.clone());
                let mut tray = SvTray::new(self.engine.clone(), &self.paths, cfg);
                // Avoid blocking startup when engine.run() has not yet started.
                if self.is_started.load(Ordering::Acquire) {
                    if let Some(snap) = self.engine.snapshot() {
                        tray.snap = snap;
                    }
                }
                match tray.assume_sni_available(true).spawn() {
                    Ok(h) => {
                        let mut guard = self.active_tray.lock().unwrap_or_else(|e| e.into_inner());
                        *guard = Some(h);
                    }
                    Err(e) => {
                        eprintln!("svmonitor: failed to spawn system tray ({e}); running headless.");
                    }
                }
            }
        }
    }

    /// Shut down any active tray and mark coordinator as stopped.
    pub fn shutdown(&self) {
        let _lock = self.transition_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.is_shutdown.store(true, Ordering::Release);
        let tray_opt = self.active_tray.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(tray) = tray_opt {
            tray.shutdown().wait();
        }
        if let Some(conn) = self.query_conn.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = conn.close();
        }
    }
}

fn log_tray_started(server_count: usize) {
    if tray::watcher_present() {
        eprintln!("svmonitor: tray started ({server_count} servers)");
    } else {
        eprintln!(
            "svmonitor: tray registered but no StatusNotifierWatcher is running, so no icon is visible yet.\n  GNOME: install/enable the AppIndicator extension (Arch: gnome-shell-extension-appindicator, Debian: gnome-shell-extension-appindicator).\n  The monitor keeps working (notifications, `svmonitor status`) and the icon appears automatically once a tray host starts."
        );
    }
}

/// High-level manager of tray lifecycle, D-Bus service, and watcher thread.
pub struct FrontendManager {
    coordinator: Arc<FrontendCoordinator>,
    service_conn: Option<zbus::blocking::Connection>,
    watcher_thread: Option<std::thread::JoinHandle<()>>,
    headless_fallback: bool,
}

impl FrontendManager {
    /// Start frontend management: sets up D-Bus daemon interface, initial reconcile,
    /// and background lease watcher. Falls back to standalone tray if D-Bus unavailable.
    pub fn start(engine: Handle, paths: &Paths, cfg: Config, headless: bool) -> Self {
        let coordinator = FrontendCoordinator::new(
            engine.clone(),
            paths.clone(),
            cfg.clone(),
            headless,
        );

        let mut conn_opt = None;
        let mut watcher_thread = None;
        let mut headless_fallback = false;

        let dbus_result = (|| -> zbus::Result<(zbus::blocking::Connection, zbus::blocking::Connection, MessageIterator)> {
            // Independent query connection with NO object server, avoiding nested dispatch deadlocks.
            let query_conn = zbus::blocking::Connection::session()?;
            coordinator.set_query_connection(query_conn.clone());

            // Service connection with object server exposing ReconcileFrontend.
            let iface = DaemonInterface {
                coordinator: coordinator.clone(),
            };
            let service_conn = zbus::blocking::connection::Builder::session()?
                .name(DAEMON_NAME)?
                .serve_at(DAEMON_PATH, iface)?
                .build()?;

            // Subscribe to NameOwnerChanged synchronously on service_conn BEFORE initial reconcile
            // so no lease transition signals can be lost during startup race.
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .sender("org.freedesktop.DBus")?
                .interface("org.freedesktop.DBus")?
                .member("NameOwnerChanged")?
                .add_arg(NATIVE_FRONTEND_NAME)?
                .build();
            let iter = MessageIterator::for_match_rule(rule, &service_conn, Some(16))?;
            Ok((query_conn, service_conn, iter))
        })();

        match dbus_result {
            Ok((query_conn, service_conn, mut iter)) => {
                coordinator.set_query_connection(query_conn);
                // Cold startup check against current lease state (subscription already active)
                coordinator.reconcile();
                coordinator.set_started(true);

                if coordinator.is_tray_running() {
                    log_tray_started(cfg.servers.len());
                }

                let watcher_coord = coordinator.clone();
                let thread = std::thread::Builder::new()
                    .name("lease-watcher".into())
                    .spawn(move || {
                        while let Some(Ok(_msg)) = iter.next() {
                            if watcher_coord.is_shutdown() {
                                break;
                            }
                            watcher_coord.reconcile();
                        }
                    })
                    .ok();

                conn_opt = Some(service_conn);
                watcher_thread = thread;
            }
            Err(_) => {
                // D-Bus unavailable: fallback to standalone tray without lease coordination
                coordinator.set_started(true);
                if !headless {
                    match SvTray::new(engine.clone(), paths, cfg.clone())
                        .assume_sni_available(true)
                        .spawn()
                    {
                        Ok(h) => {
                            *coordinator.active_tray.lock().unwrap_or_else(|e| e.into_inner()) = Some(h);
                            log_tray_started(cfg.servers.len());
                        }
                        Err(spawn_err) => {
                            eprintln!(
                                "svmonitor: no system tray ({spawn_err}); running headless. Use `svmonitor status` or run with --headless."
                            );
                            headless_fallback = true;
                        }
                    }
                }
            }
        }

        Self {
            coordinator,
            service_conn: conn_opt,
            watcher_thread,
            headless_fallback,
        }
    }

    /// Snapshot sink for Engine: updates active tray if present, avoids cloning when absent.
    pub fn snapshot_sink(&self) -> Box<dyn FnMut(&Snapshot) + Send> {
        let active_tray = self.coordinator.active_tray();
        Box::new(move |s: &Snapshot| {
            let guard = active_tray.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(th) = &*guard {
                let s = s.clone();
                th.update(move |t| t.snap = s);
            }
        })
    }

    /// Returns true if tray failed to spawn and daemon fell back to headless.
    pub fn is_headless_fallback(&self) -> bool {
        self.headless_fallback
    }

    /// Reference to the internal coordinator.
    pub fn coordinator(&self) -> &Arc<FrontendCoordinator> {
        &self.coordinator
    }

    /// Orderly shutdown of tray, D-Bus connection, and watcher thread.
    pub fn shutdown(mut self) {
        self.cleanup();
    }

    fn cleanup(&mut self) {
        self.coordinator.shutdown();
        if let Some(conn) = self.service_conn.take() {
            let _ = conn.close();
        }
        if let Some(th) = self.watcher_thread.take() {
            let _ = th.join();
        }
    }
}

impl Drop for FrontendManager {
    fn drop(&mut self) {
        self.cleanup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;

    #[test]
    fn test_headless_coordinator_never_spawns_tray() {
        let paths = Paths {
            config: std::path::PathBuf::from("/nonexistent/config.toml"),
            state_dir: std::path::PathBuf::from("/nonexistent/state"),
            runtime_dir: std::path::PathBuf::from("/nonexistent/run"),
        };
        let (_engine, handle) = Engine::new(Config::default(), paths.clone(), false);
        let coord = FrontendCoordinator::new(handle, paths, Config::default(), true);
        assert!(!coord.is_tray_running());
        coord.reconcile();
        assert!(!coord.is_tray_running());
    }

    #[test]
    fn test_shutdown_lifecycle() {
        let paths = Paths {
            config: std::path::PathBuf::from("/nonexistent/config.toml"),
            state_dir: std::path::PathBuf::from("/nonexistent/state"),
            runtime_dir: std::path::PathBuf::from("/nonexistent/run"),
        };
        let (_engine, handle) = Engine::new(Config::default(), paths.clone(), false);
        let coord = FrontendCoordinator::new(handle, paths, Config::default(), true);
        assert!(!coord.is_shutdown());
        coord.shutdown();
        assert!(coord.is_shutdown());
        // Reconcile after shutdown is a no-op
        coord.reconcile();
        assert!(!coord.is_tray_running());
    }
}
