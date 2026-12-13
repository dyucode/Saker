//! Zero-dependency Windows Named Pipe single-instance coordinator for Saker.
//! When the user double-clicks a new video in Explorer while Saker is already running,
//! the secondary process forwards the file path over `\\.\pipe\SakerSingleInstanceV1`
//! and exits in <5ms, reusing the running GPU-warm window.

use async_channel::Sender;
#[cfg(target_os = "windows")]
use std::thread;

#[cfg(target_os = "windows")]
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_WRITE, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
    },
    System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    },
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

#[cfg(target_os = "windows")]
const PIPE_NAME: &str = "\\\\.\\pipe\\SakerSingleInstanceV1_0_0_r2\0";

/// Attempts to forward `arg` to an already-running Saker instance.
/// Returns `true` if a running instance accepted the handoff (caller should exit immediately).
#[must_use]
pub fn try_forward_to_running_instance(arg: Option<&str>) -> bool {
    #[cfg(target_os = "windows")]
    {
        let pipe_w: Vec<u16> = PIPE_NAME.encode_utf16().collect();
        // SAFETY: `pipe_w` is NUL-terminated UTF-16; CreateFileW returns INVALID_HANDLE_VALUE if no server exists.
        let handle = unsafe {
            CreateFileW(
                pipe_w.as_ptr(),
                FILE_GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return false;
        }
        let payload = arg.unwrap_or("").as_bytes();
        let mut written: u32 = 0;
        // SAFETY: `handle` is a valid open write pipe handle; `payload` is valid for `payload.len()` bytes.
        // Grant foreground activation permission (`ASFW_ANY = u32::MAX`) to the already-running Saker
        // process so Explorer double-clicks bring Saker cleanly to the front instead of behind Explorer.
        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
            let _ = WriteFile(
                handle,
                payload.as_ptr(),
                payload.len() as u32,
                &raw mut written,
                std::ptr::null_mut(),
            );
            CloseHandle(handle);
        }
        true
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = arg;
        false
    }
}

/// Spawns a background listener thread that forwards incoming file paths to the active GPUI window.
#[cfg_attr(not(target_os = "windows"), allow(clippy::needless_pass_by_value))]
pub fn spawn_listener(tx: Sender<String>) {
    #[cfg(target_os = "windows")]
    {
        let _ = thread::Builder::new()
            .name("saker-ipc-pipe".into())
            .spawn(move || {
                let pipe_w: Vec<u16> = PIPE_NAME.encode_utf16().collect();
                loop {
                    // SAFETY: `pipe_w` is NUL-terminated UTF-16; standard inbound byte pipe creation.
                    let pipe = unsafe {
                        CreateNamedPipeW(
                            pipe_w.as_ptr(),
                            PIPE_ACCESS_INBOUND,
                            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                            4,
                            4096,
                            4096,
                            0,
                            std::ptr::null(),
                        )
                    };
                    if pipe == INVALID_HANDLE_VALUE || pipe.is_null() {
                        thread::sleep(std::time::Duration::from_millis(500));
                        continue;
                    }

                    // SAFETY: `pipe` is a valid named pipe handle created above.
                    let _ = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };

                    let mut buf = [0u8; 4096];
                    let mut read_bytes: u32 = 0;
                    // SAFETY: `buf` is valid for `buf.len()` bytes and `pipe` is connected.
                    let ok = unsafe {
                        ReadFile(
                            pipe,
                            buf.as_mut_ptr(),
                            buf.len() as u32,
                            &raw mut read_bytes,
                            std::ptr::null_mut(),
                        )
                    };

                    // SAFETY: Disconnect and close the pipe instance cleanly before looping.
                    unsafe {
                        let _ = DisconnectNamedPipe(pipe);
                        CloseHandle(pipe);
                    }

                    if ok != 0 {
                        let msg = String::from_utf8_lossy(&buf[..read_bytes as usize])
                            .trim()
                            .to_string();
                        if tx.send_blocking(msg).is_err() {
                            break;
                        }
                    }
                }
            });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = tx;
    }
}
