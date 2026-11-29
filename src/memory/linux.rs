use std::fs::{read, read_dir, read_to_string, File};
use std::io::ErrorKind;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

/// Linux backend: reads the target process through `/proc/<pid>/mem` and
/// enumerates its address space from `/proc/<pid>/maps`. This also works for
/// Windows games running under Wine/Proton, because Wine maps the Windows
/// address space directly into the host process.
pub struct ProcessHandle {
    pid: u32,
    exe_name: String,
    mem: File,
}

impl ProcessHandle {
    pub fn open(name: &str) -> Option<Self> {
        let pid = match find_process_id(name) {
            Some(pid) => pid,
            None => {
                println!(
                    "MTG Arena is not running ({} not found). Open the game and the 'Collections' tab first.",
                    name
                );
                return None;
            }
        };

        let mem = match File::options()
            .read(true)
            .write(false)
            .open(format!("/proc/{pid}/mem"))
        {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                eprintln!(
                    "Found {} (PID {}), but cannot read its memory: permission denied.",
                    name, pid
                );
                eprintln!(
                    "Hint: check /proc/sys/kernel/yama/ptrace_scope (0 allows attaching) or run with sudo."
                );
                return None;
            }
            Err(e) => {
                eprintln!(
                    "Found {} (PID {}), but cannot open /proc/{}/mem: {}.",
                    name, pid, pid, e
                );
                return None;
            }
        };

        println!("Connected to {} (PID: {})", name, pid);

        Some(ProcessHandle {
            pid,
            exe_name: name.to_string(),
            mem,
        })
    }

    pub fn read_bytes(&self, address: u64, size: usize) -> Option<Vec<u8>> {
        if size == 0 {
            return Some(Vec::new());
        }
        let mut buf = vec![0u8; size];
        let mut filled = 0;
        while filled < size {
            match self.mem.read_at(&mut buf[filled..], address + filled as u64) {
                Ok(0) => return None,
                Ok(n) => filled += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
        }
        Some(buf)
    }

    pub fn get_process_path(&self) -> Option<PathBuf> {
        // Wine maps the Windows executable at its Windows base address and the
        // maps pathname is the corresponding host path (e.g. the Steam
        // library), which is exactly what the database lookup needs.
        let maps = read_to_string(format!("/proc/{}/maps", self.pid)).ok()?;
        for line in maps.lines() {
            let Some((_, _, _, _, _, path)) = split_maps_line(line) else {
                continue;
            };
            if path.is_empty() {
                continue;
            }
            let candidate = Path::new(path);
            let matches = candidate
                .file_name()
                .and_then(|f| f.to_str())
                .map(|f| f.eq_ignore_ascii_case(&self.exe_name))
                .unwrap_or(false);
            if matches {
                let candidate = candidate.to_path_buf();
                if candidate.exists() {
                    return Some(candidate);
                }
                // The maps pathname is relative to the process's mount
                // namespace; try to reach it through /proc/<pid>/root.
                let via_root = PathBuf::from(format!("/proc/{}/root", self.pid))
                    .join(candidate.strip_prefix("/").unwrap_or(candidate.as_path()));
                if via_root.exists() {
                    return Some(via_root);
                }
                return Some(candidate);
            }
        }
        None
    }

    pub fn list_readable_regions(&self) -> Vec<(u64, usize)> {
        let mut infos = Vec::new();
        let Ok(maps) = read_to_string(format!("/proc/{}/maps", self.pid)) else {
            return infos;
        };

        for line in maps.lines() {
            let Some((range, perms, _, _, _, _)) = split_maps_line(line) else {
                continue;
            };
            let (Some(start), Some(end)) = (range.split('-').next(), range.split('-').nth(1)) else {
                continue;
            };
            let (Ok(start), Ok(end)) =
                (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16))
            else {
                continue;
            };

            let perms = perms.as_bytes();
            if perms.len() < 4 {
                continue;
            }
            // Readable and private, mirroring MEM_COMMIT | MEM_PRIVATE on Windows.
            // Shared mappings (e.g. GPU buffers) and PROT_NONE reservations are skipped.
            let readable = perms[0] == b'r';
            let private = perms[3] == b'p';
            if readable && private && end > start {
                infos.push((start, (end - start) as usize));
            }
        }

        infos
    }
}

fn split_maps_line(line: &str) -> Option<(&str, &str, &str, &str, &str, &str)> {
    let mut rest = line;
    let mut fields = [""; 5];
    for field in fields.iter_mut() {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        *field = &rest[..end];
        rest = &rest[end..];
    }
    Some((
        fields[0],
        fields[1],
        fields[2],
        fields[3],
        fields[4],
        rest.trim_start(),
    ))
}

fn find_process_id(name: &str) -> Option<u32> {
    let mut exact = Vec::new();
    let mut by_cmdline = Vec::new();

    let entries = read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };

        let comm = read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        if comm.trim().eq_ignore_ascii_case(name) {
            exact.push((pid, read_rss_pages(pid)));
            continue;
        }

        // Wine sometimes keeps the Unix process name and only exposes the
        // Windows executable in the command line. Match the basename of each
        // argument and keep the candidate with the largest resident set, so
        // Steam/Proton wrapper processes are not picked over the game.
        let Ok(cmdline) = read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let matches = cmdline.split(|&b| b == 0).any(|arg| {
            let arg = String::from_utf8_lossy(arg);
            Path::new(arg.as_ref())
                .file_name()
                .and_then(|f| f.to_str())
                .map(|f| f.eq_ignore_ascii_case(name))
                .unwrap_or(false)
        });
        if matches {
            by_cmdline.push((pid, read_rss_pages(pid)));
        }
    }

    let candidates = if exact.is_empty() { by_cmdline } else { exact };
    candidates
        .into_iter()
        .max_by_key(|&(_, rss)| rss)
        .map(|(pid, _)| pid)
}

fn read_rss_pages(pid: u32) -> u64 {
    read_to_string(format!("/proc/{pid}/statm"))
        .ok()
        .and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}
