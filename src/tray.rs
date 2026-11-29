//! System tray icon with a menu, and the app icon drawn in code (pink square with a white key).

use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// RGBA pixels of the app icon (4x supersampled).
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let s = n / 34.0;
    let (cx, cy) = (n / 2.0, n / 2.0);
    let ring = (cx - 7.0 * s, cy);
    let half = 1.3 * s;
    let segs = [
        ((ring.0 + 6.0 * s, cy), (cx + 12.0 * s, cy)),
        ((cx + 8.0 * s, cy), (cx + 8.0 * s, cy + 5.0 * s)),
        ((cx + 12.0 * s, cy), (cx + 12.0 * s, cy + 6.0 * s)),
    ];
    let radius = n * 0.26;
    let inset = n * 0.03;

    let in_square = |x: f32, y: f32| {
        let (l, t, r, b) = (inset, inset, n - inset, n - inset);
        if x < l || x > r || y < t || y > b {
            return false;
        }
        let qx = (l + radius - x).max(x - (r - radius)).max(0.0);
        let qy = (t + radius - y).max(y - (b - radius)).max(0.0);
        qx * qx + qy * qy <= radius * radius
    };
    let in_key = |x: f32, y: f32| {
        let d = ((x - ring.0).powi(2) + (y - ring.1).powi(2)).sqrt();
        if (d - 6.0 * s).abs() <= half {
            return true;
        }
        segs.iter()
            .any(|&(a, b)| dist_to_segment((x, y), a, b) <= half)
    };

    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut sq, mut key) = (0u32, 0u32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = px as f32 + (sx as f32 + 0.5) / 4.0;
                    let y = py as f32 + (sy as f32 + 0.5) / 4.0;
                    if in_square(x, y) {
                        sq += 1;
                        if in_key(x, y) {
                            key += 1;
                        }
                    }
                }
            }
            let a = sq as f32 / 16.0;
            let k = if sq > 0 { key as f32 / sq as f32 } else { 0.0 };
            let mix = |pink: f32| (pink * (1.0 - k) + 255.0 * k) as u8;
            out.extend_from_slice(&[mix(242.0), mix(48.0), mix(88.0), (a * 255.0) as u8]);
        }
    }
    out
}

fn dist_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let (wx, wy) = (p.0 - a.0, p.1 - a.1);
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 {
        ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (a.0 + t * vx - p.0, a.1 + t * vy - p.1);
    (dx * dx + dy * dy).sqrt()
}

pub fn show_window(ctx: &egui::Context) {
    crate::win::show_main_window();
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
}

/// Keeps the tray icon alive.
pub struct Tray {
    _icon: TrayIcon,
}

pub fn create<F>(ctx: egui::Context, quit: Arc<AtomicBool>, lock_all: F) -> Option<Tray>
where
    F: Fn() + Send + Sync + 'static,
{
    let menu = Menu::new();
    let open = MenuItem::new("Open FidoClavio", true, None);
    let lock = MenuItem::new("Lock all drives", true, None);
    let exit = MenuItem::new("Exit", true, None);
    menu.append(&open).ok()?;
    menu.append(&lock).ok()?;
    menu.append(&PredefinedMenuItem::separator()).ok()?;
    menu.append(&exit).ok()?;

    let icon = tray_icon::Icon::from_rgba(icon_rgba(32), 32, 32).ok()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("FidoClavio")
        .with_icon(icon)
        .build()
        .ok()?;

    let (open_id, lock_id, exit_id) = (open.id().clone(), lock.id().clone(), exit.id().clone());
    let menu_ctx = ctx.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == open_id {
            show_window(&menu_ctx);
        } else if e.id == lock_id {
            lock_all();
        } else if e.id == exit_id {
            quit.store(true, Ordering::SeqCst);
            show_window(&menu_ctx);
        }
    }));

    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            ..
        } = e
        {
            show_window(&ctx);
        }
    }));

    Some(Tray { _icon: tray })
}
