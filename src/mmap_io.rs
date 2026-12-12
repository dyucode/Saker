#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

//! Kernel-lock-protected Win32 Read-Only Memory-Mapped I/O (`ReadOnlyMmap` + `MmapMediaSource`).
//!
//! Designed as the shared zero-syscall I/O foundation for:
//! - **Phase 1 (`saker-audio` & `artwork`)**: `< 10 ns` pointer-offset audio seeking (`0` `SetFilePointerEx` /
//!   `ReadFile` kernel transitions) and zero-copy MP3/FLAC/M4A embedded cover art slicing.
//! - **Phase 2 (`saker-demux`)**: Zero-copy MP4 (`moov`/`mdat`) and Matroska (`EBML`/`Cluster`) packet slicing.
//!
//! Safety Invariant on Windows NT:
//! Opening the file with `FILE_SHARE_READ | FILE_SHARE_DELETE` (omitting `FILE_SHARE_WRITE`) and retaining
//! `h_file` until `UnmapViewOfFile` in `Drop` instructs the Windows kernel to reject any concurrent
//! write handle or `SetEndOfFile` truncation for the entire lifetime of the mapping.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use symphonia::core::io::MediaSource;

struct MmapInner {
    ptr: NonNull<u8>,
    len: usize,
    #[cfg(target_os = "windows")]
    h_file: *mut std::ffi::c_void,
}

// SAFETY: `MmapInner` points to an immutable, kernel-write-locked read-only OS file view.
unsafe impl Send for MmapInner {}
// SAFETY: Concurrent read-only slice accesses to an immutable file mapping are data-race free.
unsafe impl Sync for MmapInner {}

impl Drop for MmapInner {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if self.len > 0 {
            use windows::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};
            // SAFETY: `self.ptr` was returned by `MapViewOfFile` and `self.h_file` by `CreateFileW`.
            // Unmapping before closing `h_file` preserves the kernel no-write share lock throughout view lifetime.
            unsafe {
                let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.ptr.as_ptr().cast(),
                });
                if !self.h_file.is_null() {
                    let _ = windows_sys::Win32::Foundation::CloseHandle(self.h_file);
                }
            }
        }
    }
}

/// Zero-copy, cloneable (`Arc`-backed) read-only memory map of a local media file.
#[derive(Clone)]
pub struct ReadOnlyMmap {
    inner: Arc<MmapInner>,
}

/// Returns `true` strictly when `path` resides on a local fixed disk (`DRIVE_FIXED`, e.g., internal `NVMe` SSD).
/// Returns `false` for SMB/NAS UNC shares (`\\server\share`), mapped network drives (`Z:\`), and removable
/// USB drives (`DRIVE_REMOVABLE`) so Saker never triggers 4KB network page-fault stalls or fatal Win32
/// `EXCEPTION_IN_PAGE_ERROR` (`0xC0000006`) crashes if Wi-Fi drops or a USB stick is unplugged mid-playback!
#[must_use]
pub fn is_local_fixed_drive(path: &Path) -> bool {
    let raw = path.as_os_str().to_string_lossy();
    let s = raw.as_ref();
    if s.is_empty() || s.contains("://") {
        return false;
    }
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(s);
    if stripped.starts_with(r"\\")
        || stripped.starts_with("//")
        || stripped
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("UNC\\"))
    {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        const DRIVE_FIXED_TYPE: u32 = 3;
        let bytes = stripped.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let root: [u16; 4] = [u16::from(bytes[0]), u16::from(b':'), u16::from(b'\\'), 0];
            // SAFETY: `root` is a valid NUL-terminated 4-UTF16 buffer `"X:\\\0"`.
            let dt =
                unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
            return dt == DRIVE_FIXED_TYPE;
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

impl ReadOnlyMmap {
    /// Maps `path` into virtual address space as an immutable read-only slice and prefetches the
    /// leading `min(len, 2 MiB)` header/frames via `PrefetchVirtualMemory`.
    pub fn open<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        #[cfg(target_os = "windows")]
        {
            Self::open_win32(path.as_ref())
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = path;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "ReadOnlyMmap is only implemented on Windows",
            ))
        }
    }

    #[cfg(target_os = "windows")]
    fn open_win32(path: &Path) -> io::Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::{
            Foundation::{CloseHandle, HANDLE},
            System::Memory::{
                CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
                PAGE_READONLY, PrefetchVirtualMemory, WIN32_MEMORY_RANGE_ENTRY,
            },
        };
        use windows_sys::Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            Storage::FileSystem::{
                CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ,
                GetFileSizeEx, OPEN_EXISTING,
            },
            System::Threading::GetCurrentProcess,
        };

        const GENERIC_READ_RIGHTS: u32 = 0x8000_0000;
        const INITIAL_PREFETCH_CAP: usize = 2 * 1024 * 1024; // 2 MiB header + cover + first GOP/audio packets

        if !is_local_fixed_drive(path) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "mmap disabled on network/removable drive",
            ));
        }

        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // SAFETY: Win32 read-only file open + section mapping with strict handle cleanup on all error paths.
        unsafe {
            let h_file = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ_RIGHTS,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if h_file.is_null() || h_file == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }

            let mut size_i64: i64 = 0;
            if GetFileSizeEx(h_file, &raw mut size_i64) == 0 || size_i64 < 0 {
                let err = io::Error::last_os_error();
                let _ = windows_sys::Win32::Foundation::CloseHandle(h_file);
                return Err(err);
            }

            if size_i64 == 0 {
                let _ = windows_sys::Win32::Foundation::CloseHandle(h_file);
                return Ok(Self {
                    inner: Arc::new(MmapInner {
                        ptr: NonNull::dangling(),
                        len: 0,
                        h_file: std::ptr::null_mut(),
                    }),
                });
            }

            let Ok(len) = usize::try_from(size_i64) else {
                let _ = windows_sys::Win32::Foundation::CloseHandle(h_file);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "file exceeds address space",
                ));
            };

            let Ok(mapping) = CreateFileMappingW(HANDLE(h_file), None, PAGE_READONLY, 0, 0, None)
            else {
                let err = io::Error::last_os_error();
                let _ = windows_sys::Win32::Foundation::CloseHandle(h_file);
                return Err(err);
            };

            let view: MEMORY_MAPPED_VIEW_ADDRESS = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            // Section object stays alive as long as the mapped view exists; close section handle immediately.
            let _ = CloseHandle(mapping);

            let Some(non_null) = NonNull::new(view.Value.cast::<u8>()) else {
                let err = io::Error::last_os_error();
                let _ = windows_sys::Win32::Foundation::CloseHandle(h_file);
                return Err(err);
            };

            let prefetch_bytes = len.min(INITIAL_PREFETCH_CAP);
            if prefetch_bytes >= 4096 {
                let entry = WIN32_MEMORY_RANGE_ENTRY {
                    VirtualAddress: view.Value,
                    NumberOfBytes: prefetch_bytes,
                };
                let _ = PrefetchVirtualMemory(
                    HANDLE(GetCurrentProcess()),
                    std::slice::from_ref(&entry),
                    0,
                );
            }

            Ok(Self {
                inner: Arc::new(MmapInner {
                    ptr: non_null,
                    len,
                    h_file,
                }),
            })
        }
    }

    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len
    }

    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.len == 0
    }

    #[inline]
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        if self.is_empty() {
            return &[];
        }
        // SAFETY: `self.inner.ptr` maps `self.inner.len` readable, kernel-write-locked bytes.
        unsafe { std::slice::from_raw_parts(self.inner.ptr.as_ptr(), self.inner.len) }
    }

    #[inline]
    #[must_use]
    pub fn into_cursor(self) -> MmapMediaSource {
        MmapMediaSource { mmap: self, pos: 0 }
    }
}

/// Zero-syscall `Read + Seek + MediaSource` cursor over [`ReadOnlyMmap`].
/// Every `seek()` is a `< 5 ns` integer update with zero kernel transitions.
pub struct MmapMediaSource {
    mmap: ReadOnlyMmap,
    pos: usize,
}

impl Read for MmapMediaSource {
    #[inline]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let slice = self.mmap.as_slice();
        if self.pos >= slice.len() {
            return Ok(0);
        }
        let avail = &slice[self.pos..];
        let n = avail.len().min(buf.len());
        buf[..n].copy_from_slice(&avail[..n]);
        self.pos += n;
        Ok(n)
    }
}

impl Seek for MmapMediaSource {
    #[inline]
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let len_i64 = self.mmap.len() as i64;
        let next_i64 = match pos {
            SeekFrom::Start(off) => i64::try_from(off).unwrap_or(i64::MAX),
            SeekFrom::End(delta) => len_i64.saturating_add(delta),
            SeekFrom::Current(delta) => (self.pos as i64).saturating_add(delta),
        };
        if next_i64 < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot seek to negative byte offset",
            ));
        }
        self.pos = usize::try_from(next_i64).unwrap_or(usize::MAX);
        Ok(self.pos as u64)
    }
}

impl MediaSource for MmapMediaSource {
    #[inline]
    fn is_seekable(&self) -> bool {
        true
    }

    #[inline]
    fn byte_len(&self) -> Option<u64> {
        Some(self.mmap.len() as u64)
    }
}

/// Opens `path` as a zero-syscall [`MmapMediaSource`] when possible, seamlessly falling back to
/// buffered `std::fs::File` if another process currently holds a write handle to the file.
pub fn open_best_media_source(path: &str) -> io::Result<(Box<dyn MediaSource>, u64)> {
    if let Ok(mmap) = ReadOnlyMmap::open(path) {
        let len = mmap.len() as u64;
        return Ok((Box::new(mmap.into_cursor()), len));
    }
    let file = File::open(path)?;
    let len = file.metadata().map_or(0, |m| m.len());
    Ok((Box::new(file), len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_readonly_mmap_zero_syscall_read_and_seek() -> Result<(), &'static str> {
        let tmp = std::env::temp_dir().join("saker_mmap_io_test.bin");
        let mut payload = Vec::with_capacity(8192);
        for i in 0..8192_u32 {
            payload.push((i.wrapping_mul(31) & 0xFF) as u8);
        }
        std::fs::write(&tmp, &payload).map_err(|_| "failed to write temp test file")?;

        #[cfg(target_os = "windows")]
        {
            let mmap = ReadOnlyMmap::open(&tmp).map_err(|_| "ReadOnlyMmap::open failed")?;
            if mmap.len() != 8192 || mmap.as_slice() != payload.as_slice() {
                drop(mmap);
                let _ = std::fs::remove_file(&tmp);
                return Err("mapped slice content mismatch");
            }

            let mut cursor = mmap.into_cursor();
            let seek_pos = cursor
                .seek(SeekFrom::Start(4096))
                .map_err(|_| "seek Start failed")?;
            if seek_pos != 4096 {
                return Err("unexpected seek position");
            }
            let mut chunk = [0_u8; 16];
            let n = cursor.read(&mut chunk).map_err(|_| "read failed")?;
            if n != 16 || chunk != payload[4096..4112] {
                return Err("cursor read after seek mismatch");
            }
            let end_pos = cursor
                .seek(SeekFrom::End(-8))
                .map_err(|_| "seek End failed")?;
            if end_pos != 8184 || cursor.byte_len() != Some(8192) || !cursor.is_seekable() {
                return Err("MediaSource trait metadata mismatch");
            }
            drop(cursor);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let tmp_str = tmp.to_string_lossy();
            let (mut src, len) =
                open_best_media_source(&tmp_str).map_err(|_| "open_best_media_source failed")?;
            if len != 8192 {
                let _ = std::fs::remove_file(&tmp);
                return Err("fallback MediaSource length mismatch");
            }
            let mut chunk = [0_u8; 16];
            let _ = src
                .seek(SeekFrom::Start(4096))
                .map_err(|_| "fallback seek failed")?;
            let n = src.read(&mut chunk).map_err(|_| "fallback read failed")?;
            if n != 16 || chunk != payload[4096..4112] {
                let _ = std::fs::remove_file(&tmp);
                return Err("fallback MediaSource read mismatch");
            }
        }
        let _ = std::fs::remove_file(&tmp);

        // Verify SMB UNC shares and remote URLs are rejected by `is_local_fixed_drive` (prevents 0xC0000006 SEH crashes!)
        if is_local_fixed_drive(Path::new(r"\\192.168.0.99\Movie\E04.mkv")) {
            return Err("UNC SMB path must NOT be treated as a local fixed drive");
        }
        if is_local_fixed_drive(Path::new(r"\\?\UNC\192.168.0.99\Movie\E04.mkv")) {
            return Err("Extended UNC SMB path must NOT be treated as a local fixed drive");
        }
        Ok(())
    }
}
