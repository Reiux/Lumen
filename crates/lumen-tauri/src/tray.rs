//! System tray integration for Lumen desktop

use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::menu::{MenuBuilder, MenuItem, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Copy, Default)]
struct TrayUploadProgress {
    completed: usize,
    total: usize,
    speed_mbps: f64,
}

pub struct TrayController {
    tray: TrayIcon,
    status_item: MenuItem<tauri::Wry>,
    account_item: MenuItem<tauri::Wry>,
    toggle_pause_item: MenuItem<tauri::Wry>,
    toggle_watcher_item: MenuItem<tauri::Wry>,
    last_progress_update: Mutex<Option<Instant>>,
    progress_snapshot: Mutex<Option<TrayUploadProgress>>,
}

const PROGRESS_THROTTLE: Duration = Duration::from_millis(500);

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn format_tray_labels(
    is_uploading: bool,
    is_paused: bool,
    progress: Option<TrayUploadProgress>,
    watch_enabled: bool,
    active_watched_count: usize,
    selected_account: &str,
) -> (String, String, String, bool, String, String) {
    let status_text = if is_uploading {
        let (completed, total, speed_mbps) = progress
            .map(|p| (p.completed, p.total, p.speed_mbps))
            .unwrap_or((0, 0, 0.0));
        if is_paused {
            if total > 0 {
                format!("Status: Paused ({}/{})", completed, total)
            } else {
                "Status: Paused".to_string()
            }
        } else if total > 0 {
            if speed_mbps >= 0.05 {
                format!("Status: Uploading {}/{} • {:.1} MB/s", completed, total, speed_mbps)
            } else {
                format!("Status: Uploading {}/{}", completed, total)
            }
        } else {
            "Status: Starting backup...".to_string()
        }
    } else if watch_enabled && active_watched_count > 0 {
        let noun = if active_watched_count == 1 {
            "folder"
        } else {
            "folders"
        };
        format!("Status: Watcher active ({} {})", active_watched_count, noun)
    } else {
        "Status: Idle".to_string()
    };

    let trimmed_acct = selected_account.trim();
    let account_text = if trimmed_acct.is_empty() {
        "Account: Not signed in".to_string()
    } else {
        format!("Account: {}", trimmed_acct)
    };

    let pause_text = if is_paused {
        "Resume Backup".to_string()
    } else {
        "Pause Backup".to_string()
    };
    let pause_enabled = is_uploading;

    let watcher_text = if watch_enabled {
        "Folder Watcher: On".to_string()
    } else {
        "Folder Watcher: Off".to_string()
    };

    let tooltip = format!(
        "Lumen — {}",
        status_text.strip_prefix("Status: ").unwrap_or(&status_text)
    );

    (
        status_text,
        account_text,
        pause_text,
        pause_enabled,
        watcher_text,
        tooltip,
    )
}

impl TrayController {
    fn apply_refresh(&self, app: &AppHandle) {
        let Some(state) = app.try_state::<crate::commands::AppState>() else {
            return;
        };
        let is_uploading = state.is_uploading.load(Ordering::Relaxed);
        let is_paused = state.upload_pause.load(Ordering::Relaxed);
        let progress = *self
            .progress_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let cfg = state.config_manager.get_config();
        let active_watched = cfg
            .preferences
            .watched_folder_configs
            .iter()
            .filter(|c| c.enabled)
            .count();

        let (status_text, account_text, pause_text, pause_enabled, watcher_text, tooltip) =
            format_tray_labels(
                is_uploading,
                is_paused,
                progress,
                cfg.preferences.watch_folders_enabled,
                active_watched,
                &cfg.account.selected,
            );

        let _ = self.status_item.set_text(&status_text);
        let _ = self.account_item.set_text(&account_text);
        let _ = self.toggle_pause_item.set_text(&pause_text);
        let _ = self.toggle_pause_item.set_enabled(pause_enabled);
        let _ = self.toggle_watcher_item.set_text(&watcher_text);
        let _ = self.tray.set_tooltip(Some(&tooltip));
    }
}

pub fn refresh_tray_state(app: &AppHandle) {
    if let Some(ctrl) = app.try_state::<TrayController>() {
        *ctrl
            .last_progress_update
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        ctrl.apply_refresh(app);
    }
}

pub fn update_upload_progress(app: &AppHandle, completed: usize, total: usize, speed_mbps: f64) {
    let Some(ctrl) = app.try_state::<TrayController>() else {
        return;
    };
    {
        let mut snap = ctrl
            .progress_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *snap = Some(TrayUploadProgress {
            completed,
            total,
            speed_mbps,
        });
    }
    let should_refresh = {
        let mut last = ctrl
            .last_progress_update
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match *last {
            Some(prev) if prev.elapsed() < PROGRESS_THROTTLE => false,
            _ => {
                *last = Some(Instant::now());
                true
            }
        }
    };
    if should_refresh {
        ctrl.apply_refresh(app);
    }
}

pub fn reset_upload_progress(app: &AppHandle) {
    if let Some(ctrl) = app.try_state::<TrayController>() {
        *ctrl
            .progress_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        *ctrl
            .last_progress_update
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        ctrl.apply_refresh(app);
    }
}

pub fn setup_tray(app: &AppHandle) -> Result<TrayController, Box<dyn std::error::Error>> {
    let status_i = MenuItemBuilder::with_id("status", "Status: Idle")
        .enabled(false)
        .build(app)?;
    let account_i = MenuItemBuilder::with_id("account", "Account: Not signed in")
        .enabled(false)
        .build(app)?;
    let upload_files_i = MenuItemBuilder::with_id("upload_files", "Upload Files...").build(app)?;
    let toggle_pause_i = MenuItemBuilder::with_id("toggle_pause", "Pause Backup")
        .enabled(false)
        .build(app)?;
    let toggle_watcher_i =
        MenuItemBuilder::with_id("toggle_watcher", "Folder Watcher: Off").build(app)?;
    let open_i = MenuItemBuilder::with_id("open", "Open Lumen").build(app)?;
    let quit_i = MenuItemBuilder::with_id("quit", "Quit").build(app)?;

    let menu = MenuBuilder::new(app)
        .item(&status_i)
        .item(&account_i)
        .separator()
        .item(&upload_files_i)
        .item(&toggle_pause_i)
        .item(&toggle_watcher_i)
        .separator()
        .item(&open_i)
        .item(&quit_i)
        .build()?;

    let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/trayicon.png"))?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .icon(tray_icon)
        .tooltip("Lumen")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id.as_ref() {
            "upload_files" => {
                show_main_window(app);
                let _ = app.emit("tray:upload-files", ());
            }
            "toggle_pause" => {
                if let Some(state) = app.try_state::<crate::commands::AppState>() {
                    if state.is_uploading.load(Ordering::SeqCst) {
                        let next_paused = loop {
                            let curr = state.upload_pause.load(Ordering::SeqCst);
                            let next = !curr;
                            if state
                                .upload_pause
                                .compare_exchange(curr, next, Ordering::SeqCst, Ordering::SeqCst)
                                .is_ok()
                            {
                                break next;
                            }
                        };
                        refresh_tray_state(app);
                        let _ = app.emit("tray:pause-changed", next_paused);
                    }
                }
            }
            "toggle_watcher" => {
                if let Some(state) = app.try_state::<crate::commands::AppState>() {
                    let mut new_enabled = false;
                    let res = state.config_manager.update(|cfg| {
                        cfg.preferences.watch_folders_enabled =
                            !cfg.preferences.watch_folders_enabled;
                        new_enabled = cfg.preferences.watch_folders_enabled;
                    });
                    if res.is_ok() {
                        crate::commands::sync_folder_watcher(&state);
                        refresh_tray_state(app);
                        let _ = app.emit("tray:watcher-changed", new_enabled);
                    }
                }
            }
            "open" => {
                show_main_window(app);
            }
            "quit" => {
                crate::webview_signin::cancel_active_sign_in(app);
                crate::cdp::cancel_active_browser();
                if let Some(state) = app.try_state::<crate::commands::AppState>() {
                    state.upload_cancel.store(true, Ordering::SeqCst);
                    state.scan_cancel.store(true, Ordering::SeqCst);
                    state.review_scan_cancel.store(true, Ordering::SeqCst);
                    if let Ok(mut guard) = state.watcher.try_lock() {
                        if let Some(ref mut w) = *guard {
                            w.stop();
                        }
                    }
                }
                app.exit(0);
            }
            _ => {}
        });

    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    if let Ok(visible) = window.is_visible() {
                        let is_minimized = window.is_minimized().unwrap_or(false);
                        if visible && !is_minimized {
                            let _ = window.hide();
                        } else {
                            let _ = window.show();
                            let _ = window.unminimize();
                            let _ = window.set_focus();
                        }
                    }
                }
            }
        });
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (MouseButton::Left, MouseButtonState::Up);
        builder = builder.on_tray_icon_event(|_tray, _event: TrayIconEvent| {});
    }

    let tray = builder.build(app)?;

    Ok(TrayController {
        tray,
        status_item: status_i,
        account_item: account_i,
        toggle_pause_item: toggle_pause_i,
        toggle_watcher_item: toggle_watcher_i,
        last_progress_update: Mutex::new(None),
        progress_snapshot: Mutex::new(None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_tray_labels_states() {
        let (status, acct, pause_lbl, pause_en, watcher_lbl, tip) = format_tray_labels(
            false,
            false,
            None,
            false,
            0,
            "",
        );
        assert_eq!(status, "Status: Idle");
        assert_eq!(acct, "Account: Not signed in");
        assert_eq!(pause_lbl, "Pause Backup");
        assert!(!pause_en);
        assert_eq!(watcher_lbl, "Folder Watcher: Off");
        assert_eq!(tip, "Lumen — Idle");

        let (status, acct, pause_lbl, pause_en, watcher_lbl, tip) = format_tray_labels(
            true,
            false,
            Some(TrayUploadProgress {
                completed: 3,
                total: 12,
                speed_mbps: 4.24,
            }),
            true,
            2,
            "user@example.com",
        );
        assert_eq!(status, "Status: Uploading 3/12 • 4.2 MB/s");
        assert_eq!(acct, "Account: user@example.com");
        assert_eq!(pause_lbl, "Pause Backup");
        assert!(pause_en);
        assert_eq!(watcher_lbl, "Folder Watcher: On");
        assert_eq!(tip, "Lumen — Uploading 3/12 • 4.2 MB/s");

        let (status, _, pause_lbl, pause_en, _, _) = format_tray_labels(
            true,
            true,
            Some(TrayUploadProgress {
                completed: 3,
                total: 12,
                speed_mbps: 0.0,
            }),
            true,
            1,
            "user@example.com",
        );
        assert_eq!(status, "Status: Paused (3/12)");
        assert_eq!(pause_lbl, "Resume Backup");
        assert!(pause_en);

        let (status, _, _, pause_en, _, _) = format_tray_labels(
            false,
            false,
            None,
            true,
            2,
            "user@example.com",
        );
        assert_eq!(status, "Status: Watcher active (2 folders)");
        assert!(!pause_en);
    }
}
