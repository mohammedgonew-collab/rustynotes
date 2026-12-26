use std::sync::Mutex;

use rustynotes_core::app::Session;
use tauri::Manager;

mod commands;

pub struct AppState {
    /// Page counts remembered by path and modification time, so the library answers
    /// "how many pages" without re-reading a handout.
    pub facts: rustynotes_core::facts::FactsCache,
    /// Rendered library thumbnails, bounded by bytes rather than by count.
    pub thumbs: rustynotes_core::thumb::ThumbnailCache,
    pub session: Mutex<Option<Session>>,
    /// Sessions kept warm for tabs the reader switched away from, newest last,
    /// bounded by the budget the interface passes in.
    pub parked: Mutex<Vec<commands::ParkedSession>>,
    /// The library database, opened on first use so the shell works with no
    /// document open.
    pub recent: Mutex<Option<rustynotes_core::doc::RecentStore>>,
    /// The one-time PowerPoint converter download, and its cancel flag.
    pub ppt: commands::PptInstall,
    /// The watch on the handouts folder, while one is running. Replacing it stops the
    /// old watch, so the folder that is being read is always the one being watched.
    pub library_watch: Mutex<Option<rustynotes_core::watch::FolderWatch>>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            session: Mutex::new(None),
            parked: Mutex::new(Vec::new()),
            recent: Mutex::new(None),
            facts: rustynotes_core::facts::FactsCache::default(),
            thumbs: rustynotes_core::thumb::ThumbnailCache::default(),
            ppt: commands::PptInstall::default(),
            library_watch: Mutex::new(None),
        })
        .setup(|app| {
            // The copies a write keeps of a handout live in the app's own data folder,
            // never beside the handouts: the folder he reads from is a synced Drive
            // folder and must not fill with stray files.
            if let Ok(dir) = app.path().app_data_dir() {
                rustynotes_core::safety::configure(dir.join("versions"));
            }
            // The library refreshes itself from the folder he picked before the
            // window opens, so a handout added to that folder is in the library the
            // next time the app starts without him doing anything. A folder that is
            // missing or unreadable is reported to the interface later and never
            // stops the app from starting.
            // A folder he marked to keep offline brings its new PDFs down on its
            // own thread: the window opens while that runs, and an unreachable
            // Drive never holds up the launch.
            let handle = app.handle().clone();
            std::thread::spawn(move || commands::auto_download_at_launch(&handle));
            // Watch that folder while the app runs, so a handout that lands in it is in
            // the library without him pressing anything. The watcher debounces the churn
            // a Drive sync makes and names only the files that are the library's.
            // Each call asks for the state again: `State` is not `Copy` here, so a
            // single binding cannot be handed to three commands in a row.
            if let Ok(Some(folder)) =
                commands::library_folder_get(app.handle().clone(), app.state::<AppState>())
            {
                if let Err(err) = commands::library_watch(
                    app.handle().clone(),
                    app.state::<AppState>(),
                    Some(folder),
                ) {
                    eprintln!("library watch skipped: {err}");
                }
            }
            match commands::refresh_from_folder(app.handle(), &app.state::<AppState>()) {
                Ok(report) => {
                    if report.imported > 0 {
                        eprintln!("library refresh: {} new handout(s)", report.imported);
                    }
                }
                Err(err) => eprintln!("library refresh skipped: {err}"),
            }
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("rnpage", |app, request, responder| {
            let handle = app.app_handle().clone();
            let uri = request.uri().clone();
            std::thread::spawn(move || {
                responder.respond(commands::page_response(&handle, &uri));
            });
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_pdf,
            commands::open_document,
            commands::ppt_status,
            commands::ppt_install,
            commands::ppt_cancel,
            commands::ppt_remove,
            commands::close_pdf,
            commands::hash_accept,
            commands::activate_pdf,
            commands::drop_parked,
            commands::page_url,
            commands::page_tile_url,
            commands::suppressed_tile_url,
            commands::page_words,
            commands::page_chars,
            commands::edit_page_text,
            commands::edit_page_text_batch,
            commands::apply_plan,
            commands::wrap_page_lines,
            commands::delete_page_text,
            commands::page_objects,
            commands::move_page_object,
            commands::nudge_text,
            commands::move_stroke,
            commands::delete_page_object,
            commands::duplicate_page_object,
            commands::add_page_rect,
            commands::compress_pdf,
            commands::compress_pdf_with_readout,
            commands::library_thumbnail,
            commands::library_page_facts,
            commands::file_facts,
            commands::file_note_count,

            commands::move_page_picture,
            commands::replace_page_picture,
            commands::delete_page_picture,
            commands::file_versions,
            commands::restore_file_version,
            commands::page_pictures,
            commands::insert_pages,
            commands::split_pdf,
            commands::extract_pages,
            commands::reorder_pages,
            commands::delete_pages,
            commands::rotate_pages,
            commands::notes_for_page,
            commands::all_notes,
            commands::insert_note,
            commands::update_note,
            commands::delete_note,
            commands::export_pdf,
            commands::export_pdf_with_plan,
            commands::export_pdf_range,
            commands::export_notes_text,
            commands::pdf_page_count,
            commands::strokes_for_page,
            commands::add_stroke,
            commands::restyle_stroke,
            commands::delete_stroke,
            commands::boxes_for_page,
            commands::add_box,
            commands::update_box,
            commands::move_box,
            commands::delete_box,
            commands::search,
            commands::search_report,
            commands::search_library,
            commands::page_thumbnail,
            commands::record_recent,
            commands::recent_files,
            commands::library_files,
            commands::library_folder_get,
            commands::library_folder_set,
            commands::library_refresh,
            commands::library_watch,
            commands::drive_state,
            commands::drive_connect,
            commands::drive_disconnect,
            commands::drive_auto_set,
            commands::drive_key_set,
            commands::drive_key_clear,
            commands::drive_list,
            commands::drive_download,
            commands::drive_download_all,
            commands::drive_forget,
            commands::library_tree,
            commands::folder_add,
            commands::folder_rename_id,
            commands::folder_set_style,
            commands::folder_set_favourite,
            commands::folder_delete_id,
            commands::folder_move,
            commands::folder_set_position,
            commands::file_set_folder_id,
            commands::library_removed,
            commands::file_set_removed,
            commands::folders_list,
            commands::folder_create,
            commands::folder_rename,
            commands::folder_delete,
            commands::file_set_folder,
            commands::remove_recent,
            commands::clear_recent,
            commands::rects_for_page,
            commands::add_rect,
            commands::delete_rect,
            commands::images_for_page,
            commands::add_image,
            commands::delete_image,
            commands::move_image,
            commands::image_data,
            commands::ocr_status,
            commands::ocr_page,
            commands::ocr_document,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
