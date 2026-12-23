//! Zero-dependency Windows Named Pipe single-instance coordinator for Saker.
//! When the user double-clicks a new video in Explorer while Saker is already running,
//! the secondary process forwards the file path over `\\.\pipe\SakerSingleInstanceV1`
//! and exits in <5ms, reusing the running GPU-warm window.

use async_channel::Sender;
#[cfg(target_os = "windows")]
use std::thread;

#[cfg(target_os = "windows")]
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FlushFileBuffers, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
    },
    System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
    },
    System::RemoteDesktop::ProcessIdToSessionId,
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

/// `FILE_FLAG_FIRST_PIPE_INSTANCE`: fail if another process already owns this pipe name (anti-squatting).
#[cfg(target_os = "windows")]
const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;

/// Builds a NUL-terminated UTF-16 pipe name scoped to the current Windows logon session and user.
///
/// `\\.\pipe\` is a machine-global namespace: without session scoping, a second (admin) user on the
/// same PC (Fast User Switching / RDP) would forward their double-clicked file into the FIRST user's
/// Saker window in a different session, and a non-admin second user could never create the pipe.
#[cfg(target_os = "windows")]
fn pipe_name_w() -> Vec<u16> {
    let mut session_id: u32 = 0;
    // SAFETY: `ProcessIdToSessionId` writes a single `u32` into `session_id` for our own process id.
    unsafe {
        let _ = ProcessIdToSessionId(GetCurrentProcessId(), &raw mut session_id);
    }
    let user: String = std::env::var("USERNAME")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    format!("\\\\.\\pipe\\SakerSingleInstanceV3-s{session_id}-{user}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}
#[cfg(target_os = "windows")]
const MAX_IPC_PAYLOAD_BYTES: usize = 65_536;
#[cfg(target_os = "windows")]
const IPC_ACK_BYTE: u8 = 0x06;
#[cfg(target_os = "windows")]
const IPC_ACK_TIMEOUT_MS: u64 = 1500;

#[cfg(target_os = "windows")]
fn write_all_pipe(handle: HANDLE, mut data: &[u8]) -> bool {
    while !data.is_empty() {
        let mut written: u32 = 0;
        let chunk = data.len().min(u32::MAX as usize) as u32;
        // SAFETY: `handle` is an open Win32 pipe handle and `data` is valid for `chunk` bytes.
        let ok = unsafe {
            WriteFile(
                handle,
                data.as_ptr(),
                chunk,
                &raw mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            return false;
        }
        data = &data[written as usize..];
    }
    true
}

#[cfg(target_os = "windows")]
fn read_exact_pipe(handle: HANDLE, mut buf: &mut [u8]) -> bool {
    while !buf.is_empty() {
        let mut read_bytes: u32 = 0;
        let chunk = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: `handle` is an open Win32 pipe handle and `buf` is valid for `chunk` bytes.
        let ok = unsafe {
            ReadFile(
                handle,
                buf.as_mut_ptr(),
                chunk,
                &raw mut read_bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || read_bytes == 0 {
            return false;
        }
        buf = &mut buf[read_bytes as usize..];
    }
    true
}

#[cfg(target_os = "windows")]
fn read_ack_bounded(handle: HANDLE, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let mut avail: u32 = 0;
        // SAFETY: `handle` is an open Win32 pipe handle; non-blocking peek checks pending ACK bytes.
        let peek_ok = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &raw mut avail,
                std::ptr::null_mut(),
            )
        };
        if peek_ok == 0 {
            return false;
        }
        if avail >= 1 {
            let mut ack = [0u8; 1];
            return read_exact_pipe(handle, &mut ack) && ack[0] == IPC_ACK_BYTE;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Attempts to forward `arg` to an already-running Saker instance.
/// Returns `true` ONLY if a running instance received the full length-prefixed payload and replied ACK
/// within `IPC_ACK_TIMEOUT_MS`.
#[must_use]
pub fn try_forward_to_running_instance(arg: Option<&str>) -> bool {
    #[cfg(target_os = "windows")]
    {
        let payload = arg.unwrap_or("").as_bytes();
        if payload.len() > MAX_IPC_PAYLOAD_BYTES {
            return false;
        }
        let pipe_w = pipe_name_w();
        // SAFETY: `pipe_w` is NUL-terminated UTF-16; CreateFileW returns INVALID_HANDLE_VALUE if no server exists.
        let handle = unsafe {
            CreateFileW(
                pipe_w.as_ptr(),
                FILE_GENERIC_READ | FILE_GENERIC_WRITE,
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
        // SAFETY: Grant foreground activation permission (`ASFW_ANY = u32::MAX`) to the running Saker instance.
        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
        }
        let len_hdr = (payload.len() as u32).to_le_bytes();
        let delivered = write_all_pipe(handle, &len_hdr) && write_all_pipe(handle, payload) && {
            // SAFETY: `handle` is a valid connected duplex pipe handle.
            unsafe {
                let _ = FlushFileBuffers(handle);
            }
            read_ack_bounded(handle, std::time::Duration::from_millis(IPC_ACK_TIMEOUT_MS))
        };
        // SAFETY: Close the client pipe handle cleanly on both success and failure.
        unsafe {
            CloseHandle(handle);
        }
        delivered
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
                let pipe_w = pipe_name_w();
                // Create the single exclusive server pipe instance ONCE with
                // `FILE_FLAG_FIRST_PIPE_INSTANCE | PIPE_REJECT_REMOTE_CLIENTS` and reuse it across
                // `ConnectNamedPipe` -> `DisconnectNamedPipe` cycles so no gap ever exists for
                // another local process to squat the pipe name between connections.
                let mut pipe = INVALID_HANDLE_VALUE;
                for _ in 0..8 {
                    // SAFETY: `pipe_w` is NUL-terminated UTF-16; local-only single-instance pipe.
                    let candidate = unsafe {
                        CreateNamedPipeW(
                            pipe_w.as_ptr(),
                            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                            PIPE_TYPE_BYTE
                                | PIPE_READMODE_BYTE
                                | PIPE_WAIT
                                | PIPE_REJECT_REMOTE_CLIENTS,
                            1,
                            4096,
                            4096,
                            0,
                            std::ptr::null(),
                        )
                    };
                    if candidate != INVALID_HANDLE_VALUE && !candidate.is_null() {
                        pipe = candidate;
                        break;
                    }
                    thread::sleep(std::time::Duration::from_millis(250));
                }
                if pipe == INVALID_HANDLE_VALUE || pipe.is_null() {
                    return;
                }

                loop {
                    // SAFETY: `pipe` is our owned named pipe handle; `ERROR_PIPE_CONNECTED` means
                    // a client connected between `CreateNamedPipeW`/`DisconnectNamedPipe` and now.
                    let connected = unsafe {
                        ConnectNamedPipe(pipe, std::ptr::null_mut()) != 0
                            || GetLastError() == ERROR_PIPE_CONNECTED
                    };
                    if !connected {
                        // SAFETY: Reset pipe state before waiting for next client.
                        unsafe {
                            let _ = DisconnectNamedPipe(pipe);
                        }
                        thread::sleep(std::time::Duration::from_millis(50));
                        continue;
                    }

                    let mut len_hdr = [0u8; 4];
                    let received = if read_exact_pipe(pipe, &mut len_hdr) {
                        let msg_len = u32::from_le_bytes(len_hdr) as usize;
                        if msg_len <= MAX_IPC_PAYLOAD_BYTES {
                            let mut payload = vec![0u8; msg_len];
                            if read_exact_pipe(pipe, &mut payload) {
                                Some(String::from_utf8_lossy(&payload).trim().to_string())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    let mut should_break = false;
                    if let Some(msg) = received {
                        if tx.send_blocking(msg).is_ok() {
                            let _ = write_all_pipe(pipe, &[IPC_ACK_BYTE]);
                            // SAFETY: Flush ACK before disconnecting client.
                            unsafe {
                                let _ = FlushFileBuffers(pipe);
                            }
                        } else {
                            should_break = true;
                        }
                    }

                    // SAFETY: Disconnect the current client while retaining ownership of `pipe`.
                    unsafe {
                        let _ = DisconnectNamedPipe(pipe);
                    }

                    if should_break {
                        break;
                    }
                }
                // SAFETY: Final teardown when the UI channel closes.
                unsafe {
                    CloseHandle(pipe);
                }
            });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = tx;
    }
}
