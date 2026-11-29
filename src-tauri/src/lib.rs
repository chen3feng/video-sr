mod commands;
mod config;
mod gpu;
mod model_registry;
mod models;
mod paths;
mod pipeline;
mod preview;
mod procutil;
#[cfg(debug_assertions)]
mod selftest;
mod state;
mod types;

pub fn run() {
    tauri::Builder::default()
        .manage(state::AppState::default())
        .setup(|app| {
            #[cfg(debug_assertions)]
            selftest::maybe_run(app.handle());
            #[cfg(not(debug_assertions))]
            let _ = app;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::cmd_check_environment,
            commands::cmd_list_models,
            commands::cmd_model_manifest,
            commands::cmd_download_model,
            commands::cmd_delete_model,
            commands::cmd_list_gpus,
            commands::cmd_probe_video,
            commands::cmd_preview_upscaled,
            commands::cmd_start_batch,
            commands::cmd_cancel_batch,
            commands::cmd_load_settings,
            commands::cmd_save_settings,
            commands::cmd_load_presets,
            commands::cmd_save_presets,
            commands::cmd_read_log,
            commands::cmd_open_logs,
            commands::cmd_open_path,
            commands::cmd_open_url,
            commands::cmd_pick_video_files,
            commands::cmd_pick_directory,
            commands::cmd_pick_save_file,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
