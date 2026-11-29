use std::collections::HashMap;
use std::mem::take;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{sleep, spawn};
use std::time::Duration;

use bytemuck::cast_slice;
use indicatif::ProgressBar;
use rayon::prelude::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows as platform;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use self::linux as platform;

#[cfg(all(not(windows), not(target_os = "linux")))]
mod unsupported;
#[cfg(all(not(windows), not(target_os = "linux")))]
use self::unsupported as platform;

use self::platform::ProcessHandle;

const CHUNK_SIZE: usize = 16 * 1024 * 1024; // 16 MB per read

pub struct MemorySource {
    handle: ProcessHandle,
    pub region_infos: Vec<(u64, usize)>,
    pub process_path: Option<PathBuf>,
}

impl MemorySource {
    pub fn from_process() -> Option<Self> {
        let handle = ProcessHandle::open("MTGA.exe")?;
        let region_infos = handle.list_readable_regions();
        let total_size: usize = region_infos.iter().map(|&(_, s)| s).sum();
        println!(
            "Found {} readable regions ({} MB total).",
            region_infos.len(),
            total_size / 1024 / 1024
        );
        let process_path = handle.get_process_path();
        if let Some(ref p) = process_path {
            println!("MTGA.exe path: {}", p.display());
        }
        Some(MemorySource {
            handle,
            region_infos,
            process_path,
        })
    }

    pub fn multi_pattern_scan(&self, patterns: &[Vec<u8>], pb: &ProgressBar) -> Vec<Vec<u64>> {
        if patterns.is_empty() {
            return Vec::new();
        }
        if patterns.iter().any(|p| p.is_empty()) {
            return vec![Vec::new(); patterns.len()];
        }

        let total = self.region_infos.len();
        let total_bytes: usize = self.region_infos.iter().map(|&(_, s)| s).sum();
        let total_mb = total_bytes / 1024 / 1024;
        let done = Arc::new(AtomicUsize::new(0));
        let scanned = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let mut found = Vec::with_capacity(patterns.len());
        for _ in 0..patterns.len() {
            found.push(AtomicBool::new(false));
        }
        let found = Arc::new(found);

        let pattern_u64s: Vec<u64> = patterns
            .iter()
            .map(|p| u64::from_le_bytes(p[..8].try_into().unwrap()))
            .collect();

        let updater_done = done.clone();
        let updater_scanned = scanned.clone();
        let updater_stop = stop.clone();
        let updater_pb = pb.clone();
        let updater = spawn(move || loop {
            if updater_stop.load(Ordering::Relaxed) {
                break;
            }
            updater_pb.set_position(updater_done.load(Ordering::Relaxed) as u64);
            let mb = updater_scanned.load(Ordering::Relaxed) / 1024 / 1024;
            updater_pb.set_message(format!("{} MB / {} MB", mb, total_mb));
            if updater_done.load(Ordering::Relaxed) >= total {
                break;
            }
            sleep(Duration::from_millis(50));
        });

        let results: Vec<Vec<Vec<u64>>> = self
            .region_infos
            .par_iter()
            .map(|&(base, size)| {
                let mut local: Vec<Vec<u64>> = vec![Vec::new(); patterns.len()];
                let mut offset = 0usize;
                while offset < size {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let read_size = CHUNK_SIZE.min(size - offset);
                    scanned.fetch_add(read_size, Ordering::Relaxed);
                    if let Some(data) = self.handle.read_bytes(base + offset as u64, read_size) {
                        let data = &data[..data.len() & !7];
                        let ints: &[u64] = cast_slice(data);
                        for (i, &val) in ints.iter().enumerate() {
                            for (pi, &pval) in pattern_u64s.iter().enumerate() {
                                if val == pval && local[pi].is_empty() {
                                    local[pi].push(base + offset as u64 + (i as u64) * 8);
                                    found[pi].store(true, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    offset += CHUNK_SIZE;
                }

                if found.iter().all(|f| f.load(Ordering::Relaxed)) {
                    stop.store(true, Ordering::Relaxed);
                }

                done.fetch_add(1, Ordering::Relaxed);
                local
            })
            .collect();

        stop.store(true, Ordering::Relaxed);
        let _ = updater.join();
        pb.set_position(total as u64);
        pb.set_message(format!("{} MB / {} MB", total_mb, total_mb));

        let mut merged: Vec<Vec<u64>> = vec![Vec::new(); patterns.len()];
        for region_res in results {
            for (pi, addrs) in region_res.into_iter().enumerate() {
                merged[pi].extend(addrs);
            }
        }
        merged
    }

    pub fn find_blocks(
        &self,
        addr: u64,
        offset_back: usize,
        read_size: usize,
    ) -> Vec<HashMap<u32, u32>> {
        let read_start = addr.saturating_sub(offset_back as u64);

        if let Some(data) = self.handle.read_bytes(read_start, read_size) {
            parse_blocks(&data)
        } else {
            Vec::new()
        }
    }
}

fn parse_blocks(data: &[u8]) -> Vec<HashMap<u32, u32>> {
    if data.len() < 8 {
        return Vec::new();
    }

    let ints: &[u32] = cast_slice(data);
    let mut blocks = Vec::new();

    for off in 0..=1 {
        let mut curr = HashMap::new();
        let mut misses = 0;

        let mut i = off;
        while i + 1 < ints.len() {
            let k = ints[i];
            let v = ints[i + 1];

            if (1000..500000).contains(&k) && (1..=400).contains(&v) {
                curr.insert(k, v);
                misses = 0;
            } else {
                misses += 1;
            }

            if misses > 50 {
                if curr.len() > 50 {
                    blocks.push(take(&mut curr));
                }
                curr.clear();
                misses = 0;
            }

            i += 2;
        }

        if curr.len() > 50 {
            blocks.push(curr);
        }
    }

    blocks
}
