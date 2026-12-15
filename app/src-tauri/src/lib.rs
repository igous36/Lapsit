// Lapsit desktop app backend

mod app_icons;
mod artikit;
mod assets;
mod export;
mod ffmpeg_setup;
mod krita;
mod library;
mod paths;
mod prefs;
mod recorder;
mod settings;
mod tray;
mod update;
mod windows;

use tauri::{Manager, WindowEvent};

pub fn quick_action(args: impl Iterator<Item = String>) -> bool {
    let args: Vec<String> = args.collect();
    match artikit::quick_request(&args) {
        Some(req) => {
            if let Err(e) = recorder::call(&req) {
                eprintln!("[lapsit] {e}");
            }
            true
        }
        None => false,
    }
}

#[tauri::command]
fn log_error(msg: String) {
    eprintln!("[lapsit 界面] {msg}");
}

#[tauri::command]
fn log_info(msg: String) {
    println!("[lapsit] {msg}");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            artikit::on_second_instance(app, argv)
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(recorder::RecorderState::default())
        .manage(assets::Allowed::default())
        .manage(export::ExportState::default())
        .manage(artikit::PendingLink(std::sync::Mutex::new(
            artikit::parse_link(&args),
        )))
        .setup(|app| {
            tray::setup(app.handle())?;
            recorder::spawn_watcher(app.handle().clone());
            artikit::register(app.handle());
            artikit::refresh_feed();
            update::on_startup();
            windows::on_startup(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && prefs::load().close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            if let WindowEvent::Destroyed = event {
                if window.label() == "main" {
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            log_error,
            log_info,
            recorder::recorder_snapshot,
            recorder::recorder_call,
            recorder::recorder_launch,
            recorder::recorder_restart,
            library::library_list,
            library::artwork_detail,
            library::artwork_rename,
            library::artwork_delete,
            library::artwork_merge,
            library::session_delete,
            library::binding_preview,
            library::store_usage,
            export::export_estimate,
            export::export_default_path,
            export::export_dir_get,
            export::export_start,
            export::export_cancel,
            ffmpeg_setup::ffmpeg_info,
            ffmpeg_setup::ffmpeg_set_path,
            ffmpeg_setup::ffmpeg_download,
            app_icons::app_icon,
            app_icons::apps_installed,
            settings::config_get,
            settings::config_set,
            settings::store_move,
            settings::autostart_get,
            settings::autostart_set,
            settings::ps_plugin_status,
            settings::ps_plugin_install,
            krita::krita_plugin_status,
            krita::krita_plugin_install,
            settings::open_location,
            settings::reveal,
            settings::open_media,
            prefs::prefs_get,
            prefs::prefs_set,
            artikit::take_link,
            update::update_prepare,
            update::update_abort,
            update::update_probe,
            update::restart_app,
            windows::open_window,
            windows::set_always_on_top,
            windows::set_dark_hint,
        ])
        .run(tauri::generate_context!())
        .expect("启动 Lapsit 失败");
}
