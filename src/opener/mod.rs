#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::reveal;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::reveal;

#[cfg(all(not(windows), not(target_os = "linux")))]
mod unsupported;
#[cfg(all(not(windows), not(target_os = "linux")))]
pub use self::unsupported::reveal;
