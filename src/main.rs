#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod gui;

#[cfg(windows)]
extern "system" {
    fn AttachConsole(dw_process_id: u32) -> i32;
}

fn attach_parent_console_if_cli() {
    #[cfg(windows)]
    unsafe {
        let _ = AttachConsole(u32::MAX);
    }
}

fn try_handle_cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return None;
    }
    attach_parent_console_if_cli();
    match tmdb_renamer::headless::parse_cli_args(&args) {
        Ok(tmdb_renamer::headless::CliAction::Gui) => None,
        Ok(action) => Some(tmdb_renamer::headless::run_cli(action)),
        Err(e) => {
            eprintln!("参数错误: {}\n\n{}", e, tmdb_renamer::headless::cli_help_text());
            Some(2)
        }
    }
}

#[cfg(not(windows))]
fn main() {
    if let Some(code) = try_handle_cli() {
        std::process::exit(code);
    }
    println!("{}", tmdb_renamer::headless::cli_help_text());
    eprintln!("Hint: GUI mode targets Windows; use --auto-run <dir> or --watch <dir> for headless automation.");
}

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    if let Some(code) = try_handle_cli() {
        std::process::exit(code);
    }
    gui::run()
}
