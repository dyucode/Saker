//! Cache-line-aligned lock-free SPSC ring buffers and zero-heap-allocation stack formatters.
//!
//! Sprint 3 Rust Systems Primitives:
//! - [`CachePadded<T>`]: 64-byte alignment wrapper eliminating MESI cache-line false sharing.
//! - [`SpscRing<T, N>`]: Wait-free single-producer single-consumer ring buffer (`0` `Mutex`,
//!   `0` heap allocations after initialization, deterministic `Drop` of in-flight items).
//! - [`TelemetryRing<N>`]: Writer-serialized seqlock circular float buffer for real-time
//!   `Stats for Nerds` sparklines (`0` heap allocations, wait-free seqlock chronological reads).
//! - [`InlineStr<CAP>`] & [`format_timestamp_stack`]: Pure integer stack timestamp formatting
//!   (`01:23:45` / `-04:55`) performing zero `malloc`/`free` syscalls on the 165Hz UI frame loop.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

struct RoleGuard<'a>(&'a AtomicBool);

impl Drop for RoleGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Aligns `T` to a CPU cache line boundary (`128` bytes on `aarch64` / Apple Silicon / Snapdragon X,
/// `64` bytes on `x86_64`) so adjacent atomic cursors never suffer MESI false sharing.
#[cfg_attr(target_arch = "aarch64", repr(align(128)))]
#[cfg_attr(not(target_arch = "aarch64"), repr(align(64)))]
#[derive(Debug, Default)]
pub struct CachePadded<T>(pub T);

impl<T> CachePadded<T> {
    #[inline]
    pub const fn new(val: T) -> Self {
        Self(val)
    }
}

impl<T> Deref for CachePadded<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Wait-free Single-Producer Single-Consumer (SPSC) bounded ring buffer.
///
/// `N` MUST be a power of two `>= 2`. Usable capacity is `N - 1` elements.
/// Producer (`try_push`) and Consumer (`try_pop`) touch separate 64-byte cache lines.
pub struct SpscRing<T, const N: usize> {
    head: CachePadded<AtomicUsize>,
    prod_busy: CachePadded<AtomicBool>,
    tail: CachePadded<AtomicUsize>,
    cons_busy: CachePadded<AtomicBool>,
    buffer: [UnsafeCell<MaybeUninit<T>>; N],
}

// SAFETY: `SpscRing` transfers ownership of `T: Send` across producer and consumer threads via
// Acquire/Release atomic ordering on `head` and `tail`.
unsafe impl<T: Send, const N: usize> Send for SpscRing<T, N> {}
// SAFETY: Runtime `prod_busy` and `cons_busy` atomic role guards enforce exclusive producer access
// to `head`/uncommitted slots and exclusive consumer access to `tail`/committed slots even across
// concurrent `&self` callers or reentrant `try_pop_if` predicates.
unsafe impl<T: Send, const N: usize> Sync for SpscRing<T, N> {}

impl<T, const N: usize> Default for SpscRing<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const N: usize> SpscRing<T, N> {
    const MASK: usize = {
        assert!(
            N >= 2 && N.is_power_of_two(),
            "SpscRing capacity N must be a power of two >= 2"
        );
        N - 1
    };

    #[must_use]
    pub const fn new() -> Self {
        let _ = Self::MASK;
        Self {
            head: CachePadded::new(AtomicUsize::new(0)),
            prod_busy: CachePadded::new(AtomicBool::new(false)),
            tail: CachePadded::new(AtomicUsize::new(0)),
            cons_busy: CachePadded::new(AtomicBool::new(false)),
            buffer: [const { UnsafeCell::new(MaybeUninit::uninit()) }; N],
        }
    }

    /// Heap-allocates an empty `SpscRing` directly without placing the large buffer array on the
    /// thread stack (prevents stack overflow on 1 MiB Windows thread stacks).
    #[must_use]
    pub fn new_boxed() -> Box<Self> {
        let _ = Self::MASK;
        let mut uninit = Box::<Self>::new_uninit();
        let ptr = uninit.as_mut_ptr();
        // SAFETY: `ptr` points to freshly heap-allocated `Self`; atomic cursor/guard fields are
        // initialized, and `buffer` contains `UnsafeCell<MaybeUninit<T>>` read only after write.
        unsafe {
            std::ptr::addr_of_mut!((*ptr).head).write(CachePadded::new(AtomicUsize::new(0)));
            std::ptr::addr_of_mut!((*ptr).prod_busy)
                .write(CachePadded::new(AtomicBool::new(false)));
            std::ptr::addr_of_mut!((*ptr).tail).write(CachePadded::new(AtomicUsize::new(0)));
            std::ptr::addr_of_mut!((*ptr).cons_busy)
                .write(CachePadded::new(AtomicBool::new(false)));
            uninit.assume_init()
        }
    }

    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.head
            .load(Ordering::Acquire)
            .wrapping_sub(self.tail.load(Ordering::Acquire))
    }

    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Enqueues `value` without locks or heap allocation. Returns `Err(value)` if the ring is full.
    ///
    /// Contract: Must be called by at most one producer thread concurrently.
    #[inline]
    pub fn try_push(&self, value: T) -> Result<(), T> {
        if self.prod_busy.swap(true, Ordering::Acquire) {
            return Err(value);
        }
        let _prod_guard = RoleGuard(&self.prod_busy);
        let head = self.head.load(Ordering::Relaxed);
        let next = head.wrapping_add(1);
        let tail = self.tail.load(Ordering::Acquire);
        if next.wrapping_sub(tail) >= N {
            return Err(value);
        }
        let slot_idx = head & Self::MASK;
        // SAFETY: `_prod_guard` guarantees exclusive producer access, `next - tail < N` guarantees
        // `slot_idx` is unoccupied, and `Acquire` on `tail` orders after any prior consumer read.
        unsafe {
            (*self.buffer[slot_idx].get()).write(value);
        }
        self.head.store(next, Ordering::Release);
        Ok(())
    }

    /// Bulk-enqueues as many elements from `items` as fit in the ring using **1 single `Acquire` load**
    /// of `tail` and **1 single `Release` store** of `head` (`0` per-element atomic barriers!).
    #[inline]
    pub fn push_slice(&self, items: &[T]) -> usize
    where
        T: Copy,
    {
        if items.is_empty() || self.prod_busy.swap(true, Ordering::Acquire) {
            return 0;
        }
        let _prod_guard = RoleGuard(&self.prod_busy);
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        let used = head.wrapping_sub(tail);
        let free = (N - 1).saturating_sub(used);
        let count = items.len().min(free);
        if count == 0 {
            return 0;
        }
        for (i, &val) in items[..count].iter().enumerate() {
            let slot_idx = head.wrapping_add(i) & Self::MASK;
            // SAFETY: `_prod_guard` guarantees exclusive producer access and `count <= free` ensures
            // `[head .. head + count)` is disjoint from active consumer slots `[tail .. head)`.
            unsafe {
                (*self.buffer[slot_idx].get()).write(val);
            }
        }
        self.head.store(head.wrapping_add(count), Ordering::Release);
        count
    }

    /// Dequeues the oldest element without locks or heap allocation.
    #[inline]
    pub fn try_pop(&self) -> Option<T> {
        if self.cons_busy.swap(true, Ordering::Acquire) {
            return None;
        }
        let _cons_guard = RoleGuard(&self.cons_busy);
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail == head {
            return None;
        }
        let slot_idx = tail & Self::MASK;
        // SAFETY: `_cons_guard` guarantees exclusive consumer access, and `tail != head` with
        // `Acquire` on `head` guarantees `buffer[slot_idx]` holds an initialized `T`.
        let val = unsafe { (*self.buffer[slot_idx].get()).assume_init_read() };
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(val)
    }

    /// Peeks the oldest element and dequeues it ONLY if `pred(&val)` returns `true`.
    /// When `pred` returns `false`, the element stays untouched at the head of the ring.
    #[inline]
    pub fn try_pop_if(&self, pred: impl FnOnce(&T) -> bool) -> Option<T> {
        if self.cons_busy.swap(true, Ordering::Acquire) {
            return None;
        }
        let _cons_guard = RoleGuard(&self.cons_busy);
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail == head {
            return None;
        }
        let slot_idx = tail & Self::MASK;
        // SAFETY: `_cons_guard` remains held across `pred(slot_ref)` so reentrant or concurrent
        // consumer calls return `None` cleanly without aliasing or double-reading `buffer[slot_idx]`.
        unsafe {
            let slot_ref = (*self.buffer[slot_idx].get()).assume_init_ref();
            if !pred(slot_ref) {
                return None;
            }
            let val = (*self.buffer[slot_idx].get()).assume_init_read();
            self.tail.store(tail.wrapping_add(1), Ordering::Release);
            Some(val)
        }
    }
}

/// Returns `true` if `frame_epoch` is strictly ahead of `target_epoch` in modular `u32` order
/// (i.e., a pre-buffered frame belonging to an upcoming unpublished epoch).
#[inline]
#[must_use]
pub const fn is_epoch_newer(frame_epoch: u32, target_epoch: u32) -> bool {
    let diff = frame_epoch.wrapping_sub(target_epoch);
    diff != 0 && diff < 0x8000_0000
}

impl<T, const N: usize> Drop for SpscRing<T, N> {
    fn drop(&mut self) {
        let head = *self.head.0.get_mut();
        let mut tail = *self.tail.0.get_mut();
        while tail != head {
            let slot_idx = tail & Self::MASK;
            // SAFETY: Exclusive `&mut self` access in `Drop`; every slot in `tail..head` holds an initialized `T`.
            unsafe {
                self.buffer[slot_idx].get_mut().assume_init_drop();
            }
            tail = tail.wrapping_add(1);
        }
    }
}

/// Writer-serialized seqlock circular float telemetry ring (`0` heap allocations, wait-free reader).
///
/// Designed for real-time `Stats for Nerds` sparklines (bitrate, demuxer buffer health, A-V sync jitter).
pub struct TelemetryRing<const N: usize> {
    write_busy: CachePadded<AtomicBool>,
    seq: CachePadded<AtomicUsize>,
    write_count: CachePadded<AtomicUsize>,
    samples: [AtomicU32; N],
}

impl<const N: usize> Default for TelemetryRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> TelemetryRing<N> {
    const MASK: usize = {
        assert!(
            N >= 2 && N.is_power_of_two(),
            "TelemetryRing capacity N must be a power of two >= 2"
        );
        N - 1
    };

    #[must_use]
    pub const fn new() -> Self {
        let _ = Self::MASK;
        Self {
            write_busy: CachePadded::new(AtomicBool::new(false)),
            seq: CachePadded::new(AtomicUsize::new(0)),
            write_count: CachePadded::new(AtomicUsize::new(0)),
            samples: [const { AtomicU32::new(0) }; N],
        }
    }

    #[inline]
    pub fn push(&self, value: f32) {
        let clean = if value.is_finite() { value } else { 0.0 };
        while self
            .write_busy
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
        let _wg = RoleGuard(&self.write_busy);
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Release);
        let idx = self.write_count.load(Ordering::Relaxed);
        self.samples[idx & Self::MASK].store(clean.to_bits(), Ordering::Release);
        self.write_count
            .store(idx.wrapping_add(1), Ordering::Release);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    #[inline]
    pub fn reset(&self) {
        while self
            .write_busy
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
        let _wg = RoleGuard(&self.write_busy);
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Release);
        for slot in &self.samples {
            slot.store(0, Ordering::Release);
        }
        self.write_count.store(0, Ordering::Release);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    /// Copies up to `N` chronological samples (oldest -> newest) into a caller-owned stack slice.
    /// Returns the number of valid samples copied (`0..=N`), performing **0 heap allocations**.
    /// Uses a full seqlock sequence check so `ARMv8` readers never observe overwritten or partially reset slots.
    #[inline]
    pub fn copy_chronological(&self, out: &mut [f32; N]) -> usize {
        for _ in 0..8 {
            let s1 = self.seq.load(Ordering::Acquire);
            if (s1 & 1) != 0 {
                std::hint::spin_loop();
                continue;
            }
            let total = self.write_count.load(Ordering::Acquire);
            let count = total.min(N);
            let start = total.saturating_sub(count);
            for (dst_idx, seq) in (start..start + count).enumerate() {
                out[dst_idx] =
                    f32::from_bits(self.samples[seq & Self::MASK].load(Ordering::Acquire));
            }
            let s2 = self.seq.load(Ordering::Acquire);
            if s1 == s2 {
                return count;
            }
            std::hint::spin_loop();
        }
        out.fill(0.0);
        0
    }
}

/// Stack-allocated UTF-8 micro-string (`0` heap allocations, `Copy` value semantics).
#[derive(Clone, Copy)]
pub struct InlineStr<const CAP: usize> {
    buf: [u8; CAP],
    len: u8,
}

impl<const CAP: usize> Default for InlineStr<CAP> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const CAP: usize> InlineStr<CAP> {
    const MAX_CAP_CHECK: () = assert!(
        CAP <= u8::MAX as usize,
        "InlineStr CAP must be <= 255 bytes to fit in len: u8"
    );

    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        let () = Self::MAX_CAP_CHECK;
        Self {
            buf: [0_u8; CAP],
            len: 0,
        }
    }

    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        let () = Self::MAX_CAP_CHECK;
        let n = (self.len as usize).min(CAP);
        // SAFETY: `MAX_CAP_CHECK` guarantees `CAP <= 255`, and constructors only push complete UTF-8 codepoints.
        unsafe { std::str::from_utf8_unchecked(&self.buf[..n]) }
    }

    #[inline]
    pub fn push_str(&mut self, s: &str) {
        let () = Self::MAX_CAP_CHECK;
        let mut idx = self.len as usize;
        for ch in s.chars() {
            let mut tmp = [0_u8; 4];
            let enc = ch.encode_utf8(&mut tmp).as_bytes();
            if idx + enc.len() > CAP {
                break;
            }
            self.buf[idx..idx + enc.len()].copy_from_slice(enc);
            idx += enc.len();
        }
        self.len = idx as u8;
    }

    #[inline]
    fn push_ascii(&mut self, b: u8) {
        let idx = self.len as usize;
        if idx < CAP {
            self.buf[idx] = b;
            self.len += 1;
        }
    }

    #[inline]
    fn push_2digits(&mut self, v: u64) {
        let tens = ((v / 10) % 10) as u8;
        let ones = (v % 10) as u8;
        self.push_ascii(b'0' + tens);
        self.push_ascii(b'0' + ones);
    }

    #[inline]
    pub fn push_u64(&mut self, mut v: u64) {
        if v == 0 {
            self.push_ascii(b'0');
            return;
        }
        let mut tmp = [0_u8; 20];
        let mut n = 0_usize;
        while v > 0 {
            tmp[n] = b'0' + (v % 10) as u8;
            v /= 10;
            n += 1;
        }
        while n > 0 {
            n -= 1;
            self.push_ascii(tmp[n]);
        }
    }

    /// Formats a non-negative finite number with 1 or 2 decimal places purely via integer math.
    #[inline]
    pub fn push_fixed(&mut self, val: f64, decimals: u8) {
        let clamped = if val.is_finite() && val > 0.0 {
            val
        } else {
            0.0
        };
        match decimals {
            0 => self.push_u64(clamped.round() as u64),
            1 => {
                let scaled = (clamped * 10.0).round() as u64;
                self.push_u64(scaled / 10);
                self.push_ascii(b'.');
                self.push_ascii(b'0' + (scaled % 10) as u8);
            }
            _ => {
                let scaled = (clamped * 100.0).round() as u64;
                self.push_u64(scaled / 100);
                self.push_ascii(b'.');
                self.push_2digits(scaled % 100);
            }
        }
    }
}

impl<const CAP: usize> Deref for InlineStr<CAP> {
    type Target = str;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl<const CAP: usize> From<InlineStr<CAP>> for gpui::SharedString {
    #[inline]
    fn from(s: InlineStr<CAP>) -> Self {
        let arc: std::sync::Arc<str> = std::sync::Arc::from(s.as_str());
        Self::from(arc)
    }
}

/// Formats playback timestamps (`0:06`, `12:34`, `1:02:09`, `-04:55`) completely on the stack
/// using pure integer division — **0 `malloc`/`free` syscalls, 0 `std::fmt` overhead**.
#[inline]
#[must_use]
pub fn format_timestamp_stack(
    secs: f64,
    negative_prefix: bool,
    pad_minutes: bool,
) -> InlineStr<16> {
    let mut out = InlineStr::<16>::new();
    if negative_prefix {
        out.push_ascii(b'-');
    }
    let total = if secs.is_finite() && secs > 0.0 {
        secs.floor() as u64
    } else {
        0
    };
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        out.push_u64(h);
        out.push_ascii(b':');
        out.push_2digits(m);
        out.push_ascii(b':');
        out.push_2digits(s);
    } else {
        if pad_minutes {
            out.push_2digits(m);
        } else {
            out.push_u64(m);
        }
        out.push_ascii(b':');
        out.push_2digits(s);
    }
    out
}

/// Returns a `gpui::SharedString` timestamp with thread-local per-second memoization:
/// across a 165Hz UI render loop, 164 of every 165 frames hit the memoized integer second and
/// perform **0 heap allocations**!
#[must_use]
pub fn format_timestamp_shared(
    secs: f64,
    negative_prefix: bool,
    pad_minutes: bool,
) -> gpui::SharedString {
    use std::cell::RefCell;

    const SLOTS: usize = 4;
    thread_local! {
        static CACHE: RefCell<[(u64, gpui::SharedString); SLOTS]> = const {
            RefCell::new([
                (u64::MAX, gpui::SharedString::new_static("")),
                (u64::MAX, gpui::SharedString::new_static("")),
                (u64::MAX, gpui::SharedString::new_static("")),
                (u64::MAX, gpui::SharedString::new_static("")),
            ])
        };
    }

    let total = if secs.is_finite() && secs > 0.0 {
        secs.floor() as u64
    } else {
        0
    };
    let slot = (usize::from(negative_prefix) << 1) | usize::from(pad_minutes);
    let key = (total << 2) | (slot as u64);

    CACHE.with(|cell| {
        let mut arr = cell.borrow_mut();
        if arr[slot].0 == key {
            return arr[slot].1.clone();
        }
        let shared =
            gpui::SharedString::from(format_timestamp_stack(secs, negative_prefix, pad_minutes));
        arr[slot] = (key, shared.clone());
        shared
    })
}

/// Zero-allocation static/stack formatter for playback speed badges (`0.5×`, `1.2×`, `1.5×`, `2.0×`, …).
#[must_use]
pub fn format_speed_shared(val: f64) -> gpui::SharedString {
    let hundredths = (val * 100.0).round() as i32;
    let static_hit = match hundredths {
        25 => Some("0.25×"),
        50 => Some("0.5×"),
        75 => Some("0.75×"),
        80 => Some("0.8×"),
        100 => Some("1.0×"),
        120 => Some("1.2×"),
        125 => Some("1.25×"),
        150 => Some("1.5×"),
        175 => Some("1.75×"),
        200 => Some("2.0×"),
        250 => Some("2.5×"),
        300 => Some("3.0×"),
        400 => Some("4.0×"),
        _ => None,
    };
    if let Some(s) = static_hit {
        return gpui::SharedString::new_static(s);
    }
    let mut out = InlineStr::<16>::new();
    if ((val * 10.0).round() - val * 10.0).abs() < 0.05 {
        out.push_fixed(val, 1);
    } else {
        out.push_fixed(val, 2);
    }
    out.push_str("×");
    gpui::SharedString::from(out)
}

/// Stack-formats an integer metric + unit suffix (e.g., `"42800 Kbps"`, `"128 KB/s"`) without `std::fmt`.
#[inline]
#[must_use]
pub fn format_u64_unit_stack(val: u64, unit: &str) -> InlineStr<24> {
    let mut out = InlineStr::<24>::new();
    out.push_u64(val);
    out.push_str(unit);
    out
}

/// Stack-formats a 2-decimal-place second metric (e.g., `"12.45 s"`) without `std::fmt`.
#[inline]
#[must_use]
pub fn format_secs_2dp_stack(val: f64) -> InlineStr<24> {
    let mut out = InlineStr::<24>::new();
    out.push_fixed(val, 2);
    out.push_str(" s");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn test_cache_padded_alignment_prevents_false_sharing() -> Result<(), &'static str> {
        if std::mem::align_of::<CachePadded<AtomicUsize>>() < 64 {
            return Err("CachePadded must align to >= 64 bytes");
        }
        let ring: SpscRing<u64, 16> = SpscRing::new();
        let head_addr = (&raw const ring.head) as usize;
        let tail_addr = (&raw const ring.tail) as usize;
        if head_addr.abs_diff(tail_addr) < 64 {
            return Err("SpscRing head and tail must occupy distinct 64-byte cache lines");
        }
        Ok(())
    }

    #[test]
    fn test_spsc_ring_wraparound_and_drop_safety() -> Result<(), &'static str> {
        let ring = Arc::new(SpscRing::<Arc<u32>, 8>::new());
        let item_ref = Arc::new(42_u32);

        // Push up to N - 1 = 7 items; 8th push must return Err without leaking
        for _ in 0..7 {
            if ring.try_push(item_ref.clone()).is_err() {
                return Err("expected push within N-1 capacity to succeed");
            }
        }
        if ring.try_push(item_ref.clone()).is_ok() {
            return Err("expected 8th push on N=8 ring to report full");
        }

        // Cross-thread wraparound stress (2000 items across N=8 slots)
        for _ in 0..7 {
            let _ = ring.try_pop();
        }
        let prod = ring.clone();
        let handle = std::thread::spawn(move || {
            for i in 0..2000_u32 {
                let mut val = Arc::new(i);
                loop {
                    match prod.try_push(val) {
                        Ok(()) => break,
                        Err(returned) => {
                            val = returned;
                            std::hint::spin_loop();
                        }
                    }
                }
            }
        });

        for expected in 0..2000_u32 {
            let got = loop {
                if let Some(v) = ring.try_pop() {
                    break v;
                }
                std::hint::spin_loop();
            };
            if *got != expected {
                return Err("SPSC FIFO order violated under wraparound");
            }
        }
        let _ = handle.join();

        // Verify Drop reclaims unpopped Arc items cleanly
        {
            let drop_ring = SpscRing::<Arc<u32>, 4>::new();
            let _ = drop_ring.try_push(item_ref.clone());
            let _ = drop_ring.try_push(item_ref.clone());
            if Arc::strong_count(&item_ref) != 3 {
                return Err("unexpected Arc strong count before SpscRing drop");
            }
        }
        if Arc::strong_count(&item_ref) != 1 {
            return Err("SpscRing::drop leaked in-flight elements");
        }
        Ok(())
    }

    #[test]
    fn test_telemetry_ring_and_stack_timestamp_formatting() -> Result<(), &'static str> {
        let tr = TelemetryRing::<4>::new();
        for s in [10.0, 20.0, 30.0, 40.0, 50.0, 60.0] {
            tr.push(s);
        }
        let mut out = [0.0_f32; 4];
        let n = tr.copy_chronological(&mut out);
        if n != 4 || (out[0] - 30.0).abs() > 0.01 || (out[3] - 60.0).abs() > 0.01 {
            return Err("TelemetryRing chronological window mismatch");
        }

        if format_timestamp_stack(6.4, false, false).as_str() != "0:06" {
            return Err("unpadded short timestamp mismatch");
        }
        if format_timestamp_stack(65.9, false, true).as_str() != "01:05" {
            return Err("padded minute timestamp mismatch");
        }
        if format_timestamp_stack(3729.0, false, true).as_str() != "1:02:09" {
            return Err("hour timestamp mismatch");
        }
        if format_timestamp_stack(295.0, true, true).as_str() != "-04:55" {
            return Err("negative remaining timestamp mismatch");
        }
        if format_speed_shared(1.5).as_ref() != "1.5×"
            || format_speed_shared(1.25).as_ref() != "1.25×"
            || format_speed_shared(1.33).as_ref() != "1.33×"
        {
            return Err("format_speed_shared mismatch");
        }
        if format_u64_unit_stack(42800, " Kbps").as_str() != "42800 Kbps"
            || format_secs_2dp_stack(3.05).as_str() != "3.05 s"
        {
            return Err("stack metric formatter mismatch");
        }
        Ok(())
    }

    #[test]
    fn test_spsc_ring_bulk_push_slice_wraparound() -> Result<(), &'static str> {
        let ring = SpscRing::<u32, 8>::new(); // usable capacity = 7
        let n1 = ring.push_slice(&[10, 20, 30, 40, 50]);
        if n1 != 5 {
            return Err("expected 5 items pushed");
        }
        for expected in [10, 20, 30] {
            if ring.try_pop() != Some(expected) {
                return Err("FIFO mismatch before wrap");
            }
        }
        // 2 items remain (`40, 50`), free = 5; pushing 6 items must wrap around & enqueue 5
        let n2 = ring.push_slice(&[60, 70, 80, 90, 100, 110]);
        if n2 != 5 {
            return Err("expected 5 items pushed across wraparound boundary");
        }
        for expected in [40, 50, 60, 70, 80, 90, 100] {
            if ring.try_pop() != Some(expected) {
                return Err("FIFO mismatch after wraparound push_slice");
            }
        }
        if ring.try_pop().is_some() {
            return Err("ring should be empty after draining all pushed items");
        }
        Ok(())
    }

    #[test]
    fn test_spsc_ring_reentrant_consumer_guard_prevents_double_pop() -> Result<(), &'static str> {
        let ring = SpscRing::<Arc<u32>, 4>::new();
        let val = Arc::new(99_u32);
        if ring.try_push(val.clone()).is_err() {
            return Err("initial push failed");
        }
        let popped = ring.try_pop_if(|_| {
            // Reentrant `try_pop` inside predicate must be rejected safely by `cons_busy`!
            ring.try_pop().is_none()
        });
        if popped.as_deref() != Some(&99) || Arc::strong_count(&val) != 2 {
            return Err("reentrant try_pop_if failed or corrupted Arc reference count");
        }
        drop(popped);
        if Arc::strong_count(&val) != 1 {
            return Err("Arc strong count should return to 1 after drop");
        }
        Ok(())
    }
}
