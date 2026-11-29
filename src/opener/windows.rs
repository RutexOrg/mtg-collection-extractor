use std::path::Path;
use std::process::Command;

pub fn reveal(path: &Path) {
    let _ = Command::new("explorer").arg("/select,").arg(path).spawn();
}
