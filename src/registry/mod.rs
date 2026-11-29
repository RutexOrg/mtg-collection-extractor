#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::read_install_path;

#[cfg(not(windows))]
mod unsupported;
#[cfg(not(windows))]
pub use self::unsupported::read_install_path;
