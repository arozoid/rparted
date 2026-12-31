mod actions;
mod disk;
mod model;
mod ops;
mod sys;
mod ui;

use anyhow::Result;

use crate::actions::{handle_main_outcome, select_disk};
use crate::disk::parse_parted;
use crate::model::App;
use crate::sys::have;
use crate::ui::{main_screen, message};

fn main() -> Result<()> {
    // tty check is loose (ratl handles it) but be friendly
    if !have("parted") {
        eprintln!("rparted: parted is not installed");
        std::process::exit(1);
    }
    if !have("lsblk") {
        eprintln!("rparted: lsblk is not installed");
        std::process::exit(1);
    }
    let mut app = App::default();
    app.disk_path = select_disk(&mut app);
    if app.disk_path.is_none() {
        return Ok(());
    }
    loop {
        let path = app.disk_path.clone().unwrap();
        let disk = match parse_parted(&path) {
            Ok(d) => d,
            Err(e) => {
                message("rparted", &format!("Could not read {path}: {e}"), "80%");
                app.disk_path = select_disk(&mut app);
                if app.disk_path.is_none() {
                    return Ok(());
                }
                continue;
            }
        };
        let r = match main_screen(&app, &disk) {
            Some(v) => v,
            None => return Ok(()),
        };
        if let Some(raw) = r.get("button").and_then(|x| x.as_str())
            && raw.starts_with("__graph:map:")
        {
            app.selected_value = Some(raw.splitn(3, ':').nth(2).unwrap_or("").to_string());
            continue;
        }
        if !handle_main_outcome(&mut app, &disk, &r) {
            return Ok(());
        }
    }
}
