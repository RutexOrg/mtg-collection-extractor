use std::path::PathBuf;

/// Fallback for platforms without a memory-scanning backend.
pub struct ProcessHandle;

impl ProcessHandle {
    pub fn open(_name: &str) -> Option<Self> {
        println!("Memory scanning is only supported on Windows and Linux.");
        None
    }

    pub fn read_bytes(&self, _address: u64, _size: usize) -> Option<Vec<u8>> {
        None
    }

    pub fn get_process_path(&self) -> Option<PathBuf> {
        None
    }

    pub fn list_readable_regions(&self) -> Vec<(u64, usize)> {
        Vec::new()
    }
}
