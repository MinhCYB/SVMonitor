//! GNOME Adwaita `network-server-symbolic` system tray icon.
//!
//! Renders the exact Adwaita symbolic server-on-network silhouette at
//! 16x16, 22x22, 32x32, and 48x48 with 2x2 supersampled antialiasing
//! and OnceLock caching across all states.

use crate::model::Overall;
use ksni::Icon;
use std::sync::OnceLock;

pub const ICON_SIZES: [i32; 4] = [16, 22, 32, 48];

static CACHE: OnceLock<[Vec<Icon>; 7]> = OnceLock::new();

#[inline]
fn state_idx(overall: Overall) -> usize {
    match overall {
        Overall::Unknown => 0,
        Overall::Online => 1,
        Overall::Warning => 2,
        Overall::Down => 3,
        Overall::Attention => 4,
        Overall::LocalIssue => 5,
        Overall::Disabled => 6,
    }
}

/// Returns cached icon pixmaps at 16, 22, 32, and 48 px for the given overall status.
pub fn icons(overall: Overall) -> Vec<Icon> {
    CACHE.get_or_init(render_all)[state_idx(overall)].clone()
}

fn render_all() -> [Vec<Icon>; 7] {
    const STATES: [Overall; 7] = [
        Overall::Unknown,
        Overall::Online,
        Overall::Warning,
        Overall::Down,
        Overall::Attention,
        Overall::LocalIssue,
        Overall::Disabled,
    ];
    let mut all: [Vec<Icon>; 7] = Default::default();
    for (i, &state) in STATES.iter().enumerate() {
        all[i] = ICON_SIZES
            .iter()
            .map(|&sz| render_icon(state, sz))
            .collect();
    }
    all
}

fn render_icon(overall: Overall, sz: i32) -> Icon {
    let mut data = Vec::with_capacity((sz * sz * 4) as usize);
    for py in 0..sz {
        for px in 0..sz {
            let mut sa = 0.0f32;
            let mut sr = 0.0f32;
            let mut sg = 0.0f32;
            let mut sb = 0.0f32;
            for &sy in &[0.25f32, 0.75f32] {
                for &sx in &[0.25f32, 0.75f32] {
                    let (a, r, g, b) = sample(px as f32 + sx, py as f32 + sy, sz as f32, overall);
                    sa += a;
                    sr += a * r;
                    sg += a * g;
                    sb += a * b;
                }
            }
            let a = (sa * 0.25 * 255.0).round().clamp(0.0, 255.0) as u8;
            let (r, g, b) = if sa > 1e-4 {
                (
                    (sr / sa).round().clamp(0.0, 255.0) as u8,
                    (sg / sa).round().clamp(0.0, 255.0) as u8,
                    (sb / sa).round().clamp(0.0, 255.0) as u8,
                )
            } else {
                (0, 0, 0)
            };
            data.extend_from_slice(&[a, r, g, b]);
        }
    }
    Icon {
        width: sz,
        height: sz,
        data,
    }
}

/// Signed distance to a rounded box `[x0..x1] x [y0..y1]` with corner radius `r`.
#[inline]
fn sdf_rounded_box(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5 - r;
    let hy = (y1 - y0) * 0.5 - r;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - r
}

#[inline]
fn sdf_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r
}

#[inline]
fn sdf_capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let lsq = dx * dx + dy * dy;
    let t = if lsq > 1e-6 {
        (((px - ax) * dx + (py - ay) * dy) / lsq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (nx, ny) = (ax + t * dx, ay + t * dy);
    ((px - nx).powi(2) + (py - ny).powi(2)).sqrt() - r
}

/// Samples the GNOME Adwaita `network-server-symbolic` geometry in a 16x16 coordinate space.
fn sample(x: f32, y: f32, sz: f32, overall: Overall) -> (f32, f32, f32, f32) {
    // Map pixel coordinates to the 16x16 Adwaita viewBox with slight padding
    // so it matches the visual weight of Noctalia / GNOME top-bar symbolic icons.
    let pad = 0.5f32;
    let u = (x / sz) * (16.0 + 2.0 * pad) - pad;
    let v = (y / sz) * (16.0 + 2.0 * pad) - pad;

    // 1. Server chassis outline: outer [0..16] x [0..11] (r=4), inner cutout [2..14] x [2..9] (r=2)
    let outer_box = sdf_rounded_box(u, v, 0.0, 0.0, 16.0, 11.0, 4.0);
    let inner_box = sdf_rounded_box(u, v, 2.0, 2.0, 14.0, 9.0, 2.0);
    let chassis = outer_box.max(-inner_box);

    // 2. Vertical stem connecting chassis to the network node: x=8, y=10..12.6
    let stem = sdf_rounded_box(u, v, 7.0, 10.0, 9.0, 12.6, 0.0);

    // 3. Horizontal network bus bar: y=14, x=3..13, half-thickness 1.0 (rounded caps)
    let bus = sdf_capsule(u, v, 3.0, 14.0, 13.0, 14.0, 1.0);

    // 4. Center network node ring at (8, 14): outer r=2.0, hollow inner r=1.0
    let node_outer = sdf_circle(u, v, 8.0, 14.0, 2.0);
    let node_inner = sdf_circle(u, v, 8.0, 14.0, 1.0);
    let body = chassis.min(stem).min(bus).min(node_outer).max(-node_inner);

    // 5. Two circular LED dots inside the chassis at (5, 5) and (8, 5), r=1.05
    let led1 = sdf_circle(u, v, 5.0, 5.5, 1.05);
    let led2 = sdf_circle(u, v, 8.0, 5.5, 1.05);

    let (fg_a, fg_r, fg_g, fg_b) = match overall {
        Overall::Disabled => (0.55, 180.0, 180.0, 180.0),
        _ => (1.0, 238.0, 238.0, 236.0), // Adwaita symbolic light foreground (#eeeeec)
    };

    // Subtle status color on the LED dots for non-online states, pure GNOME symbolic for Online
    let led1_color = match overall {
        Overall::Online => (1.0, 238.0, 238.0, 236.0),
        Overall::Warning => (1.0, 245.0, 194.0, 17.0),    // #f5c211
        Overall::Attention => (1.0, 255.0, 120.0, 0.0),   // #ff7800
        Overall::Down => (1.0, 224.0, 27.0, 36.0),        // #e01b24
        Overall::LocalIssue => (1.0, 53.0, 132.0, 228.0), // #3584e4
        Overall::Unknown => (0.75, 154.0, 153.0, 150.0),  // #9a9996
        Overall::Disabled => (0.45, 154.0, 153.0, 150.0),
    };

    if led1 <= 0.0 {
        return led1_color;
    }
    if led2 <= 0.0 {
        return match overall {
            Overall::Down | Overall::Attention => led1_color,
            _ => (fg_a, fg_r, fg_g, fg_b),
        };
    }
    if body <= 0.0 {
        return (fg_a, fg_r, fg_g, fg_b);
    }

    (0.0, 0.0, 0.0, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Overall;

    const ALL_STATES: [Overall; 7] = [
        Overall::Unknown,
        Overall::Online,
        Overall::Warning,
        Overall::Down,
        Overall::Attention,
        Overall::LocalIssue,
        Overall::Disabled,
    ];

    #[test]
    fn test_all_states_render_all_sizes_with_transparency() {
        let mut pixmaps = Vec::new();
        for state in ALL_STATES {
            let state_icons = icons(state);
            assert_eq!(state_icons.len(), ICON_SIZES.len());
            pixmaps.push((state, state_icons[1].data.clone()));

            for icon in &state_icons {
                let mut has_trans = false;
                let mut has_opaque = false;
                for &[a, _, _, _] in icon.data.as_chunks::<4>().0 {
                    if a == 0 {
                        has_trans = true;
                    } else if a >= 120 {
                        has_opaque = true;
                    }
                }
                assert!(
                    has_trans && has_opaque,
                    "State {:?} invalid alpha coverage at {}px",
                    state,
                    icon.width
                );
            }
        }

        // Pairwise distinctness across all states at 22px
        for i in 0..pixmaps.len() {
            for j in (i + 1)..pixmaps.len() {
                assert_ne!(
                    pixmaps[i].1, pixmaps[j].1,
                    "{:?} vs {:?} identical at 22px",
                    pixmaps[i].0, pixmaps[j].0
                );
            }
        }
    }

    #[test]
    fn test_adwaita_network_server_geometry() {
        let icon = &icons(Overall::Online)[2]; // 32px
        // Center of the hollow interior of the chassis should be transparent
        let inside_offset = (11 * 32 + 22) * 4;
        assert_eq!(
            icon.data[inside_offset], 0,
            "Chassis interior should be hollow"
        );
        // Top chassis bar at (16, 2) should be solid bright symbolic foreground
        let top_bar_offset = (2 * 32 + 16) * 4;
        assert!(
            icon.data[top_bar_offset] > 200,
            "Top chassis bar should be opaque"
        );
    }
}
