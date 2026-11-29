mod config;
mod database;
mod anchor;
mod memory;
mod registry;
mod opener;
mod export;
mod util;

use std::collections::HashMap;
use std::thread::available_parallelism;

use indicatif::{ProgressBar, ProgressStyle};
use rayon::ThreadPoolBuilder;

use crate::anchor::interactive_anchors;
use crate::config::Config;
use crate::database::{build_display_names, build_name_index, load_card_database};
use crate::export::do_export;
use crate::memory::MemorySource;
use crate::util::prompt;

const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";
const RESET: &str = "\x1b[0m";

fn main() {
    let cfg = match Config::from_cli() {
        Some(c) => c,
        None => return,
    };
    println!("MTGA Collection Extractor");
    println!("Output Folder: {}\n", cfg.output_dir.display());

    let mem_source = match MemorySource::from_process() {
        Some(m) => m,
        None => {
            wait_exit();
            return;
        }
    };

    let db = load_card_database(&cfg.data_dir, cfg.mtga_path.as_deref(), mem_source.process_path.as_deref());
    if db.is_empty() {
        println!("Database init failed.");
        wait_exit();
        return;
    }

    {
        let n = if cfg.threads > 0 {
            cfg.threads
        } else {
            let cores = available_parallelism().map(|n| n.get()).unwrap_or(1);
            if cores <= 2 { 1 } else { cores - 2 }
        };
        ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global()
            .ok();
    }

    let name_to_id = build_name_index(&db);
    let display_names = build_display_names(&db);
    let anchors = interactive_anchors(&name_to_id, &display_names, &cfg.anchor_file, cfg.yes);
    if anchors.is_empty() {
        return;
    }

    println!("\nScanning memory for collection data...");
    let total_regions = mem_source.region_infos.len();
    let total_mb: usize =
        mem_source.region_infos.iter().map(|&(_, s)| s).sum::<usize>() / 1024 / 1024;

    let pb = ProgressBar::new(total_regions as u64);
    pb.set_message(format!("0 MB / {} MB", total_mb));
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{prefix:>10} [{bar:30}] [{pos}/{len}]: ({msg}) {percent:>3}%")
            .unwrap()
            .progress_chars("█░"),
    );
    pb.set_prefix("Scan:");

    let patterns: Vec<Vec<u8>> = anchors
        .iter()
        .map(|a| make_pattern(a.arena_id, a.quantity))
        .collect();

    pb.reset_elapsed();
    pb.set_length(total_regions as u64);
    pb.set_position(0);

    let results = mem_source.multi_pattern_scan(&patterns, &pb);
    pb.finish_with_message(format!("{} MB / {} MB", total_mb, total_mb));

    let mut all_matches = Vec::new();
    for (i, mut matches) in results.into_iter().enumerate() {
        if !matches.is_empty() {
            println!("  {GREEN}✓{RESET} {}", anchors[i].name);
            all_matches.append(&mut matches);
        } else {
            println!("  {RED}✗{RESET} {}", anchors[i].name);
        }
    }

    if all_matches.is_empty() {
        println!("\nScanner failed to locate collection from anchors.");
        wait_exit();
        return;
    }

    // Find blocks around matches
    let block_pb = ProgressBar::new(all_matches.len() as u64);
    block_pb.set_style(
        ProgressStyle::default_bar()
            .template("{prefix:>10} [{bar:30}] {pos:>4}/{len} {msg}")
            .unwrap()
            .progress_chars("█░"),
    );
    block_pb.set_prefix("Blocks:");
    block_pb.set_message("scanning...");

    let mut candidates: Vec<HashMap<u32, u32>> = Vec::new();
    for m in &all_matches {
        let blocks = mem_source.find_blocks(*m, cfg.offset_back, cfg.read_size);
        candidates.extend(blocks);
        block_pb.inc(1);
    }
    block_pb.finish_with_message("Done");

    if candidates.is_empty() {
        println!("No valid data blocks found.");
        wait_exit();
        return;
    }

    let collection = candidates
        .into_iter()
        .max_by_key(|b| b.keys().filter(|k| db.contains_key(k)).count())
        .unwrap_or_default();

    do_export(&cfg, &collection, &db);

    wait_exit();
}

fn make_pattern(arena_id: u32, quantity: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(8);
    bytes.extend_from_slice(&arena_id.to_le_bytes());
    bytes.extend_from_slice(&quantity.to_le_bytes());
    bytes
}

fn wait_exit() {
    println!();
    prompt("Press Enter to exit...");
}
