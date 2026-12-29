//! 零整文件读入的 Classic TIFF / BigTIFF 未压缩 8-bit chunky 条带流式下采样解码器。
//!
//! 抽象在任意 `R: Read + Seek` 之上，既支持本地 `File` 路径，也支持 Windows Shell `IStream`
//! 包装器，确保在 `dllhost.exe` 沙箱中也能秒出 1.90 GB《清明上河图.tif》的缩略图。

use std::io::{Read, Seek, SeekFrom};

use image::{Rgba, RgbaImage};

struct UncompressedTiffInfo {
    width: u32,
    height: u32,
    samples_per_pixel: u16,
    photometric: u16,
    orientation: u16,
    rows_per_strip: u32,
    strip_offsets: Vec<u64>,
    strip_byte_counts: Vec<u64>,
}

fn read_u16(bytes: &[u8], little_endian: bool) -> Option<u16> {
    let arr: [u8; 2] = bytes.get(0..2)?.try_into().ok()?;
    Some(if little_endian {
        u16::from_le_bytes(arr)
    } else {
        u16::from_be_bytes(arr)
    })
}

fn read_u32(bytes: &[u8], little_endian: bool) -> Option<u32> {
    let arr: [u8; 4] = bytes.get(0..4)?.try_into().ok()?;
    Some(if little_endian {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    })
}

fn read_u64(bytes: &[u8], little_endian: bool) -> Option<u64> {
    let arr: [u8; 8] = bytes.get(0..8)?.try_into().ok()?;
    Some(if little_endian {
        u64::from_le_bytes(arr)
    } else {
        u64::from_be_bytes(arr)
    })
}

fn read_tag_u64_values<R: Read + Seek>(
    reader: &mut R,
    little_endian: bool,
    big_tiff: bool,
    field_type: u16,
    count: u64,
    inline_bytes: &[u8],
) -> Option<Vec<u64>> {
    let elem_size: u64 = match field_type {
        1 => 1,
        3 => 2,
        4 => 4,
        16 if big_tiff => 8,
        _ => return None,
    };
    let count_usize = usize::try_from(count).ok()?;
    if count_usize == 0 || count_usize > 262_144 {
        return None;
    }
    let total_bytes = count.checked_mul(elem_size)?;
    let inline_cap = if big_tiff { 8u64 } else { 4u64 };

    let buf = if total_bytes <= inline_cap {
        let end = usize::try_from(total_bytes).ok()?;
        inline_bytes.get(0..end)?.to_vec()
    } else {
        let offset = if big_tiff {
            read_u64(inline_bytes, little_endian)?
        } else {
            u64::from(read_u32(inline_bytes, little_endian)?)
        };
        let total_usize = usize::try_from(total_bytes).ok()?;
        let mut data = vec![0u8; total_usize];
        reader.seek(SeekFrom::Start(offset)).ok()?;
        reader.read_exact(&mut data).ok()?;
        data
    };

    let step = usize::try_from(elem_size).ok()?;
    let mut out = Vec::with_capacity(count_usize);
    for chunk in buf.chunks_exact(step) {
        let val = match field_type {
            1 => u64::from(chunk[0]),
            3 => u64::from(read_u16(chunk, little_endian)?),
            4 => u64::from(read_u32(chunk, little_endian)?),
            16 => read_u64(chunk, little_endian)?,
            _ => return None,
        };
        out.push(val);
    }
    Some(out)
}

fn parse_header<R: Read + Seek>(reader: &mut R, file_len: u64) -> Option<UncompressedTiffInfo> {
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0u8; 16];
    reader.read_exact(&mut header[..8]).ok()?;
    let little_endian = match &header[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let magic = read_u16(&header[2..4], little_endian)?;
    let (big_tiff, ifd_offset) = match magic {
        42 => (false, u64::from(read_u32(&header[4..8], little_endian)?)),
        43 => {
            reader.read_exact(&mut header[8..16]).ok()?;
            if read_u16(&header[4..6], little_endian)? != 8 {
                return None;
            }
            (true, read_u64(&header[8..16], little_endian)?)
        }
        _ => return None,
    };

    if ifd_offset == 0 || ifd_offset >= file_len {
        return None;
    }
    reader.seek(SeekFrom::Start(ifd_offset)).ok()?;

    let entry_count = if big_tiff {
        let mut buf = [0u8; 8];
        reader.read_exact(&mut buf).ok()?;
        usize::try_from(read_u64(&buf, little_endian)?).ok()?
    } else {
        let mut buf = [0u8; 2];
        reader.read_exact(&mut buf).ok()?;
        usize::from(read_u16(&buf, little_endian)?)
    };
    if entry_count == 0 || entry_count > 512 {
        return None;
    }

    let entry_size = if big_tiff { 20usize } else { 12usize };
    let mut raw_entries = vec![0u8; entry_count.checked_mul(entry_size)?];
    reader.read_exact(&mut raw_entries).ok()?;

    let mut width = None;
    let mut height = None;
    let mut bits_per_sample = Vec::new();
    let mut compression = 1u16;
    let mut photometric = None;
    let mut orientation = 1u16;
    let mut samples_per_pixel = 1u16;
    let mut rows_per_strip = None;
    let mut planar_config = 1u16;
    let mut strip_offsets = Vec::new();
    let mut strip_byte_counts = Vec::new();
    let mut is_tiled = false;

    for chunk in raw_entries.chunks_exact(entry_size) {
        let tag = read_u16(&chunk[0..2], little_endian)?;
        let field_type = read_u16(&chunk[2..4], little_endian)?;
        let (count, inline) = if big_tiff {
            (read_u64(&chunk[4..12], little_endian)?, &chunk[12..20])
        } else {
            (
                u64::from(read_u32(&chunk[4..8], little_endian)?),
                &chunk[8..12],
            )
        };

        match tag {
            256 => {
                width =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|v| u32::try_from(*v.first()?).ok());
            }
            257 => {
                height =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|v| u32::try_from(*v.first()?).ok());
            }
            258 => {
                bits_per_sample = read_tag_u64_values(
                    reader,
                    little_endian,
                    big_tiff,
                    field_type,
                    count,
                    inline,
                )?;
            }
            259 => {
                compression =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|v| u16::try_from(*v.first()?).ok())?;
            }
            262 => {
                photometric =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|v| u16::try_from(*v.first()?).ok());
            }
            273 => {
                strip_offsets = read_tag_u64_values(
                    reader,
                    little_endian,
                    big_tiff,
                    field_type,
                    count,
                    inline,
                )?;
            }
            274 => {
                if let Some(v) =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|vals| vals.first().copied())
                        .and_then(|val| u16::try_from(val).ok())
                {
                    orientation = v;
                }
            }
            277 => {
                samples_per_pixel =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|v| u16::try_from(*v.first()?).ok())?;
            }
            278 => {
                rows_per_strip =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|v| u32::try_from(*v.first()?).ok());
            }
            279 => {
                strip_byte_counts = read_tag_u64_values(
                    reader,
                    little_endian,
                    big_tiff,
                    field_type,
                    count,
                    inline,
                )?;
            }
            284 => {
                planar_config =
                    read_tag_u64_values(reader, little_endian, big_tiff, field_type, count, inline)
                        .and_then(|v| u16::try_from(*v.first()?).ok())?;
            }
            322..=325 => is_tiled = true,
            _ => {}
        }
    }

    let width = width?;
    let height = height?;
    let photometric = photometric?;
    if is_tiled || compression != 1 || planar_config != 1 || width == 0 || height == 0 {
        return None;
    }
    if !matches!(samples_per_pixel, 1 | 3 | 4) || !matches!(photometric, 0..=2) {
        return None;
    }
    if !bits_per_sample.is_empty() && !bits_per_sample.iter().all(|&b| b == 8) {
        return None;
    }
    if strip_offsets.is_empty() || strip_offsets.len() != strip_byte_counts.len() {
        return None;
    }
    let rows_per_strip = rows_per_strip.unwrap_or(height).max(1);

    Some(UncompressedTiffInfo {
        width,
        height,
        samples_per_pixel,
        photometric,
        orientation,
        rows_per_strip,
        strip_offsets,
        strip_byte_counts,
    })
}

fn fit_dimensions(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let limit = max_edge.max(1);
    let longest = width.max(height).max(1);
    if longest <= limit {
        return (width.max(1), height.max(1));
    }
    let scale = limit as f32 / longest as f32;
    let new_w = ((width as f32 * scale).round() as u32).max(1);
    let new_h = ((height as f32 * scale).round() as u32).max(1);
    (new_w, new_h)
}

fn apply_orientation(img: RgbaImage, orientation: u16) -> RgbaImage {
    match orientation {
        2 => image::imageops::flip_horizontal(&img),
        3 => image::imageops::rotate180(&img),
        4 => image::imageops::flip_vertical(&img),
        5 => image::imageops::flip_horizontal(&image::imageops::rotate90(&img)),
        6 => image::imageops::rotate90(&img),
        7 => image::imageops::flip_horizontal(&image::imageops::rotate270(&img)),
        8 => image::imageops::rotate270(&img),
        _ => img,
    }
}

/// 尝试以流式跳行下采样方式解码未压缩 8-bit TIFF 缩略图。
pub fn try_decode_thumbnail<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    max_edge: u32,
) -> Option<RgbaImage> {
    let info = parse_header(reader, file_len)?;
    let (dst_w, dst_h) = fit_dimensions(info.width, info.height, max_edge.max(1));
    let spp = usize::from(info.samples_per_pixel);
    let row_bytes = (info.width as usize).checked_mul(spp)?;
    // 单行超过 64 MiB 的极端异常文件直接跳过，保护 dllhost 内存。
    if row_bytes == 0 || row_bytes > 64 * 1024 * 1024 {
        return None;
    }

    let mut row_buf = vec![0u8; row_bytes];
    let mut out = RgbaImage::new(dst_w, dst_h);

    for dy in 0..dst_h {
        let src_y = ((u64::from(dy) * u64::from(info.height)) / u64::from(dst_h))
            .min(u64::from(info.height - 1)) as u32;
        let strip_idx = (src_y / info.rows_per_strip) as usize;
        let row_in_strip = (src_y % info.rows_per_strip) as u64;
        let strip_offset = *info.strip_offsets.get(strip_idx)?;
        let strip_len = *info.strip_byte_counts.get(strip_idx)?;
        let row_offset = strip_offset.checked_add(row_in_strip.checked_mul(row_bytes as u64)?)?;
        if row_in_strip
            .saturating_add(1)
            .saturating_mul(row_bytes as u64)
            > strip_len
            || row_offset.checked_add(row_bytes as u64)? > file_len
        {
            return None;
        }
        reader.seek(SeekFrom::Start(row_offset)).ok()?;
        reader.read_exact(&mut row_buf).ok()?;

        for dx in 0..dst_w {
            let x0 = ((u64::from(dx) * u64::from(info.width)) / u64::from(dst_w)) as usize;
            let x1 = (((u64::from(dx + 1) * u64::from(info.width)) / u64::from(dst_w)) as usize)
                .max(x0.saturating_add(1))
                .min(info.width as usize);
            let step = ((x1 - x0) / 16).max(1);
            let mut sum_r = 0u64;
            let mut sum_g = 0u64;
            let mut sum_b = 0u64;
            let mut sum_a = 0u64;
            let mut count = 0u64;
            let mut x = x0;
            while x < x1 {
                let base = x * spp;
                let (r, g, b, a) = match (spp, info.photometric) {
                    (1, 0) => {
                        let v = 255u8.saturating_sub(row_buf[base]);
                        (v, v, v, 255)
                    }
                    (1, _) => {
                        let v = row_buf[base];
                        (v, v, v, 255)
                    }
                    (3, _) => (row_buf[base], row_buf[base + 1], row_buf[base + 2], 255),
                    (4, _) => (
                        row_buf[base],
                        row_buf[base + 1],
                        row_buf[base + 2],
                        row_buf[base + 3],
                    ),
                    _ => return None,
                };
                sum_r += u64::from(r);
                sum_g += u64::from(g);
                sum_b += u64::from(b);
                sum_a += u64::from(a);
                count += 1;
                x += step;
            }
            let c = count.max(1);
            out.put_pixel(
                dx,
                dy,
                Rgba([
                    (sum_r / c) as u8,
                    (sum_g / c) as u8,
                    (sum_b / c) as u8,
                    (sum_a / c) as u8,
                ]),
            );
        }
    }

    Some(apply_orientation(out, info.orientation))
}
