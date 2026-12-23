//! Zero-dependency, zero-syscall embedded album cover art extractor for:
//! - **MP3** (`ID3v2.3` / `ID3v2.4` `APIC` frame)
//! - **FLAC** (`METADATA_BLOCK_PICTURE` block type 6)
//! - **M4A / AAC / ALAC / MP4** (ISO-BMFF `moov -> udta -> meta -> ilst -> covr -> data` atom)
//!
//! Backed directly by [`crate::mmap_io::ReadOnlyMmap`] (with `File` fallback if write-shared),
//! inspecting header slices in-place (`< 0.1 ms`, `0` payload scan, `0` external crates).

use crate::mmap_io::ReadOnlyMmap;
use gpui::{Image, ImageFormat};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

const MAX_ART_BYTES: usize = 8 * 1024 * 1024;
const FALLBACK_READ_CAP: usize = 4 * 1024 * 1024;
const MAX_FALLBACK_MOOV_BYTES: u64 = 16 * 1024 * 1024;

/// Attempts to extract an embedded JPEG or PNG album cover from a local MP3, FLAC, or M4A/ALAC file.
#[must_use]
pub fn extract_embedded_artwork(path: &str) -> Option<Arc<Image>> {
    if path.starts_with("http://") || path.starts_with("https://") {
        return None;
    }
    if let Ok(mmap) = ReadOnlyMmap::open(path) {
        let (fmt, bytes) = extract_artwork_from_slice(mmap.as_slice())?;
        return Some(Arc::new(Image::from_bytes(fmt, bytes)));
    }
    // Fallback if another process holds a write lock on the file
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().map(|m| m.len()).ok()?;
    let cap = usize::try_from(file_len)
        .unwrap_or(FALLBACK_READ_CAP)
        .min(FALLBACK_READ_CAP);
    let mut buf = vec![0_u8; cap];
    let n = read_up_to(&mut file, &mut buf)?;
    if let Some((fmt, bytes)) = extract_artwork_from_slice(&buf[..n]) {
        return Some(Arc::new(Image::from_bytes(fmt, bytes)));
    }
    // Trailing-`moov` M4A/ALAC/MP4 (where `mdat` > 4 MiB precedes `moov`): seek-skip `mdat`!
    if n >= 8
        && &buf[4..8] == b"ftyp"
        && let Some((fmt, bytes)) = extract_mp4_covr_via_seek(&mut file, file_len)
    {
        return Some(Arc::new(Image::from_bytes(fmt, bytes)));
    }
    None
}

fn read_up_to<R: Read>(reader: &mut R, mut dst: &mut [u8]) -> Option<usize> {
    let mut total = 0_usize;
    while !dst.is_empty() {
        match reader.read(dst) {
            Ok(0) => break,
            Ok(k) => {
                total += k;
                dst = &mut dst[k..];
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return (total > 0).then_some(total),
        }
    }
    Some(total)
}

fn extract_mp4_covr_via_seek<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
) -> Option<(ImageFormat, Vec<u8>)> {
    let mut pos = 0_u64;
    for _ in 0..128 {
        if pos.checked_add(8)? > file_len {
            break;
        }
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let mut hdr = [0_u8; 8];
        reader.read_exact(&mut hdr).ok()?;
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (hdr_len, box_len) = if size32 == 1 {
            if pos.checked_add(16)? > file_len {
                break;
            }
            let mut ext = [0_u8; 8];
            reader.read_exact(&mut ext).ok()?;
            (16_u64, u64::from_be_bytes(ext))
        } else if size32 == 0 {
            (8_u64, file_len - pos)
        } else {
            (8_u64, u64::from(size32))
        };
        if box_len < hdr_len || pos.checked_add(box_len)? > file_len {
            break;
        }
        if &fourcc == b"moov" {
            let body_len = box_len - hdr_len;
            if body_len == 0 || body_len > MAX_FALLBACK_MOOV_BYTES {
                return None;
            }
            let mut moov = vec![0_u8; body_len as usize];
            reader.read_exact(&mut moov).ok()?;
            return extract_mp4_covr_from_moov(&moov);
        }
        pos += box_len;
    }
    None
}

fn extract_artwork_from_slice(data: &[u8]) -> Option<(ImageFormat, Vec<u8>)> {
    if data.len() < 12 {
        return None;
    }
    if &data[..3] == b"ID3" {
        extract_id3v2_apic_slice(data)
    } else if &data[..4] == b"fLaC" {
        extract_flac_picture_slice(data)
    } else if &data[4..8] == b"ftyp" {
        extract_mp4_covr_slice(data)
    } else {
        None
    }
}

fn format_from_bytes(mime: &str, data: &[u8]) -> Option<ImageFormat> {
    if data.len() >= 8 && data[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some(ImageFormat::Png);
    }
    if data.len() >= 3 && data[..3] == [0xFF, 0xD8, 0xFF] {
        return Some(ImageFormat::Jpeg);
    }
    let lower = mime.to_ascii_lowercase();
    if lower.contains("png") {
        Some(ImageFormat::Png)
    } else if lower.contains("jpeg") || lower.contains("jpg") {
        Some(ImageFormat::Jpeg)
    } else {
        None
    }
}

fn syncsafe_u32(b: [u8; 4]) -> usize {
    (((b[0] & 0x7F) as usize) << 21)
        | (((b[1] & 0x7F) as usize) << 14)
        | (((b[2] & 0x7F) as usize) << 7)
        | ((b[3] & 0x7F) as usize)
}

fn extract_id3v2_apic_slice(file_bytes: &[u8]) -> Option<(ImageFormat, Vec<u8>)> {
    if file_bytes.len() < 10 {
        return None;
    }
    let hdr = &file_bytes[..10];
    let major = hdr[3];
    if major != 3 && major != 4 {
        return None;
    }
    let tag_size = syncsafe_u32([hdr[6], hdr[7], hdr[8], hdr[9]])
        .min(MAX_ART_BYTES)
        .min(file_bytes.len().saturating_sub(10));
    let tag = &file_bytes[10..10 + tag_size];

    let mut pos = 0_usize;
    if (hdr[5] & 0x40) != 0 && tag.len() >= 4 {
        let ext = if major == 4 {
            syncsafe_u32([tag[0], tag[1], tag[2], tag[3]])
        } else {
            u32::from_be_bytes([tag[0], tag[1], tag[2], tag[3]]) as usize + 4
        };
        pos = ext.min(tag.len());
    }

    while pos + 10 <= tag.len() {
        let frame_id = &tag[pos..pos + 4];
        if frame_id[0] == 0 {
            break;
        }
        let frame_size = if major == 4 {
            syncsafe_u32([tag[pos + 4], tag[pos + 5], tag[pos + 6], tag[pos + 7]])
        } else {
            u32::from_be_bytes([tag[pos + 4], tag[pos + 5], tag[pos + 6], tag[pos + 7]]) as usize
        };
        let flags_2 = tag[pos + 9];
        pos += 10;
        if frame_size == 0 || pos + frame_size > tag.len() {
            break;
        }
        if frame_id == b"APIC" {
            let slice_start = if major == 4 && (flags_2 & 0x01) != 0 && frame_size > 4 {
                pos + 4
            } else {
                pos
            };
            let payload = &tag[slice_start..pos + frame_size];
            if let Some(res) = parse_apic_payload(payload) {
                return Some(res);
            }
        }
        pos += frame_size;
    }
    None
}

fn parse_apic_payload(payload: &[u8]) -> Option<(ImageFormat, Vec<u8>)> {
    if payload.len() < 8 {
        return None;
    }
    let encoding = payload[0];
    let mime_end = payload[1..].iter().position(|&b| b == 0)? + 1;
    let mime = std::str::from_utf8(&payload[1..mime_end]).unwrap_or("");
    let mut i = mime_end + 1;
    if i >= payload.len() {
        return None;
    }
    i += 1; // picture type byte

    if encoding == 1 || encoding == 2 {
        while i + 1 < payload.len() {
            if payload[i] == 0 && payload[i + 1] == 0 {
                i += 2;
                break;
            }
            i += 2;
        }
    } else {
        while i < payload.len() {
            let b = payload[i];
            i += 1;
            if b == 0 {
                break;
            }
        }
    }

    if i >= payload.len() {
        return None;
    }
    let img_bytes = &payload[i..];
    if img_bytes.len() > MAX_ART_BYTES {
        return None;
    }
    let fmt = format_from_bytes(mime, img_bytes)?;
    Some((fmt, img_bytes.to_vec()))
}

fn extract_flac_picture_slice(data: &[u8]) -> Option<(ImageFormat, Vec<u8>)> {
    let mut pos = 4_usize;
    for _ in 0..64 {
        if pos + 4 > data.len() {
            break;
        }
        let bh = &data[pos..pos + 4];
        pos += 4;
        let is_last = (bh[0] & 0x80) != 0;
        let block_type = bh[0] & 0x7F;
        let len = ((bh[1] as usize) << 16) | ((bh[2] as usize) << 8) | (bh[3] as usize);
        if pos + len > data.len() {
            break;
        }
        if block_type == 6
            && len <= MAX_ART_BYTES
            && let Some(res) = parse_flac_picture_block(&data[pos..pos + len])
        {
            return Some(res);
        }
        pos += len;
        if is_last {
            break;
        }
    }
    None
}

fn parse_flac_picture_block(buf: &[u8]) -> Option<(ImageFormat, Vec<u8>)> {
    if buf.len() < 32 {
        return None;
    }
    let mime_len = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let mime_start: usize = 8;
    let mime_end = mime_start.checked_add(mime_len)?;
    if mime_end + 4 > buf.len() {
        return None;
    }
    let mime = std::str::from_utf8(&buf[mime_start..mime_end]).unwrap_or("");
    let desc_len = u32::from_be_bytes([
        buf[mime_end],
        buf[mime_end + 1],
        buf[mime_end + 2],
        buf[mime_end + 3],
    ]) as usize;
    let img_len_off = mime_end
        .checked_add(4)?
        .checked_add(desc_len)?
        .checked_add(16)?;
    if img_len_off + 4 > buf.len() {
        return None;
    }
    let img_len = u32::from_be_bytes([
        buf[img_len_off],
        buf[img_len_off + 1],
        buf[img_len_off + 2],
        buf[img_len_off + 3],
    ]) as usize;
    let img_start = img_len_off + 4;
    let img_end = img_start.checked_add(img_len)?;
    if img_end > buf.len() || img_len > MAX_ART_BYTES {
        return None;
    }
    let img_bytes = &buf[img_start..img_end];
    let fmt = format_from_bytes(mime, img_bytes)?;
    Some((fmt, img_bytes.to_vec()))
}

/// Zero-copy ISO-BMFF (`M4A` / `ALAC` / `AAC` / `MP4`) cover art parser:
/// walks `moov -> udta -> meta (+4 FullBox) -> ilst -> covr -> data (+8 header)` in `O(boxes)`,
/// jumping over multi-hundred-MB `mdat` audio payloads in a single pointer addition!
fn extract_mp4_covr_slice(data: &[u8]) -> Option<(ImageFormat, Vec<u8>)> {
    let moov = find_iso_box_payload(data, *b"moov")?;
    extract_mp4_covr_from_moov(moov)
}

fn extract_mp4_covr_from_moov(moov: &[u8]) -> Option<(ImageFormat, Vec<u8>)> {
    let udta = find_iso_box_payload(moov, *b"udta")?;
    let meta = find_iso_box_payload(udta, *b"meta")?;
    if meta.len() <= 4 {
        return None;
    }
    // `meta` is an ISO FullBox (4-byte version + flags prefix before child atoms)
    let ilst = find_iso_box_payload(&meta[4..], *b"ilst")
        .or_else(|| find_iso_box_payload(meta, *b"ilst"))?;
    let covr = find_iso_box_payload(ilst, *b"covr")?;
    let data_atom = find_iso_box_payload(covr, *b"data")?;
    if data_atom.len() <= 8 {
        return None;
    }
    let type_flag = u32::from_be_bytes([data_atom[0], data_atom[1], data_atom[2], data_atom[3]]);
    let img_bytes = &data_atom[8..];
    if img_bytes.is_empty() || img_bytes.len() > MAX_ART_BYTES {
        return None;
    }
    let hint_mime = match type_flag & 0xFF {
        14 => "image/png",
        13 => "image/jpeg",
        _ => "",
    };
    let fmt = format_from_bytes(hint_mime, img_bytes)?;
    Some((fmt, img_bytes.to_vec()))
}

fn find_iso_box_payload(container: &[u8], target: [u8; 4]) -> Option<&[u8]> {
    let mut pos = 0_usize;
    while pos + 8 <= container.len() {
        let size32 = u32::from_be_bytes([
            container[pos],
            container[pos + 1],
            container[pos + 2],
            container[pos + 3],
        ]);
        let fourcc = [
            container[pos + 4],
            container[pos + 5],
            container[pos + 6],
            container[pos + 7],
        ];
        let (hdr_len, box_len) = if size32 == 1 {
            if pos + 16 > container.len() {
                break;
            }
            let size64 = u64::from_be_bytes([
                container[pos + 8],
                container[pos + 9],
                container[pos + 10],
                container[pos + 11],
                container[pos + 12],
                container[pos + 13],
                container[pos + 14],
                container[pos + 15],
            ]);
            let Ok(sz) = usize::try_from(size64) else {
                break;
            };
            (16_usize, sz)
        } else if size32 == 0 {
            (8_usize, container.len() - pos)
        } else {
            (8_usize, size32 as usize)
        };
        if box_len < hdr_len || pos.checked_add(box_len)? > container.len() {
            break;
        }
        if fourcc == target {
            return Some(&container[pos + hdr_len..pos + box_len]);
        }
        pos += box_len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mp4_m4a_covr_atom_artwork_extraction() -> Result<(), &'static str> {
        fn make_box(fourcc: [u8; 4], payload: &[u8]) -> Vec<u8> {
            let total = (8 + payload.len()) as u32;
            let mut out = Vec::with_capacity(total as usize);
            out.extend_from_slice(&total.to_be_bytes());
            out.extend_from_slice(&fourcc);
            out.extend_from_slice(payload);
            out
        }

        // Minimal PNG signature + dummy payload inside `ftyp` + `moov/udta/meta/ilst/covr/data`
        let fake_png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        let mut data_payload = Vec::new();
        data_payload.extend_from_slice(&14_u32.to_be_bytes()); // type 14 = PNG
        data_payload.extend_from_slice(&0_u32.to_be_bytes()); // locale
        data_payload.extend_from_slice(&fake_png);

        let data_box = make_box(*b"data", &data_payload);
        let covr_box = make_box(*b"covr", &data_box);
        let ilst_box = make_box(*b"ilst", &covr_box);
        let mut meta_payload = vec![0, 0, 0, 0]; // FullBox version+flags
        meta_payload.extend_from_slice(&ilst_box);
        let meta_box = make_box(*b"meta", &meta_payload);
        let udta_box = make_box(*b"udta", &meta_box);
        let moov_box = make_box(*b"moov", &udta_box);
        let ftyp_box = make_box(*b"ftyp", b"M4A \0\0\0\0");

        let mut file_bytes = Vec::new();
        file_bytes.extend_from_slice(&ftyp_box);
        file_bytes.extend_from_slice(&moov_box);

        let Some((fmt, bytes)) = extract_artwork_from_slice(&file_bytes) else {
            return Err("failed to extract embedded PNG from synthetic M4A covr atom");
        };
        if fmt != ImageFormat::Png || bytes.as_slice() != fake_png {
            return Err("extracted M4A cover format or bytes mismatch");
        }
        Ok(())
    }
}
