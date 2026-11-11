//! Integration tests for dynamic frontend coordination and D-Bus lease management.
//!
//! Tests real daemon frontend lease behavior on a private session bus:
//! - SNI tray starts when no lease is present.
//! - Registered SNI item disappears when native lease is acquired and ReconcileFrontend() is called.
//! - SNI tray reappears when native lease is lost (released or disconnected).
//! - Single Engine instance remains active; no engine restarts.
//! - Cold startup suppresses SNI if native lease is already owned.
//! - Explicit --headless prohibits tray unconditionally.
//! - Clean shutdown cleanly joins threads and de-registers D-Bus items.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use svmonitor::config::{Config, Paths, Server};
use svmonitor::engine::Engine;
use svmonitor::frontend::{
    DAEMON_INTERFACE, DAEMON_NAME, DAEMON_PATH, FrontendManager, NATIVE_FRONTEND_NAME,
};
use zbus::blocking::{Connection, connection::Builder};

struct Bus(Child);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_bus() -> Option<Bus> {
    let mut c = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut line = String::new();
    BufReader::new(c.stdout.take()?).read_line(&mut line).ok()?;
    // SAFETY: this test file is an independent binary test target run in its own process.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", line.trim()) };
    Some(Bus(c))
}

struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
    ) {
        let sender = hdr.sender().map(|s| s.to_string()).unwrap_or_default();
        let full = if service.starts_with('/') {
            format!("{sender}{service}")
        } else {
            service.to_string()
        };
        self.items.lock().unwrap().push(full);
    }
    fn register_status_notifier_host(&self, _s: &str) {}
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

fn wait_for<T>(secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timeout waiting for condition");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn is_name_owned(conn: &Connection, name: &str) -> bool {
    let Ok(reply) = conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &(name,),
    ) else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

#[test]
fn test_native_frontend_dbus_lifecycle() {
    let Some(_bus) = start_bus() else {
        eprintln!("dbus-daemon not available; skipping test");
        return;
    };

    // 1. Setup fake StatusNotifierWatcher desktop host
    let items = Arc::new(Mutex::new(Vec::new()));
    let desktop = Builder::session()
        .unwrap()
        .name("org.kde.StatusNotifierWatcher")
        .unwrap()
        .serve_at(
            "/StatusNotifierWatcher",
            Watcher {
                items: items.clone(),
            },
        )
        .unwrap()
        .build()
        .unwrap();

    // 2. Setup isolated paths and config
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        config: dir.path().join("config.toml"),
        state_dir: dir.path().join("state"),
        runtime_dir: dir.path().join("run"),
    };
    let mut cfg = Config::default();
    cfg.add(Server {
        host: Some("127.0.0.1".into()),
        enabled: false,
        ..Server::alias("demo")
    })
    .unwrap();
    svmonitor::config::save(&paths.config, &cfg).unwrap();

    // 3. Start real Engine + FrontendManager
    let (mut engine, handle) = Engine::new(cfg.clone(), paths.clone(), false);
    let frontend = FrontendManager::start(handle.clone(), &paths, cfg.clone(), false);
    engine.add_sink(frontend.snapshot_sink());
    let eng_thread = std::thread::spawn(move || engine.run());

    // 4. Initial state: tray icon should be active and registered on SNI watcher
    let initial_item = wait_for(5, || items.lock().unwrap().first().cloned());
    assert!(
        initial_item.contains("org.kde.StatusNotifierItem")
            || initial_item.contains("/StatusNotifierItem"),
        "unexpected registered item: {initial_item}"
    );
    assert!(frontend.coordinator().is_tray_running());

    let svc_name = if initial_item.starts_with(':') {
        initial_item.split('/').next().unwrap().to_string()
    } else {
        initial_item.clone()
    };
    // 5a. Regression: ReconcileFrontend called without holding lease must keep tray running
    let ext_conn = Connection::session().unwrap();
    assert!(!is_name_owned(&desktop, NATIVE_FRONTEND_NAME));
    ext_conn
        .call_method(
            Some(DAEMON_NAME),
            DAEMON_PATH,
            Some(DAEMON_INTERFACE),
            "ReconcileFrontend",
            &(),
        )
        .expect("ReconcileFrontend call without lease should succeed");
    assert!(
        frontend.coordinator().is_tray_running(),
        "ReconcileFrontend without lease must keep tray running"
    );
    assert!(is_name_owned(&desktop, &svc_name));

    // 5b. Extension acquires lease and calls ReconcileFrontend()
    ext_conn.request_name(NATIVE_FRONTEND_NAME).unwrap();
    assert!(is_name_owned(&desktop, NATIVE_FRONTEND_NAME));
    ext_conn
        .call_method(
            Some(DAEMON_NAME),
            DAEMON_PATH,
            Some(DAEMON_INTERFACE),
            "ReconcileFrontend",
            &(),
        )
        .expect("ReconcileFrontend call should succeed");

    // Tray must be shut down immediately upon method return
    assert!(
        !frontend.coordinator().is_tray_running(),
        "tray must not be running after native frontend claims lease"
    );
    assert!(
        !is_name_owned(&desktop, &svc_name),
        "SNI service name must be released when suppressed"
    );

    // 6. Verify single engine instance is alive and unaffected
    let snap = handle.snapshot().expect("engine should respond to snapshot request");
    assert_eq!(snap.servers.len(), 1);

    // 7. Extension releases lease: tray must be restored by watcher thread
    let count_before = items.lock().unwrap().len();
    ext_conn.release_name(NATIVE_FRONTEND_NAME).unwrap();
    assert!(!is_name_owned(&desktop, NATIVE_FRONTEND_NAME));

    wait_for(5, || {
        if frontend.coordinator().is_tray_running() {
            Some(())
        } else {
            None
        }
    });
    assert!(
        frontend.coordinator().is_tray_running(),
        "tray must reappear when native lease is released"
    );

    let restored_item = wait_for(5, || {
        let g = items.lock().unwrap();
        if g.len() > count_before {
            g.last().cloned()
        } else {
            None
        }
    });
    let restored_svc = if restored_item.starts_with(':') {
        restored_item.split('/').next().unwrap().to_string()
    } else {
        restored_item
    };
    assert!(
        is_name_owned(&desktop, &restored_svc),
        "restored SNI item must be owned on D-Bus"
    );
    // 7b. Regression: abrupt lease owner disconnect (connection close) + engine command during suppression
    let abrupt_conn = Connection::session().unwrap();
    abrupt_conn.request_name(NATIVE_FRONTEND_NAME).unwrap();
    abrupt_conn
        .call_method(
            Some(DAEMON_NAME),
            DAEMON_PATH,
            Some(DAEMON_INTERFACE),
            "ReconcileFrontend",
            &(),
        )
        .expect("ReconcileFrontend during abrupt owner test");
    assert!(!frontend.coordinator().is_tray_running());

    // Command transition under engine while native suppression is active:
    // Initial server is disabled; enable it under engine.
    handle.set_enabled("demo", true).unwrap();
    assert!(handle.snapshot().unwrap().servers[0].enabled);

    let count_before_abrupt = items.lock().unwrap().len();

    // Abruptly close connection (simulates extension crash / exit)
    abrupt_conn.close().unwrap();

    wait_for(5, || {
        if frontend.coordinator().is_tray_running() {
            Some(())
        } else {
            None
        }
    });
    assert!(
        frontend.coordinator().is_tray_running(),
        "tray must reappear when abrupt connection is closed"
    );

    let restored_abrupt_item = wait_for(5, || {
        let g = items.lock().unwrap();
        if g.len() > count_before_abrupt {
            g.last().cloned()
        } else {
            None
        }
    });
    assert!(is_name_owned(&desktop, &restored_abrupt_item));

    // Reset back to disabled to avoid probe activity
    handle.set_enabled("demo", false).unwrap();
    assert!(!handle.snapshot().unwrap().servers[0].enabled);

    // 7c. Regression: immediate acquire/release races
    for _ in 0..5 {
        ext_conn.request_name(NATIVE_FRONTEND_NAME).unwrap();
        ext_conn
            .call_method(
                Some(DAEMON_NAME),
                DAEMON_PATH,
                Some(DAEMON_INTERFACE),
                "ReconcileFrontend",
                &(),
            )
            .unwrap();
        ext_conn.release_name(NATIVE_FRONTEND_NAME).unwrap();
    }
    wait_for(5, || {
        if frontend.coordinator().is_tray_running() {
            Some(())
        } else {
            None
        }
    });
    assert!(
        frontend.coordinator().is_tray_running(),
        "tray must settle to running after acquire/release races"
    );

    // 8. Cleanly shutdown first daemon instance
    handle.shutdown();
    eng_thread.join().unwrap();
    frontend.shutdown();

    // 9. Cold startup suppression check:
    // If lease already active on cold start, SNI tray is suppressed
    ext_conn.request_name(NATIVE_FRONTEND_NAME).unwrap();
    assert!(is_name_owned(&desktop, NATIVE_FRONTEND_NAME));

    let paths_cold = Paths {
        config: dir.path().join("config_cold.toml"),
        state_dir: dir.path().join("state_cold"),
        runtime_dir: dir.path().join("run_cold"),
    };
    svmonitor::config::save(&paths_cold.config, &cfg).unwrap();
    let (eng_cold, handle_cold) = Engine::new(cfg.clone(), paths_cold.clone(), false);
    let frontend_cold = FrontendManager::start(handle_cold.clone(), &paths_cold, cfg.clone(), false);
    let eng_cold_thread = std::thread::spawn(move || eng_cold.run());

    assert!(
        !frontend_cold.coordinator().is_tray_running(),
        "cold startup must suppress SNI tray when native lease is already owned"
    );

    // Now release lease; cold frontend must restore tray promptly without 5s timeout
    ext_conn.release_name(NATIVE_FRONTEND_NAME).unwrap();
    wait_for(5, || {
        if frontend_cold.coordinator().is_tray_running() {
            Some(())
        } else {
            None
        }
    });
    assert!(frontend_cold.coordinator().is_tray_running());
    handle_cold.shutdown();
    eng_cold_thread.join().unwrap();
    frontend_cold.shutdown();

    // 10. Explicit --headless forbids tray unconditionally
    let paths_hl = Paths {
        config: dir.path().join("config_hl.toml"),
        state_dir: dir.path().join("state_hl"),
        runtime_dir: dir.path().join("run_hl"),
    };
    svmonitor::config::save(&paths_hl.config, &cfg).unwrap();
    let (_eng_hl, handle_hl) = Engine::new(cfg.clone(), paths_hl.clone(), false);
    let frontend_headless = FrontendManager::start(handle_hl, &paths_hl, cfg.clone(), true);
    assert!(
        !frontend_headless.coordinator().is_tray_running(),
        "headless manager must never spawn tray"
    );
    frontend_headless.coordinator().reconcile();
    assert!(!frontend_headless.coordinator().is_tray_running());
    frontend_headless.shutdown();
}

