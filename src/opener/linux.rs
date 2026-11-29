use std::path::Path;
use std::process::Command;

/// Open the export directory in the desktop file manager.
pub fn reveal(path: &Path) {
    let dir = path.parent().unwrap_or(path);
    if Command::new("xdg-open").arg(dir).spawn().is_err() {
        let _ = Command::new("gio").arg("open").arg(dir).spawn();
    }
}
