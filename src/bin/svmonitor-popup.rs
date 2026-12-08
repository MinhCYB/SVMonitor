//! On-demand GTK4 dashboard styled to match the native GNOME Shell dashboard.
//! Designed as a lightweight popover for Hyprland / Wayland / X11 tray hosts.
//! Closing the window terminates this process.

use gtk4::{self as gtk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};
use svmonitor::{
    config::{self, Paths},
    ipc::{self, UiCommand},
    launcher,
    model::{DiskUsage, Metrics, NetRate, Overall, ServerView, Snapshot, SshState, TsState},
    util,
};

const CSS: &str = r#"
window.svmonitor-window {
    border-radius: 14px;
    font-size: 13px;
}

window.svmonitor-dark {
    background-color: #242424;
    color: #eeeeec;
}

window.svmonitor-light {
    background-color: #f6f5f4;
    color: #2e3436;
}

.svmonitor-shell {
    border-radius: 14px;
}

window.svmonitor-dark .svmonitor-shell {
    border: 1px solid rgba(255, 255, 255, 0.12);
}

window.svmonitor-light .svmonitor-shell {
    border: 1px solid rgba(0, 0, 0, 0.12);
}

/* Header */
.svmonitor-header {
    padding: 12px 16px 10px 16px;
}

.svmonitor-header-title {
    font-size: 16px;
    font-weight: 700;
}

/* Status & Summary Badges */
.svmonitor-badge {
    font-size: 11px;
    font-weight: 600;
    padding: 2px 10px;
    border-radius: 9999px;
}

.svmonitor-badge-online {
    background-color: rgba(46, 194, 126, 0.20);
    color: #2ec27e;
    border: 1px solid rgba(46, 194, 126, 0.40);
}

.svmonitor-badge-warning {
    background-color: rgba(245, 194, 17, 0.20);
    color: #f5c211;
    border: 1px solid rgba(245, 194, 17, 0.40);
}

.svmonitor-badge-down {
    background-color: rgba(224, 27, 36, 0.20);
    color: #e01b24;
    border: 1px solid rgba(224, 27, 36, 0.40);
}

.svmonitor-badge-attention {
    background-color: rgba(255, 120, 0, 0.20);
    color: #ff7800;
    border: 1px solid rgba(255, 120, 0, 0.40);
}

.svmonitor-badge-local {
    background-color: rgba(53, 132, 228, 0.20);
    color: #3584e4;
    border: 1px solid rgba(53, 132, 228, 0.40);
}

.svmonitor-badge-disabled {
    background-color: rgba(119, 118, 123, 0.20);
    color: #9a9996;
    border: 1px solid rgba(119, 118, 123, 0.40);
}

.svmonitor-badge-unknown {
    background-color: rgba(154, 153, 150, 0.20);
    color: #9a9996;
    border: 1px solid rgba(154, 153, 150, 0.40);
}

/* Optional Notes Banner */
.svmonitor-banner {
    margin: 0 12px 6px 12px;
    padding: 6px 10px;
    border-radius: 8px;
    font-size: 11.5px;
    background-color: rgba(245, 194, 17, 0.14);
    border: 1px solid rgba(245, 194, 17, 0.30);
}

/* Scroll & Cards Container */
.svmonitor-cards-container {
    padding: 4px 12px 10px 12px;
}

/* Server Card */
.svmonitor-card {
    border-radius: 10px;
    padding: 10px 12px;
    background-color: rgba(128, 128, 128, 0.12);
    border: 1px solid rgba(128, 128, 128, 0.20);
    transition: background-color 120ms ease, border-color 120ms ease;
}

.svmonitor-card:hover {
    background-color: rgba(128, 128, 128, 0.18);
    border-color: rgba(128, 128, 128, 0.35);
}

.svmonitor-card-expanded {
    background-color: rgba(128, 128, 128, 0.18);
    border-color: rgba(53, 132, 228, 0.45);
}

.svmonitor-card-expanded:hover {
    border-color: rgba(53, 132, 228, 0.60);
}

.svmonitor-card-disabled {
    opacity: 0.65;
}

/* Status Dot */
.svmonitor-status-dot {
    min-width: 10px;
    min-height: 10px;
    border-radius: 5px;
}

.svmonitor-dot-online { background-color: #2ec27e; }
.svmonitor-dot-warning { background-color: #f5c211; }
.svmonitor-dot-down { background-color: #e01b24; }
.svmonitor-dot-attention { background-color: #ff7800; }
.svmonitor-dot-local { background-color: #3584e4; }
.svmonitor-dot-disabled { background-color: #77767b; }
.svmonitor-dot-unknown { background-color: #9a9996; }

.svmonitor-card-name {
    font-size: 14px;
    font-weight: 700;
}

.svmonitor-card-target {
    font-size: 11.5px;
    opacity: 0.68;
}

/* Metric Columns */
.svmonitor-col-header {
    font-size: 11.5px;
    font-weight: 600;
    opacity: 0.85;
}

.svmonitor-col-value {
    font-size: 11.5px;
    font-weight: 700;
}

.svmonitor-col-sub {
    font-size: 11px;
    opacity: 0.78;
}

progressbar.svmonitor-progress trough {
    min-height: 5px;
    border-radius: 3px;
    background-color: rgba(128, 128, 128, 0.30);
    border: none;
}

progressbar.svmonitor-progress progress {
    min-height: 5px;
    border-radius: 3px;
    background-color: #3584e4;
    border: none;
}

progressbar.svmonitor-progress-warning progress {
    background-color: #f5c211;
}

progressbar.svmonitor-progress-critical progress {
    background-color: #e01b24;
}

/* Network, Age, Alert & Error Rows */
.svmonitor-net-row {
    font-size: 11.5px;
    opacity: 0.85;
}

.svmonitor-age-row {
    font-size: 11px;
    opacity: 0.65;
}

.svmonitor-alert-text {
    font-size: 11.5px;
    color: #e01b24;
    font-weight: 600;
}

.svmonitor-issue-detail {
    font-size: 11px;
    color: #ff9f43;
    opacity: 0.92;
}

/* Expanded Detail Section */
.svmonitor-detail-box {
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid rgba(128, 128, 128, 0.20);
}

.svmonitor-detail-label {
    font-size: 11.5px;
    font-weight: 600;
}

.svmonitor-detail-value {
    font-size: 11.5px;
    opacity: 0.90;
}

/* Buttons */
button.svmonitor-btn {
    padding: 5px 11px;
    min-height: 0;
    min-width: 0;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 600;
    background-image: none;
    background-color: rgba(128, 128, 128, 0.16);
    border: 1px solid rgba(128, 128, 128, 0.25);
    box-shadow: none;
}

button.svmonitor-btn:hover {
    background-color: rgba(128, 128, 128, 0.28);
    border-color: rgba(128, 128, 128, 0.42);
}

button.svmonitor-btn:active {
    background-color: rgba(128, 128, 128, 0.38);
}

button.svmonitor-btn:disabled {
    opacity: 0.40;
}

button.svmonitor-btn-primary {
    background-color: rgba(53, 132, 228, 0.25);
    border-color: rgba(53, 132, 228, 0.48);
    color: #78aeed;
}

window.svmonitor-light button.svmonitor-btn-primary {
    color: #1c71d8;
}

button.svmonitor-btn-primary:hover {
    background-color: rgba(53, 132, 228, 0.38);
    border-color: rgba(53, 132, 228, 0.65);
}

button.svmonitor-btn-danger {
    background-color: rgba(224, 27, 36, 0.22);
    border-color: rgba(224, 27, 36, 0.45);
    color: #ff7b7b;
}

window.svmonitor-light button.svmonitor-btn-danger {
    color: #c01c28;
}

button.svmonitor-btn-danger:hover {
    background-color: rgba(224, 27, 36, 0.36);
    border-color: rgba(224, 27, 36, 0.60);
}

button.svmonitor-btn-danger-confirm {
    background-color: #e01b24;
    border-color: #c01c28;
    color: #ffffff;
    font-weight: 700;
}

button.svmonitor-btn-danger-confirm:hover {
    background-color: #c01c28;
}

/* Manage Drawer */
.svmonitor-manage-drawer {
    margin-top: 6px;
    padding: 8px;
    border-radius: 6px;
    background-color: rgba(0, 0, 0, 0.16);
}

window.svmonitor-light .svmonitor-manage-drawer {
    background-color: rgba(0, 0, 0, 0.05);
}

/* Footer */
.svmonitor-footer {
    padding: 10px 16px 12px 16px;
    border-top: 1px solid rgba(128, 128, 128, 0.20);
}

.svmonitor-footer-feedback {
    font-size: 11.5px;
    opacity: 0.75;
}

.svmonitor-footer-feedback-error {
    color: #e01b24;
    font-weight: 600;
    opacity: 1.0;
}
"#;

#[derive(Clone, Copy)]
struct BadgeStyle {
    label: &'static str,
    badge_class: &'static str,
    dot_class: &'static str,
}

fn overall_badge(overall: Overall, enabled: bool) -> BadgeStyle {
    if !enabled {
        return BadgeStyle {
            label: "Paused",
            badge_class: "svmonitor-badge-disabled",
            dot_class: "svmonitor-dot-disabled",
        };
    }
    match overall {
        Overall::Online => BadgeStyle {
            label: "Online",
            badge_class: "svmonitor-badge-online",
            dot_class: "svmonitor-dot-online",
        },
        Overall::Warning => BadgeStyle {
            label: "Warning",
            badge_class: "svmonitor-badge-warning",
            dot_class: "svmonitor-dot-warning",
        },
        Overall::Down => BadgeStyle {
            label: "Down",
            badge_class: "svmonitor-badge-down",
            dot_class: "svmonitor-dot-down",
        },
        Overall::Attention => BadgeStyle {
            label: "Attention",
            badge_class: "svmonitor-badge-attention",
            dot_class: "svmonitor-dot-attention",
        },
        Overall::LocalIssue => BadgeStyle {
            label: "Local Issue",
            badge_class: "svmonitor-badge-local",
            dot_class: "svmonitor-dot-local",
        },
        Overall::Disabled => BadgeStyle {
            label: "Paused",
            badge_class: "svmonitor-badge-disabled",
            dot_class: "svmonitor-dot-disabled",
        },
        Overall::Unknown => BadgeStyle {
            label: "Checking",
            badge_class: "svmonitor-badge-unknown",
            dot_class: "svmonitor-dot-unknown",
        },
    }
}

fn overall_severity(overall: Overall) -> u8 {
    match overall {
        Overall::Disabled => 0,
        Overall::Unknown | Overall::Online => 1,
        Overall::LocalIssue => 2,
        Overall::Warning => 3,
        Overall::Attention => 4,
        Overall::Down => 5,
    }
}

fn summary_badge(snap: Option<&Snapshot>, daemon_alive: bool) -> (String, &'static str) {
    let Some(snap) = snap else {
        return (
            if daemon_alive { "No data" } else { "Offline" }.into(),
            "svmonitor-badge-down",
        );
    };
    if !daemon_alive {
        return ("Offline".into(), "svmonitor-badge-down");
    }

    let enabled: Vec<&ServerView> = snap.servers.iter().filter(|s| s.enabled).collect();
    if enabled.is_empty() {
        return ("All paused".into(), "svmonitor-badge-disabled");
    }

    let online_count = enabled
        .iter()
        .filter(|s| matches!(s.overall, Overall::Online | Overall::Warning))
        .count();

    let mut worst = Overall::Online;
    let mut max_sev = 0u8;
    for s in &enabled {
        let sev = overall_severity(s.overall);
        if sev > max_sev {
            max_sev = sev;
            worst = s.overall;
        }
    }

    let badge = overall_badge(worst, true);
    let text = if online_count == enabled.len() {
        format!("{online_count}/{} online", enabled.len())
    } else {
        let issues = enabled.len() - online_count;
        format!(
            "{online_count}/{} online ({issues} issue{})",
            enabled.len(),
            if issues > 1 { "s" } else { "" }
        )
    };
    (text, badge.badge_class)
}

fn fmt_bytes_short(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".into();
    }
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let kib = bytes as f64 / 1024.0;
    if kib < 1024.0 {
        return if kib >= 100.0 {
            format!("{kib:.0} KB")
        } else {
            format!("{kib:.1} KB")
        };
    }
    let mib = kib / 1024.0;
    if mib < 1024.0 {
        return if mib >= 100.0 {
            format!("{mib:.0} MB")
        } else {
            format!("{mib:.1} MB")
        };
    }
    let gib = mib / 1024.0;
    format!("{gib:.1} GB")
}

fn fmt_bps(bps: u64) -> String {
    if bps == 0 {
        "0 B/s".into()
    } else {
        format!("{}/s", fmt_bytes_short(bps))
    }
}

fn fmt_net_line(net: Option<&NetRate>) -> String {
    let Some(n) = net else {
        return "Net: —".into();
    };
    if n.rx_bps == 0 && n.tx_bps == 0 && n.iface.is_empty() {
        return "Net: —".into();
    }
    let prefix = if n.iface.is_empty() {
        String::new()
    } else {
        format!("{}: ", n.iface)
    };
    let tag = if n.sampled { "sample" } else { "avg" };
    format!(
        "{prefix}↓ {}  ↑ {} ({tag})",
        fmt_bps(n.rx_bps),
        fmt_bps(n.tx_bps)
    )
}

fn fmt_age_gnome(epoch_secs: Option<i64>, now_secs: i64) -> String {
    let Some(ts) = epoch_secs.filter(|&t| t > 0) else {
        return "never".into();
    };
    let diff = (now_secs - ts).max(0);
    if diff < 5 {
        "< 5s ago".into()
    } else if diff < 60 {
        format!("{diff}s ago")
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}

fn fmt_uptime_gnome(secs: u64) -> String {
    if secs == 0 {
        return "—".into();
    }
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

fn cpu_pct(metrics: Option<&Metrics>) -> (f64, String) {
    match metrics.and_then(|m| m.cpu_pct).filter(|p| p.is_finite()) {
        Some(p) => {
            let clamped = p.clamp(0.0, 100.0).round() as u32;
            (clamped as f64 / 100.0, format!("{clamped}%"))
        }
        None => (0.0, "—".into()),
    }
}

fn ram_pct(metrics: Option<&Metrics>) -> (f64, String) {
    match metrics.filter(|m| m.mem_total_kib > 0) {
        Some(m) => {
            let pct = m.mem_pct().clamp(0.0, 100.0).round() as u32;
            (pct as f64 / 100.0, format!("{pct}%"))
        }
        None => (0.0, "—".into()),
    }
}

fn ssh_status_text(ssh: &SshState) -> String {
    match ssh {
        SshState::Available => "available".into(),
        SshState::Unknown => "unknown".into(),
        SshState::Unavailable(kind) => format!("unavailable ({})", kind.label()),
    }
}

fn tailscale_status_text(ts: TsState) -> Option<&'static str> {
    match ts {
        TsState::NotApplicable => None,
        _ => Some(ts.label()),
    }
}

fn make_label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn make_progress(frac: f64) -> gtk::ProgressBar {
    let pct = (frac * 100.0).clamp(0.0, 100.0);
    let p = gtk::ProgressBar::new();
    p.set_fraction(frac.clamp(0.0, 1.0));
    p.add_css_class("svmonitor-progress");
    if pct >= 90.0 {
        p.add_css_class("svmonitor-progress-critical");
    } else if pct >= 75.0 {
        p.add_css_class("svmonitor-progress-warning");
    }
    p
}

fn make_button(text: &str, classes: &[&str], tip: &str, on_click: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    for c in classes {
        b.add_css_class(c);
    }
    b.set_tooltip_text(Some(tip));
    b.connect_clicked(move |_| on_click());
    b
}

fn detail_line(key: &str, value: &str) -> gtk::Box {
    let r = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let k = make_label(key, &["svmonitor-detail-label"]);
    k.set_valign(gtk::Align::Start);
    let v = make_label(value, &["svmonitor-detail-value"]);
    v.set_wrap(true);
    v.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    v.set_hexpand(true);
    r.append(&k);
    r.append(&v);
    r
}

fn disk_section(d: &DiskUsage) -> gtk::Box {
    let pct = d.pct().clamp(0.0, 100.0).round() as u32;
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 3);
    box_.set_margin_top(2);

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let title = make_label(&format!("Disk {}", d.mount), &["svmonitor-col-header"]);
    title.set_hexpand(true);
    let val = make_label(&format!("{pct}%"), &["svmonitor-col-value"]);
    val.set_xalign(1.0);
    head.append(&title);
    head.append(&val);
    box_.append(&head);

    let used_gib = d.used_kib as f64 / 1_048_576.0;
    let total_gib = d.total_kib as f64 / 1_048_576.0;
    box_.append(&make_label(
        &format!("{used_gib:.1} GiB / {total_gib:.1} GiB"),
        &["svmonitor-col-sub"],
    ));
    box_.append(&make_progress(pct as f64 / 100.0));
    box_
}

fn open_ssh_for(paths: &Paths, name: &str) -> Result<(), String> {
    let cfg = config::load(&paths.config).map_err(|e| e.to_string())?;
    let server = cfg
        .servers
        .iter()
        .find(|s| s.name == name)
        .cloned()
        .ok_or_else(|| "Server no longer configured".to_string())?;
    launcher::open_ssh(&cfg.general.terminal, &cfg.general.ssh_binary, &server)
        .map_err(|e| e.to_string())
}

fn open_settings(paths: &Paths) -> Result<(), String> {
    if !paths.config.exists() {
        config::save(&paths.config, &config::Config::default()).map_err(|e| e.to_string())?;
    }
    launcher::open_path(&paths.config).map_err(|e| e.to_string())
}

/// On Hyprland, register a lightweight runtime window rule before presenting
/// so the dashboard floats cleanly right under the top bar on the top-right edge.
fn apply_hyprland_window_rule(app_id: &str) {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let escaped = app_id.replace('.', "\\\\.");
    let lua = format!(
        "hl.window_rule({{ match = {{ class = \"^{escaped}$\" }}, float = true, pin = true, persistent_size = false, opacity = \"1.0 override\", min_size = {{ 440, 100 }}, max_size = {{ 440, 700 }}, move = {{ \"monitor_w-window_w-12\", \"44\" }}, rounding = 14 }})"
    );
    let _ = std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn detect_prefer_dark() -> bool {
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        && let Ok(value) = bus.call_sync(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "Read",
            Some(&("org.freedesktop.appearance", "color-scheme").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            500,
            gio::Cancellable::NONE,
        )
        && let Some(scheme) = value
            .child_value(0)
            .as_variant()
            .and_then(|v| v.get::<u32>())
    {
        return scheme != 2;
    }
    true
}

struct UiState {
    paths: Paths,
    window: glib::WeakRef<gtk::ApplicationWindow>,
    summary_badge: gtk::Label,
    banner: gtk::Label,
    cards_box: gtk::Box,
    scroll: gtk::ScrolledWindow,
    feedback_label: gtk::Label,
    refresh_all_btn: gtk::Button,
    expanded_server: Option<String>,
    managed_server: Option<String>,
    confirming_remove: Option<String>,
    confirm_gen: u64,
    feedback_gen: u64,
    snapshot: Option<Snapshot>,
    daemon_alive: bool,
    age_labels: Vec<(Option<i64>, gtk::Label)>,
}

impl UiState {
    fn set_feedback(ui: &Rc<RefCell<Self>>, text: &str, is_error: bool) {
        let next_gen = {
            let mut s = ui.borrow_mut();
            s.feedback_gen = s.feedback_gen.wrapping_add(1);
            s.feedback_label.set_text(text);
            if is_error {
                s.feedback_label
                    .add_css_class("svmonitor-footer-feedback-error");
            } else {
                s.feedback_label
                    .remove_css_class("svmonitor-footer-feedback-error");
            }
            s.feedback_gen
        };
        let ui_weak = Rc::downgrade(ui);
        glib::timeout_add_local_once(Duration::from_secs(4), move || {
            if let Some(ui) = ui_weak.upgrade() {
                let s = ui.borrow();
                if s.feedback_gen == next_gen {
                    s.feedback_label.set_text("");
                    s.feedback_label
                        .remove_css_class("svmonitor-footer-feedback-error");
                }
            }
        });
    }

    fn send_cmd(ui: &Rc<RefCell<Self>>, cmd: UiCommand, pending_msg: &str) {
        let paths = ui.borrow().paths.clone();
        match ipc::send(&paths, &cmd) {
            Ok(()) => {
                Self::set_feedback(ui, pending_msg, false);
                let ui_weak = Rc::downgrade(ui);
                glib::timeout_add_local_once(Duration::from_millis(350), move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        Self::refresh(&ui, true);
                    }
                });
            }
            Err(e) => Self::set_feedback(ui, &e.to_string(), true),
        }
    }

    fn refresh(ui: &Rc<RefCell<Self>>, force: bool) {
        let paths = ui.borrow().paths.clone();
        let daemon_alive = ipc::running_pid(&paths).is_some();
        let snap = std::fs::read(paths.snapshot())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Snapshot>(&bytes).ok());
        let now = util::now_unix();

        let data_changed = {
            let s = ui.borrow();
            force
                || s.daemon_alive != daemon_alive
                || s.snapshot.as_ref().map(|x| &x.servers) != snap.as_ref().map(|x| &x.servers)
                || s.snapshot.as_ref().map(|x| x.muted) != snap.as_ref().map(|x| x.muted)
                || s.snapshot.as_ref().map(|x| x.local_net_ok)
                    != snap.as_ref().map(|x| x.local_net_ok)
        };

        if !data_changed {
            // Update relative "Checked: Xs ago" labels in place without tearing down cards.
            let s = ui.borrow();
            for (ts, lbl) in &s.age_labels {
                lbl.set_text(&format!("Checked: {}", fmt_age_gnome(*ts, now)));
            }
            return;
        }

        {
            let mut s = ui.borrow_mut();
            s.daemon_alive = daemon_alive;
            s.snapshot = snap;
        }
        Self::render(ui);
    }

    fn render(ui: &Rc<RefCell<Self>>) {
        let (
            snap,
            daemon_alive,
            expanded,
            managed,
            confirming,
            scroll_pos,
            summary_badge_lbl,
            banner_lbl,
            cards_box,
            refresh_all_btn,
            scroll,
        ) = {
            let s = ui.borrow();
            (
                s.snapshot.clone(),
                s.daemon_alive,
                s.expanded_server.clone(),
                s.managed_server.clone(),
                s.confirming_remove.clone(),
                s.scroll.vadjustment().value(),
                s.summary_badge.clone(),
                s.banner.clone(),
                s.cards_box.clone(),
                s.refresh_all_btn.clone(),
                s.scroll.clone(),
            )
        };

        // Update header summary pill
        let (summary_text, summary_class) = summary_badge(snap.as_ref(), daemon_alive);
        summary_badge_lbl.set_text(&summary_text);
        for cls in [
            "svmonitor-badge-online",
            "svmonitor-badge-warning",
            "svmonitor-badge-down",
            "svmonitor-badge-attention",
            "svmonitor-badge-local",
            "svmonitor-badge-disabled",
            "svmonitor-badge-unknown",
        ] {
            summary_badge_lbl.remove_css_class(cls);
        }
        summary_badge_lbl.add_css_class(summary_class);

        // Update optional status banner
        let mut notes = Vec::new();
        if !daemon_alive {
            notes.push("Daemon offline — showing last saved state");
        }
        if let Some(ref s) = snap {
            if s.muted {
                notes.push("Notifications muted");
            }
            if !s.local_net_ok {
                notes.push("No local network route — alerts paused");
            }
            if daemon_alive && !s.command_capable {
                notes.push("Restart SVMonitor daemon to enable actions");
            }
        }
        if notes.is_empty() {
            banner_lbl.set_visible(false);
        } else {
            banner_lbl.set_text(&notes.join(" · "));
            banner_lbl.set_visible(true);
        }

        let can_cmd = daemon_alive && snap.as_ref().is_some_and(|s| s.command_capable);
        refresh_all_btn.set_sensitive(can_cmd);

        // Rebuild cards
        while let Some(child) = cards_box.first_child() {
            cards_box.remove(&child);
        }
        let mut new_age_labels: Vec<(Option<i64>, gtk::Label)> = Vec::new();

        let servers = snap.as_ref().map(|s| s.servers.as_slice()).unwrap_or(&[]);
        if servers.is_empty() {
            let msg = if daemon_alive {
                "No servers configured"
            } else {
                "Daemon offline"
            };
            let empty = make_label(msg, &["svmonitor-age-row"]);
            empty.set_halign(gtk::Align::Center);
            empty.set_margin_top(20);
            empty.set_margin_bottom(20);
            cards_box.append(&empty);
            ui.borrow_mut().age_labels = new_age_labels;
            return;
        }

        let now = util::now_unix();
        for server in servers {
            let (card, age_lbl) = build_server_card(
                ui,
                server,
                daemon_alive,
                can_cmd,
                now,
                expanded.as_deref() == Some(server.name.as_str()),
                managed.as_deref() == Some(server.name.as_str()),
                confirming.as_deref() == Some(server.name.as_str()),
            );
            new_age_labels.push((server.last_check, age_lbl));
            cards_box.append(&card);
        }
        ui.borrow_mut().age_labels = new_age_labels;

        let win_weak = ui.borrow().window.clone();
        let cards_for_measure = cards_box.clone();
        let scroll_for_measure = scroll.clone();
        let adj = scroll.vadjustment();
        glib::idle_add_local_once(move || {
            let (_, nat_h, _, _) =
                cards_for_measure.measure(gtk::Orientation::Vertical, 440);
            let target_h = nat_h.clamp(80, 560);
            scroll_for_measure.set_min_content_height(target_h);
            adj.set_value(scroll_pos.min((adj.upper() - adj.page_size()).max(0.0)));
            if let Some(w) = win_weak.upgrade() {
                w.set_default_size(440, 1);
                w.queue_resize();
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn build_server_card(
    ui: &Rc<RefCell<UiState>>,
    server: &ServerView,
    daemon_alive: bool,
    can_cmd: bool,
    now: i64,
    is_expanded: bool,
    is_managed: bool,
    is_confirming: bool,
) -> (gtk::Box, gtk::Label) {
    let badge = overall_badge(server.overall, server.enabled);

    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("svmonitor-card");
    if is_expanded {
        card.add_css_class("svmonitor-card-expanded");
    }
    if !server.enabled {
        card.add_css_class("svmonitor-card-disabled");
    }

    // Clickable summary area (accordion toggle)
    let summary = gtk::Box::new(gtk::Orientation::Vertical, 4);
    summary.set_cursor_from_name(Some("pointer"));

    // Row 1: Status dot + name + optional (target) + status pill badge
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("svmonitor-status-dot");
    dot.add_css_class(badge.dot_class);
    dot.set_valign(gtk::Align::Center);
    dot.set_size_request(10, 10);
    title_row.append(&dot);

    let name_lbl = make_label(&server.name, &["svmonitor-card-name"]);
    name_lbl.set_valign(gtk::Align::Center);
    title_row.append(&name_lbl);

    if server.target != server.name {
        let target_lbl = make_label(&format!("({})", server.target), &["svmonitor-card-target"]);
        target_lbl.set_valign(gtk::Align::Center);
        target_lbl.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title_row.append(&target_lbl);
    }

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    title_row.append(&spacer);

    let status_pill = make_label(badge.label, &["svmonitor-badge", badge.badge_class]);
    status_pill.set_valign(gtk::Align::Center);
    title_row.append(&status_pill);
    summary.append(&title_row);

    // Row 2: CPU & RAM equal two columns
    let cols = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    cols.set_homogeneous(true);
    cols.set_margin_top(4);

    let (cpu_frac, cpu_txt) = cpu_pct(server.metrics.as_ref());
    let cpu_col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let cpu_head = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let cpu_k = make_label("CPU", &["svmonitor-col-header"]);
    cpu_k.set_hexpand(true);
    let cpu_v = make_label(&cpu_txt, &["svmonitor-col-value"]);
    cpu_v.set_xalign(1.0);
    cpu_head.append(&cpu_k);
    cpu_head.append(&cpu_v);
    cpu_col.append(&cpu_head);
    cpu_col.append(&make_progress(cpu_frac));

    let (ram_frac, ram_txt) = ram_pct(server.metrics.as_ref());
    let ram_col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let ram_head = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let ram_k = make_label("RAM", &["svmonitor-col-header"]);
    ram_k.set_hexpand(true);
    let ram_v = make_label(&ram_txt, &["svmonitor-col-value"]);
    ram_v.set_xalign(1.0);
    ram_head.append(&ram_k);
    ram_head.append(&ram_v);
    ram_col.append(&ram_head);
    ram_col.append(&make_progress(ram_frac));

    cols.append(&cpu_col);
    cols.append(&ram_col);
    summary.append(&cols);

    // Row 3: Network throughput or stale indicator
    let fresh = daemon_alive && server.enabled && server.ssh == SshState::Available;
    let net_text = if fresh {
        fmt_net_line(server.metrics.as_ref().and_then(|m| m.net.as_ref()))
    } else {
        "Last known values — stale".into()
    };
    let net_lbl = make_label(&net_text, &["svmonitor-net-row"]);
    net_lbl.set_margin_top(2);
    summary.append(&net_lbl);

    // Row 4: Checked age
    let age_lbl = make_label(
        &format!("Checked: {}", fmt_age_gnome(server.last_check, now)),
        &["svmonitor-age-row"],
    );
    summary.append(&age_lbl);

    // Concise issue reason when down / needs attention
    if matches!(server.overall, Overall::Down | Overall::Attention) && !server.detail.is_empty() {
        let issue = make_label(&server.detail, &["svmonitor-issue-detail"]);
        issue.set_wrap(true);
        issue.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        summary.append(&issue);
    }

    // Active alerts
    if !server.active_alerts.is_empty() {
        let alert_lbl = make_label(
            &format!("Alert: {}", server.active_alerts.join(", ")),
            &["svmonitor-alert-text"],
        );
        alert_lbl.set_wrap(true);
        summary.append(&alert_lbl);
    }

    let gesture = gtk::GestureClick::new();
    let ui_click = Rc::clone(ui);
    let srv_name = server.name.clone();
    gesture.connect_released(move |_, _, _, _| {
        {
            let mut s = ui_click.borrow_mut();
            if s.expanded_server.as_deref() == Some(srv_name.as_str()) {
                s.expanded_server = None;
            } else {
                s.expanded_server = Some(srv_name.clone());
            }
            s.managed_server = None;
            s.confirming_remove = None;
        }
        UiState::render(&ui_click);
    });
    summary.add_controller(gesture);
    card.append(&summary);

    // Row 5: Expanded Detail Section
    if is_expanded {
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 5);
        detail.add_css_class("svmonitor-detail-box");

        detail.append(&detail_line("SSH:", &ssh_status_text(&server.ssh)));
        if let Some(ts) = tailscale_status_text(server.tailscale) {
            detail.append(&detail_line("Tailscale:", ts));
        }

        if let Some(ref m) = server.metrics {
            if m.os.is_some() || m.kernel.is_some() {
                let sys = match (&m.os, &m.kernel) {
                    (Some(os), Some(k)) => format!("{os} ({k})"),
                    (Some(os), None) => os.clone(),
                    (None, Some(k)) => format!("({k})"),
                    (None, None) => String::new(),
                };
                detail.append(&detail_line("System:", &sys));
            }
            if m.uptime_secs > 0 {
                detail.append(&detail_line("Uptime:", &fmt_uptime_gnome(m.uptime_secs)));
            }
            if let Some(worst_disk) = m.worst_disk() {
                detail.append(&disk_section(worst_disk));
            }
        }

        // Action Buttons Row: SSH, Check, Pause/Resume, Manage
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_margin_top(6);

        let ui_ssh = Rc::clone(ui);
        let n_ssh = server.name.clone();
        let ssh_btn = make_button(
            "SSH",
            &["svmonitor-btn", "svmonitor-btn-primary"],
            "Open SSH in terminal",
            move || {
                let (paths, win) = {
                    let s = ui_ssh.borrow();
                    (s.paths.clone(), s.window.upgrade())
                };
                match open_ssh_for(&paths, &n_ssh) {
                    Ok(()) => {
                        if let Some(w) = win {
                            w.close();
                        }
                    }
                    Err(e) => UiState::set_feedback(&ui_ssh, &e, true),
                }
            },
        );
        actions.append(&ssh_btn);

        let ui_chk = Rc::clone(ui);
        let n_chk = server.name.clone();
        let check_btn = make_button("Check", &["svmonitor-btn"], "Check this server now", move || {
            UiState::send_cmd(
                &ui_chk,
                UiCommand::CheckNow {
                    server: Some(n_chk.clone()),
                },
                &format!("Checking {n_chk}…"),
            );
        });
        check_btn.set_sensitive(can_cmd);
        actions.append(&check_btn);

        let is_paused = !server.enabled;
        let ui_tgl = Rc::clone(ui);
        let n_tgl = server.name.clone();
        let pause_btn = make_button(
            if is_paused { "Resume" } else { "Pause" },
            &["svmonitor-btn"],
            "Toggle monitoring for this server",
            move || {
                UiState::send_cmd(
                    &ui_tgl,
                    UiCommand::SetEnabled {
                        server: n_tgl.clone(),
                        enabled: is_paused,
                    },
                    if is_paused { "Resumed" } else { "Paused" },
                );
            },
        );
        pause_btn.set_sensitive(can_cmd);
        actions.append(&pause_btn);

        let ui_mng = Rc::clone(ui);
        let n_mng = server.name.clone();
        let manage_btn = make_button(
            if is_managed { "Hide Manage" } else { "Manage" },
            &["svmonitor-btn"],
            "Show server management actions",
            move || {
                {
                    let mut s = ui_mng.borrow_mut();
                    if s.managed_server.as_deref() == Some(n_mng.as_str()) {
                        s.managed_server = None;
                    } else {
                        s.managed_server = Some(n_mng.clone());
                    }
                    s.confirming_remove = None;
                }
                UiState::render(&ui_mng);
            },
        );
        actions.append(&manage_btn);

        detail.append(&actions);

        // Manage Drawer
        if is_managed {
            let drawer = gtk::Box::new(gtk::Orientation::Vertical, 6);
            drawer.add_css_class("svmonitor-manage-drawer");

            let ui_rm = Rc::clone(ui);
            let n_rm = server.name.clone();
            let rm_classes: &[&str] = if is_confirming {
                &[
                    "svmonitor-btn",
                    "svmonitor-btn-danger",
                    "svmonitor-btn-danger-confirm",
                ]
            } else {
                &["svmonitor-btn", "svmonitor-btn-danger"]
            };
            let rm_btn = make_button(
                if is_confirming {
                    "Click again to confirm remove"
                } else {
                    "Remove Server"
                },
                rm_classes,
                "Remove from monitoring (SSH config is never changed)",
                move || {
                    let confirmed = {
                        let s = ui_rm.borrow();
                        s.confirming_remove.as_deref() == Some(n_rm.as_str())
                    };
                    if confirmed {
                        {
                            let mut s = ui_rm.borrow_mut();
                            s.confirming_remove = None;
                            s.managed_server = None;
                        }
                        UiState::send_cmd(
                            &ui_rm,
                            UiCommand::Remove {
                                server: n_rm.clone(),
                            },
                            &format!("Removed {n_rm}"),
                        );
                    } else {
                        let token = {
                            let mut s = ui_rm.borrow_mut();
                            s.confirming_remove = Some(n_rm.clone());
                            s.confirm_gen = s.confirm_gen.wrapping_add(1);
                            s.confirm_gen
                        };
                        UiState::render(&ui_rm);
                        let ui_reset = Rc::downgrade(&ui_rm);
                        glib::timeout_add_local_once(Duration::from_secs(5), move || {
                            if let Some(ui) = ui_reset.upgrade() {
                                let should_reset = {
                                    let mut s = ui.borrow_mut();
                                    if s.confirm_gen == token && s.confirming_remove.is_some() {
                                        s.confirming_remove = None;
                                        true
                                    } else {
                                        false
                                    }
                                };
                                if should_reset {
                                    UiState::render(&ui);
                                }
                            }
                        });
                    }
                },
            );
            rm_btn.set_sensitive(can_cmd);
            drawer.append(&rm_btn);
            detail.append(&drawer);
        }

        card.append(&detail);
    }

    (card, age_lbl)
}

fn build(app: &gtk::Application, paths: Paths, app_id: &str, initial_expand: Option<String>) {
    // Toggle behavior: invoking the popup while open closes it cleanly (like GNOME panel button).
    if let Some(w) = app.active_window() {
        w.close();
        return;
    }

    let prefer_dark = detect_prefer_dark();

    let provider = gtk::CssProvider::new();
    provider.load_from_data(CSS);
    gtk::style_context_add_provider_for_display(
        &gtk::gdk::Display::default().expect("GTK display"),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    apply_hyprland_window_rule(app_id);

    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title("SVMonitor")
        .default_width(440)
        .resizable(false)
        .decorated(false)
        .build();
    win.add_css_class("svmonitor-window");
    win.add_css_class(if prefer_dark {
        "svmonitor-dark"
    } else {
        "svmonitor-light"
    });

    let shell = gtk::Box::new(gtk::Orientation::Vertical, 0);
    shell.add_css_class("svmonitor-shell");
    shell.set_size_request(440, -1);

    // 1. Header
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.add_css_class("svmonitor-header");
    let title = make_label("SVMonitor", &["svmonitor-header-title"]);
    title.set_hexpand(true);
    title.set_valign(gtk::Align::Center);
    let summary_badge_lbl = make_label("Connecting…", &["svmonitor-badge", "svmonitor-badge-unknown"]);
    summary_badge_lbl.set_valign(gtk::Align::Center);
    header.append(&title);
    header.append(&summary_badge_lbl);
    shell.append(&header);

    // Optional status banner
    let banner = make_label("", &["svmonitor-banner"]);
    banner.set_wrap(true);
    banner.set_visible(false);
    shell.append(&banner);

    // 2. Scrollable cards list
    let cards_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    cards_box.add_css_class("svmonitor-cards-container");
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_width(false)
        .min_content_width(440)
        .max_content_width(440)
        .propagate_natural_height(true)
        .max_content_height(560)
        .child(&cards_box)
        .build();
    shell.append(&scroll);

    // 3. Footer
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.add_css_class("svmonitor-footer");
    let feedback_label = make_label("", &["svmonitor-footer-feedback"]);
    feedback_label.set_hexpand(true);
    feedback_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    feedback_label.set_valign(gtk::Align::Center);

    let settings_btn = gtk::Button::with_label("Settings");
    settings_btn.add_css_class("svmonitor-btn");
    settings_btn.set_tooltip_text(Some("Open SVMonitor configuration"));

    let refresh_all_btn = gtk::Button::with_label("Refresh All");
    refresh_all_btn.add_css_class("svmonitor-btn");
    refresh_all_btn.add_css_class("svmonitor-btn-primary");
    refresh_all_btn.set_tooltip_text(Some("Check all enabled servers now"));

    footer.append(&feedback_label);
    footer.append(&settings_btn);
    footer.append(&refresh_all_btn);
    shell.append(&footer);

    let ui = Rc::new(RefCell::new(UiState {
        paths,
        window: win.downgrade(),
        summary_badge: summary_badge_lbl,
        banner,
        cards_box,
        scroll,
        feedback_label,
        refresh_all_btn: refresh_all_btn.clone(),
        expanded_server: initial_expand,
        managed_server: None,
        confirming_remove: None,
        confirm_gen: 0,
        feedback_gen: 0,
        snapshot: None,
        daemon_alive: false,
        age_labels: Vec::new(),
    }));

    let ui_settings = Rc::clone(&ui);
    settings_btn.connect_clicked(move |_| {
        let (paths, win) = {
            let s = ui_settings.borrow();
            (s.paths.clone(), s.window.upgrade())
        };
        match open_settings(&paths) {
            Ok(()) => {
                if let Some(w) = win {
                    w.close();
                }
            }
            Err(e) => UiState::set_feedback(&ui_settings, &e, true),
        }
    });

    let ui_refresh = Rc::clone(&ui);
    refresh_all_btn.connect_clicked(move |_| {
        UiState::send_cmd(
            &ui_refresh,
            UiCommand::CheckNow { server: None },
            "Refreshing all…",
        );
    });

    UiState::refresh(&ui, true);

    // Periodic refresh (cached snapshot + live relative timestamps)
    let weak = win.downgrade();
    let ui_timer = Rc::clone(&ui);
    glib::timeout_add_local(Duration::from_secs(2), move || {
        if weak.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        UiState::refresh(&ui_timer, false);
        glib::ControlFlow::Continue
    });

    // Escape closes immediately
    let keys = gtk::EventControllerKey::new();
    let w_esc = win.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            if let Some(w) = w_esc.upgrade() {
                w.close();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    win.add_controller(keys);

    // Track whether the pointer is inside the popup so moving the mouse down from
    // the top bar (e.g. Noctalia tray tooltip dismissal on Niri) never closes it.
    let pointer_inside = Rc::new(Cell::new(false));
    let pointer_ever_entered = Rc::new(Cell::new(false));
    let close_gen = Rc::new(Cell::new(0u64));

    let motion = gtk::EventControllerMotion::new();
    {
        let inside = Rc::clone(&pointer_inside);
        let ever = Rc::clone(&pointer_ever_entered);
        let gen_ref = Rc::clone(&close_gen);
        motion.connect_enter(move |_, _, _| {
            inside.set(true);
            ever.set(true);
            gen_ref.set(gen_ref.get().wrapping_add(1));
        });
    }
    {
        let inside = Rc::clone(&pointer_inside);
        motion.connect_leave(move |_| {
            inside.set(false);
        });
    }
    win.add_controller(motion);

    // Clicking outside (focus loss) closes like a native panel popover,
    // with pointer-aware debounce to ignore transient bar/tooltip focus bounces.
    let opened_at = Instant::now();
    let ever_active = Cell::new(false);
    win.connect_is_active_notify(move |w| {
        if w.is_active() {
            ever_active.set(true);
            close_gen.set(close_gen.get().wrapping_add(1));
        } else if ever_active.get() && opened_at.elapsed() >= Duration::from_millis(250) {
            let token = close_gen.get().wrapping_add(1);
            close_gen.set(token);
            let delay = if pointer_ever_entered.get() {
                Duration::from_millis(120)
            } else {
                Duration::from_millis(650)
            };
            let w_weak = w.downgrade();
            let inside = Rc::clone(&pointer_inside);
            let gen_ref = Rc::clone(&close_gen);
            glib::timeout_add_local_once(delay, move || {
                if gen_ref.get() != token || inside.get() {
                    return;
                }
                if let Some(win) = w_weak.upgrade()
                    && !win.is_active()
                {
                    win.close();
                }
            });
        }
    });

    win.set_child(Some(&shell));
    win.present();
}

fn main() -> glib::ExitCode {
    let mut paths = Paths::from_env();
    let mut initial_expand: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" => {
                let Some(p) = args.next() else {
                    eprintln!("--config requires a path");
                    return glib::ExitCode::FAILURE;
                };
                paths.config = p.into();
            }
            "--expand" => {
                let Some(name) = args.next() else {
                    eprintln!("--expand requires a server name");
                    return glib::ExitCode::FAILURE;
                };
                initial_expand = Some(name);
            }
            "--help" | "-h" => {
                println!(
                    "Usage: svmonitor-popup [--config PATH]\nShows cached monitoring state; opens no SSH connection until Check is requested."
                );
                return glib::ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("Unknown argument: {a}");
                return glib::ExitCode::FAILURE;
            }
        }
    }

    // Before GTK or any other threads exist. Cairo avoids allocating a GL renderer for static cards.
    if std::env::var_os("GSK_RENDERER").is_none() {
        unsafe {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
    }

    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    paths.runtime_dir.hash(&mut hash);
    paths.config.hash(&mut hash);
    let standard = Paths::from_env();
    let id = if paths.config == standard.config && paths.runtime_dir == standard.runtime_dir {
        "io.github.MinhCYB.SVMonitor.Popup".to_string()
    } else {
        format!("io.github.MinhCYB.SVMonitor.Popup.i{:x}", hash.finish())
    };

    let app = gtk::Application::builder()
        .application_id(&id)
        .flags(gio::ApplicationFlags::empty())
        .build();
    let app_id = id.clone();
    app.connect_activate(move |app| build(app, paths.clone(), &app_id, initial_expand.clone()));
    app.run_with_args::<&str>(&[])
}
