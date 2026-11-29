use std::ffi::c_void;
use std::iter::once;
use std::mem::size_of;
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    PROCESSENTRY32W,
};
use windows::Win32::System::Memory::{
    VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_PRIVATE, PAGE_GUARD,
    PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_PROTECTION_FLAGS,
};
use windows::Win32::System::ProcessStatus::GetModuleFileNameExW;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};

pub struct ProcessHandle {
    handle: HANDLE,
}

unsafe impl Sync for ProcessHandle {}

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

        match unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) } {
            Ok(handle) => {
                println!("Connected to MTGA (PID: {})", pid);
                Some(ProcessHandle { handle })
            }
            Err(e) => {
                eprintln!(
                    "Found {} (PID {}), but cannot open the process: {:?}. Try running as administrator.",
                    name, pid, e
                );
                None
            }
        }
    }

    pub fn read_bytes(&self, address: u64, size: usize) -> Option<Vec<u8>> {
        if size == 0 {
            return Some(Vec::new());
        }
        let mut buf = vec![0u8; size];
        let mut bytes_read: usize = 0;
        let result = unsafe {
            ReadProcessMemory(
                self.handle,
                address as *const c_void,
                buf.as_mut_ptr() as *mut c_void,
                size,
                Some(&mut bytes_read),
            )
        };
        if result.is_ok() && bytes_read == size {
            Some(buf)
        } else {
            None
        }
    }

    pub fn get_process_path(&self) -> Option<PathBuf> {
        let mut buf = [0u16; 4096];
        let result = unsafe { GetModuleFileNameExW(self.handle, None, &mut buf) };
        if result == 0 {
            return None;
        }
        let len = result as usize;
        let path_str = String::from_utf16_lossy(&buf[..len]);
        Some(PathBuf::from(path_str))
    }

    pub fn list_readable_regions(&self) -> Vec<(u64, usize)> {
        let mut infos = Vec::new();
        let mut addr: u64 = 0;

        loop {
            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            let result = unsafe {
                VirtualQueryEx(
                    self.handle,
                    Some(addr as *const c_void),
                    &mut mbi,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if result == 0 {
                break;
            }
            let region_size = mbi.RegionSize;
            if region_size == 0 {
                break;
            }

            let state = mbi.State;
            let protect = mbi.Protect;
            let is_readable = state == MEM_COMMIT
                && mbi.Type == MEM_PRIVATE
                && (protect & PAGE_NOACCESS) == PAGE_PROTECTION_FLAGS(0)
                && (protect & PAGE_GUARD) == PAGE_PROTECTION_FLAGS(0)
                && (protect
                    & (PAGE_READONLY
                        | PAGE_READWRITE
                        | PAGE_WRITECOPY
                        | PAGE_EXECUTE_READ
                        | PAGE_EXECUTE_READWRITE
                        | PAGE_EXECUTE_WRITECOPY))
                    != PAGE_PROTECTION_FLAGS(0);

            if is_readable {
                infos.push((mbi.BaseAddress as u64, region_size));
            }

            addr = mbi.BaseAddress as u64 + region_size as u64;
            if addr == 0 {
                break;
            }
        }

        infos
    }
}

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

fn find_process_id(name: &str) -> Option<u32> {
    unsafe {
        let snapshot: HANDLE = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(s) => s,
            Err(_) => return None,
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if Process32FirstW(snapshot, &mut entry).is_err() {
            let _ = CloseHandle(snapshot);
            return None;
        }

        let target_wide: Vec<u16> = name.encode_utf16().chain(once(0)).collect();

        loop {
            let exe_matches = entry.szExeFile[..target_wide.len()] == *target_wide.as_slice();
            if exe_matches {
                let pid = entry.th32ProcessID;
                let _ = CloseHandle(snapshot);
                return Some(pid);
            }

            if Process32NextW(snapshot, &mut entry).is_err() {
                break;
            }
        }

        let _ = CloseHandle(snapshot);
        None
    }
}
