// A window app: no console behind it on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod composer_lists;
mod acp_view;
mod frog_view;
mod mascot;
mod pet;
mod connections;
mod activity;
mod add_project;
mod alerts;
#[cfg(test)]
mod alone;
mod anim;
mod app;
mod backdrop;
mod beam;
mod bento;
mod calm;
mod changes;
mod chat;
mod checkpoints;
mod chips;
mod citations;
mod code;
mod details;
mod drafts;
mod either;
mod diagnostics;
mod diagrams;
mod diff_page;
mod diff_tab;
mod diff_view;
mod doc_view;
mod keyed;
mod landing;
mod keys;
mod keys_view;
mod keywords;
mod later;
mod leave;
mod link;
mod no_card;
mod notes;
mod orb;
mod own_commands;
mod own_icons;
mod orb_view;
mod outside;
mod pace;
mod page_keys;
mod page_view;
mod pages;
mod crew;
mod panel;
mod palette;
mod palettes;
mod peek;
mod picked;
mod plus;
mod bot;
mod browser_page;
mod by_itself;
mod browser_tab;
mod reorder;
mod resting;
mod shipping;
mod slides;
mod sweep;
mod split;
mod stacked;
mod streamed;
mod star;
mod still;
mod stash;
mod storage;
mod companion;
mod cover;
mod dashboard;
mod desktop_entry;
mod driver;
mod feed;
mod fields;
mod file_crumbs;
mod file_icons;
mod file_menu;
mod file_page;
mod file_picture;
mod file_tab;
mod file_table;
mod finder;
mod fit;
mod film;
mod flames;
mod frame;
mod fx;
mod gone;
mod grid;
mod headed;
mod headless;
mod html;
mod icons;
mod licenses;
mod lineage;
mod looks;
mod mdtable;
mod mention;
mod meters;
mod minimap;
mod named;
mod naming;
mod nav;
mod new_pull;
mod next_up;
mod open_in;
mod popups;
mod providers_view;
mod pulls_view;
mod remarks;
mod rewind;
mod said;
mod roblox_view;
mod row_pulls;
mod scripts;
mod select;
mod send;
mod settings_view;
mod shot;
mod sidebar;
mod skills_view;
mod snapshots;
mod source_control;
mod tasks;
mod term_keys;
mod term_view;
mod terminals;
mod testwin;
mod tune;
mod timeline;
mod turn_files;
mod turns;
mod theme;
mod thread_menu;
mod ui;
mod uifont;
mod undo;
mod update_view;
mod usage_charts;
mod usage_view;
mod view;
mod viewer;
mod voice;
mod voice_glow;
mod web_links;
mod winter;
mod workspace;

/// The vendored winit receives dropped files on Wayland (see `vendor/winit`), so native
/// Wayland is the default. `POLARIS_X11=1` forces the window through XWayland on Wayland
/// sessions, for compositors without `wl_data_device_manager`; `POLARIS_WAYLAND=1` opts out.
fn prefer_x11_for_file_drops() {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty());
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty());
    let want_x11 = std::env::var_os("POLARIS_X11").is_some();
    let want_wayland = std::env::var_os("POLARIS_WAYLAND").is_some();
    if should_force_x11(wayland, has_x11, want_x11, want_wayland) {
        // SAFETY: called first in main, before any other thread exists.
        unsafe {
            // Kept for `wl-paste`, which reads the clipboard for pasted files and images.
            if let Some(d) = std::env::var_os("WAYLAND_DISPLAY") {
                std::env::set_var("POLARIS_WAYLAND_DISPLAY", d);
            }
            std::env::remove_var("WAYLAND_DISPLAY");
        }
    }
}

fn should_force_x11(wayland: bool, has_x11: bool, want_x11: bool, want_wayland: bool) -> bool {
    wayland && has_x11 && want_x11 && !want_wayland
}

fn main() -> iced::Result {
    // A copy that is about to be put in this one's place is asked this first (`update/ready.rs`).
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("Polaris {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    polaris_core::platform::repair_path();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Windows: the app starts itself like this to ask a turn to stop, and leaves again.
    if let Some(code) = polaris_core::platform::ctrl_c_helper(&args) {
        std::process::exit(code);
    }
    // An agent runs this: Roblox Studio's MCP server, which waits for Studio.
    if let Some(code) = polaris_core::roblox::command_line(&args) {
        std::process::exit(code);
    }
    // A desktop shortcut runs this: capture and leave, without a window.
    if let Some(code) = snapshots::command_line(&args) {
        std::process::exit(code);
    }
    match polaris_core::instance::claim(std::env::args_os().nth(1).as_deref().map(std::path::Path::new)) {
        Ok(true) => polaris_core::git::remove_relays(),
        Ok(false) => {
            println!("Polaris is already running: see its window.");
            return Ok(());
        }
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
    }
    prefer_x11_for_file_drops();
    desktop_entry::ensure();
    driver::watch();
    no_card::ask();
    // The system's fonts are read beside the rest of the start: the more of them there are, the
    // longer it takes.
    std::thread::spawn(iced::advanced::graphics::text::font_system);
    let end = app::run();
    polaris_core::saving::all_written();
    end
}

#[cfg(test)]
mod tests {
    use super::should_force_x11;

    #[test]
    fn wayland_is_the_default() {
        assert!(!should_force_x11(true, true, false, false));
        assert!(!should_force_x11(true, true, false, true));
    }

    #[test]
    fn x11_is_forced_only_when_asked_and_available() {
        assert!(should_force_x11(true, true, true, false));
        assert!(!should_force_x11(true, true, true, true));
        assert!(!should_force_x11(true, false, true, false));
        assert!(!should_force_x11(false, true, true, false));
    }
}
