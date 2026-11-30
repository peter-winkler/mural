//! TEXV texture decoder for Wallpaper Engine `.tex` files.
//!
//! ## TEXV format (TEXB0003)
//!
//! ```text
//! "TEXV0005\0"   — magic
//! "TEXI0001\0"   — header tag
//! u32 format     — TextureFormat (0=ARGB8888, 1=RGB888, 4=DXT5, 7=DXT1, 9=R8 …)
//! u32 flags      — TextureFlags
//! u32 rounded_w, u32 rounded_h   — next-power-of-2 dimensions
//! u32 actual_w,  u32 actual_h    — true pixel dimensions
//! u32 ignored    — background fill colour (RGBA)
//! "TEXB0003\0"   — container tag
//! u32 imageCount
//! u32 freeImageFormat  — FIF: 0xFFFFFFFF=raw, 2=JPEG, 13=PNG …
//! u32 mipmapCount      — for imageCount[0]
//!   [per mipmap]
//!   u32 mip_w, u32 mip_h
//!   u32 compression    — 0=none, 1=LZ4
//!   u32 uncompressed   — decompressed size (0 when compression=0)
//!   u32 data_size      — bytes that follow
//!   [data_size bytes]
//! ```
//!
//! ## Supported cases
//!
//! | TextureFormat | FIF         | Compression | Handling        |
//! |---------------|-------------|-------------|-----------------|
//! | ARGB8888 (0)  | raw (-1)    | 0 or 1 (LZ4)| RGBA PNG        |
//! | ARGB8888 (0)  | JPEG (2)    | 0           | JPEG passthrough|
//! | ARGB8888 (0)  | PNG  (13)   | 0           | PNG passthrough |
//! | R8 (9)        | raw (-1)    | 0 or 1 (LZ4)| grayscale PNG   |
//! | RG88 (8)      | raw (-1)    | 0 or 1 (LZ4)| RG→RGBA PNG    |
//! | RGB888 (1)    | raw (-1)    | 0 or 1 (LZ4)| BGR→RGB PNG     |
//! | flag 32 video | any         | 0           | MP4 passthrough |
//! | other formats |             |             | warning, skip   |

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

// ── FreeImageFormat constants ─────────────────────────────────────────────────

const FIF_UNKNOWN: u32 = 0xFFFF_FFFF; // stored as -1i32 cast to u32
const FIF_JPEG: u32 = 2;
const FIF_PNG: u32 = 13;

// ── TextureFormat constants ───────────────────────────────────────────────────

const FMT_ARGB8888: u32 = 0;
const FMT_RGB888: u32 = 1;
const FMT_RG88: u32 = 8;
const FMT_R8: u32 = 9;

// ── Parsed header ─────────────────────────────────────────────────────────────

struct TexvHeader {
    format: u32,
    /// TextureFlags bitfield: bit 0 = NoInterpolation (nearest), bit 1 = ClampUVs.
    flags: u32,
    fif: u32,
    /// Actual image dimensions (the visible image; used to crop after decode).
    w: u32,
    h: u32,
    /// Stored mip-0 dimensions — the pixel data is laid out at THIS width/height
    /// (often padded to a power of two). Decode must use these for the stride,
    /// then crop the top-left `w`×`h` region.
    mip_w: u32,
    mip_h: u32,
    compression: u32,
    uncompressed: u32,
    data_size: u32,
    data_off: usize,
}

// ── Public API ────────────────────────────────────────────────────────────────

/// Extract a TEXV `.tex` blob to a standard image file in `dest_dir`.
///
/// Returns the output `PathBuf`, or `Ok(None)` when the format is unsupported.
pub fn extract_tex(
    tex_data: &[u8],
    dest_dir: &Path,
    basename: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<PathBuf>> {
    extract_tex_as(tex_data, dest_dir, basename, warnings, false)
}

/// Like [`extract_tex`], for a texture WE draws as *colour* (an image object's
/// own texture, a particle sprite). WE's `ConvertTexture0Format` reads those
/// one- and two-channel formats specially: RG88 is luminance+alpha (`rrrg`)
/// and R8 is an alpha mask over white (`1,1,1,r`). Effect inputs (masks,
/// normal maps) are sampled raw, so they go through [`extract_tex`] instead.
pub fn extract_color_tex(
    tex_data: &[u8],
    dest_dir: &Path,
    basename: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<PathBuf>> {
    extract_tex_as(tex_data, dest_dir, basename, warnings, true)
}

fn extract_tex_as(
    tex_data: &[u8],
    dest_dir: &Path,
    basename: &str,
    warnings: &mut Vec<String>,
    color: bool,
) -> Result<Option<PathBuf>> {
    let hdr = parse_texv_header(tex_data)?;

    if hdr.data_off > tex_data.len() {
        bail!(
            "TEXV data offset {} past EOF ({} bytes)",
            hdr.data_off,
            tex_data.len()
        );
    }
    let payload = &tex_data[hdr.data_off..];
    let data_len = (hdr.data_size as usize).min(payload.len());
    let stored = &payload[..data_len];

    // ── Video texture: the payload is an MP4 file ────────────────────────────
    // Marked by the IsVideoTexture flag (RePKG TexFlags 32). TEXB0004's own
    // is-mp4 field is 0 on some of these (3650942631), so the flag and the
    // `ftyp` box decide. Decoding one as raw pixels drew TV static.
    if hdr.flags & TEX_FLAG_VIDEO != 0 && stored.get(4..8) == Some(b"ftyp") {
        let out = dest_dir.join(format!("{}.mp4", basename));
        std::fs::write(&out, stored)
            .with_context(|| format!("Failed to write video texture {}", out.display()))?;
        return Ok(Some(out));
    }

    // ── JPEG / PNG passthrough ────────────────────────────────────────────────
    if hdr.fif == FIF_JPEG {
        if stored.len() < 2 || stored[0] != 0xff || stored[1] != 0xd8 {
            bail!(
                "TEXV: FIF=JPEG but data magic is {:02x}{:02x}",
                stored.first().copied().unwrap_or(0),
                stored.get(1).copied().unwrap_or(0)
            );
        }
        let out = dest_dir.join(format!("{}.jpg", basename));
        std::fs::write(&out, stored)
            .with_context(|| format!("Failed to write JPEG {}", out.display()))?;
        return Ok(Some(out));
    }

    if hdr.fif == FIF_PNG {
        if stored.len() < 4 || &stored[..4] != b"\x89PNG" {
            bail!("TEXV: FIF=PNG but data is not PNG");
        }
        let out = dest_dir.join(format!("{}.png", basename));
        std::fs::write(&out, stored)
            .with_context(|| format!("Failed to write PNG {}", out.display()))?;
        return Ok(Some(out));
    }

    if hdr.fif != FIF_UNKNOWN {
        warnings.push(format!(
            "Texture '{}': unsupported FIF={} — skipped",
            basename, hdr.fif
        ));
        return Ok(None);
    }

    // ── Raw pixel data (possibly LZ4-compressed) ─────────────────────────────
    let raw: Vec<u8> = if hdr.compression == 1 {
        let uncomp = hdr.uncompressed as usize;
        lz4_flex::decompress(stored, uncomp)
            .with_context(|| format!("Texture '{}': LZ4 decompress failed", basename))?
    } else {
        stored.to_vec()
    };

    // ── Convert pixel format → PNG ────────────────────────────────────────────
    let out = dest_dir.join(format!("{}.png", basename));

    // The pixel data is laid out at the mip-0 (stored) dimensions, which are often
    // padded to a power of two and larger than the visible image. Decode at the
    // stored dimensions for a correct row stride, then crop the top-left visible
    // region. (When stored == actual, the crop is a no-op.)
    let (sw, sh) = (hdr.mip_w.max(hdr.w), hdr.mip_h.max(hdr.h));

    let decoded: image::DynamicImage = match hdr.format {
        FMT_ARGB8888 => {
            // Despite the name, the bytes are R,G,B,A in memory (RePKG and
            // linux-wallpaperengine upload them as GL_RGBA unswapped). Evidence:
            // WE's tangent-space waterripplenormal.tex has its high Z in byte 2,
            // and 1236288449's warm main texture came out blue when swapped.
            let expected = (sw as usize) * (sh as usize) * 4;
            if raw.len() < expected {
                bail!("Texture '{}': ARGB8888 needs {} bytes, got {}", basename, expected, raw.len());
            }
            let rgba = raw[..expected].to_vec();
            image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(sw, sh, rgba).context("ARGB8888: RgbaImage creation failed")?,
            )
        }

        FMT_RGB888 => {
            let expected = (sw as usize) * (sh as usize) * 3;
            if raw.len() < expected {
                bail!("Texture '{}': RGB888 needs {} bytes, got {}", basename, expected, raw.len());
            }
            let mut rgb = Vec::with_capacity(expected);
            for chunk in raw[..expected].chunks_exact(3) {
                rgb.push(chunk[2]); // R
                rgb.push(chunk[1]); // G
                rgb.push(chunk[0]); // B
            }
            image::DynamicImage::ImageRgb8(
                image::RgbImage::from_raw(sw, sh, rgb).context("RGB888: RgbImage creation failed")?,
            )
        }

        FMT_RG88 => {
            let expected = (sw as usize) * (sh as usize) * 2;
            if raw.len() < expected {
                bail!("Texture '{}': RG88 needs {} bytes, got {}", basename, expected, raw.len());
            }
            let mut rgba = Vec::with_capacity((sw as usize) * (sh as usize) * 4);
            for chunk in raw[..expected].chunks_exact(2) {
                if color {
                    rgba.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]); // rrrg
                } else {
                    rgba.extend_from_slice(&[chunk[0], chunk[1], 0, 255]);
                }
            }
            image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(sw, sh, rgba).context("RG88: RgbaImage creation failed")?,
            )
        }

        FMT_R8 => {
            let expected = (sw as usize) * (sh as usize);
            if raw.len() < expected {
                bail!("Texture '{}': R8 needs {} bytes, got {}", basename, expected, raw.len());
            }
            if color {
                let la: Vec<u8> = raw[..expected].iter().flat_map(|&a| [255, a]).collect();
                image::DynamicImage::ImageLumaA8(
                    image::GrayAlphaImage::from_raw(sw, sh, la).context("R8: GrayAlphaImage creation failed")?,
                )
            } else {
                image::DynamicImage::ImageLuma8(
                    image::GrayImage::from_raw(sw, sh, raw[..expected].to_vec()).context("R8: GrayImage creation failed")?,
                )
            }
        }

        // ── DXT block-compressed formats ────────────────────────────────────
        // WE format codes: 4=DXT5 (BC3), 6=DXT3, 7=DXT1 (BC1)
        7 /* DXT1/BC1 */ => image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(sw, sh, decompress_dxt1(sw, sh, &raw)?)
                .context("DXT1: RgbaImage creation failed")?,
        ),
        6 /* DXT3/BC2 */ => image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(sw, sh, decompress_dxt3(sw, sh, &raw)?)
                .context("DXT3: RgbaImage creation failed")?,
        ),
        4 /* DXT5/BC3 */ => image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(sw, sh, decompress_dxt5(sw, sh, &raw)?)
                .context("DXT5: RgbaImage creation failed")?,
        ),

        other => {
            warnings.push(format!(
                "Texture '{}': unsupported pixel format {} (BC7/RGBf/etc) — skipped",
                basename, other
            ));
            return Ok(None);
        }
    };

    // Crop the visible top-left region when the stored image was padded.
    let final_img = if sw != hdr.w || sh != hdr.h {
        image::imageops::crop_imm(&decoded, 0, 0, hdr.w, hdr.h)
            .to_image()
            .into()
    } else {
        decoded
    };
    final_img
        .save(&out)
        .with_context(|| format!("Failed to save {}", out.display()))?;

    Ok(Some(out))
}

// ── DXT block decompression ───────────────────────────────────────────────────

/// Expand a pair of RGB565 endpoint values to three interpolated colours
/// (and optionally a fourth).  Returns `[R,G,B]` for each of 4 entries.
fn expand_dxt1_colours(c0_raw: u16, c1_raw: u16, opaque_mode: bool) -> [[u8; 3]; 4] {
    let expand5 = |v: u8| -> u8 { (v << 3) | (v >> 2) };
    let expand6 = |v: u8| -> u8 { (v << 2) | (v >> 4) };
    let r0 = expand5(((c0_raw >> 11) & 0x1f) as u8);
    let g0 = expand6(((c0_raw >> 5) & 0x3f) as u8);
    let b0 = expand5((c0_raw & 0x1f) as u8);
    let r1 = expand5(((c1_raw >> 11) & 0x1f) as u8);
    let g1 = expand6(((c1_raw >> 5) & 0x3f) as u8);
    let b1 = expand5((c1_raw & 0x1f) as u8);
    let lerp3 =
        |a: u8, b: u8, n: u32, d: u32| -> u8 { ((a as u32 * (d - n) + b as u32 * n) / d) as u8 };
    if opaque_mode || c0_raw > c1_raw {
        // 4-colour mode: c0, c1, 1/3 mix, 2/3 mix — all opaque
        [
            [r0, g0, b0],
            [r1, g1, b1],
            [
                lerp3(r0, r1, 1, 3),
                lerp3(g0, g1, 1, 3),
                lerp3(b0, b1, 1, 3),
            ],
            [
                lerp3(r0, r1, 2, 3),
                lerp3(g0, g1, 2, 3),
                lerp3(b0, b1, 2, 3),
            ],
        ]
    } else {
        // 3-colour mode: c0, c1, 50% mix, transparent
        [
            [r0, g0, b0],
            [r1, g1, b1],
            [
                lerp3(r0, r1, 1, 2),
                lerp3(g0, g1, 1, 2),
                lerp3(b0, b1, 1, 2),
            ],
            [0, 0, 0],
        ]
    }
}

/// Decode one DXT1 (BC1) block (8 bytes) into 16 RGBA pixels.
fn decode_dxt1_block(block: &[u8]) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let cols = expand_dxt1_colours(c0, c1, false);
    let transparent = c0 <= c1; // 3-colour mode uses index 3 as transparent
    let mut out = [[0u8; 4]; 16];
    let idx_bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    for i in 0..16 {
        let idx = ((idx_bits >> (i * 2)) & 3) as usize;
        let [r, g, b] = cols[idx];
        let a = if transparent && idx == 3 { 0 } else { 255 };
        out[i] = [r, g, b, a];
    }
    out
}

/// Decode one DXT3 (BC2) alpha block (8 bytes) into 16 alpha values.
fn decode_dxt3_alpha(block: &[u8]) -> [u8; 16] {
    let mut alphas = [0u8; 16];
    for i in 0..8 {
        let byte = block[i];
        alphas[i * 2] = ((byte & 0x0f) << 4) | (byte & 0x0f); // expand 4→8 bit
        alphas[i * 2 + 1] = (byte & 0xf0) | (byte >> 4);
    }
    alphas
}

/// Decode one DXT5 (BC3) alpha block (8 bytes) into 16 alpha values.
fn decode_dxt5_alpha(block: &[u8]) -> [u8; 16] {
    let a0 = block[0];
    let a1 = block[1];
    // 6 bytes of 3-bit indices (48 bits for 16 pixels)
    let bits: u64 = (block[2] as u64)
        | ((block[3] as u64) << 8)
        | ((block[4] as u64) << 16)
        | ((block[5] as u64) << 24)
        | ((block[6] as u64) << 32)
        | ((block[7] as u64) << 40);
    let lerp7 = |a: u8, b: u8, n: u64| -> u8 { ((a as u64 * (7 - n) + b as u64 * n) / 7) as u8 };
    let lerp5 = |a: u8, b: u8, n: u64| -> u8 { ((a as u64 * (5 - n) + b as u64 * n) / 5) as u8 };
    let table: [u8; 8] = if a0 > a1 {
        [
            a0,
            a1,
            lerp7(a0, a1, 1),
            lerp7(a0, a1, 2),
            lerp7(a0, a1, 3),
            lerp7(a0, a1, 4),
            lerp7(a0, a1, 5),
            lerp7(a0, a1, 6),
        ]
    } else {
        [
            a0,
            a1,
            lerp5(a0, a1, 1),
            lerp5(a0, a1, 2),
            lerp5(a0, a1, 3),
            lerp5(a0, a1, 4),
            0,
            255,
        ]
    };
    let mut alphas = [0u8; 16];
    for i in 0..16 {
        let idx = ((bits >> (i * 3)) & 7) as usize;
        alphas[i] = table[idx];
    }
    alphas
}

fn decompress_dxt1(w: u32, h: u32, data: &[u8]) -> Result<Vec<u8>> {
    let bw = ((w + 3) / 4) as usize;
    let bh = ((h + 3) / 4) as usize;
    let expected = bw * bh * 8;
    if data.len() < expected {
        bail!("DXT1: data too short ({} < {})", data.len(), expected);
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    for by in 0..bh {
        for bx in 0..bw {
            let block = &data[(by * bw + bx) * 8..][..8];
            let pixels = decode_dxt1_block(block);
            for py in 0..4 {
                for px in 0..4 {
                    let dx = bx * 4 + px;
                    let dy = by * 4 + py;
                    if dx < w as usize && dy < h as usize {
                        let o = (dy * w as usize + dx) * 4;
                        out[o..o + 4].copy_from_slice(&pixels[py * 4 + px]);
                    }
                }
            }
        }
    }
    Ok(out)
}

fn decompress_dxt3(w: u32, h: u32, data: &[u8]) -> Result<Vec<u8>> {
    let bw = ((w + 3) / 4) as usize;
    let bh = ((h + 3) / 4) as usize;
    let expected = bw * bh * 16;
    if data.len() < expected {
        bail!("DXT3: data too short ({} < {})", data.len(), expected);
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    for by in 0..bh {
        for bx in 0..bw {
            let block = &data[(by * bw + bx) * 16..][..16];
            let alphas = decode_dxt3_alpha(&block[..8]);
            // DXT3 color block uses 4-colour mode (opaque)
            let c0 = u16::from_le_bytes([block[8], block[9]]);
            let c1 = u16::from_le_bytes([block[10], block[11]]);
            let cols = expand_dxt1_colours(c0, c1, true);
            let idx_bits = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
            for py in 0..4 {
                for px in 0..4 {
                    let i = py * 4 + px;
                    let idx = ((idx_bits >> (i * 2)) & 3) as usize;
                    let [r, g, b] = cols[idx];
                    let dx = bx * 4 + px;
                    let dy = by * 4 + py;
                    if dx < w as usize && dy < h as usize {
                        let o = (dy * w as usize + dx) * 4;
                        out[o..o + 4].copy_from_slice(&[r, g, b, alphas[i]]);
                    }
                }
            }
        }
    }
    Ok(out)
}

fn decompress_dxt5(w: u32, h: u32, data: &[u8]) -> Result<Vec<u8>> {
    let bw = ((w + 3) / 4) as usize;
    let bh = ((h + 3) / 4) as usize;
    let expected = bw * bh * 16;
    if data.len() < expected {
        bail!("DXT5: data too short ({} < {})", data.len(), expected);
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    for by in 0..bh {
        for bx in 0..bw {
            let block = &data[(by * bw + bx) * 16..][..16];
            let alphas = decode_dxt5_alpha(&block[..8]);
            let c0 = u16::from_le_bytes([block[8], block[9]]);
            let c1 = u16::from_le_bytes([block[10], block[11]]);
            let cols = expand_dxt1_colours(c0, c1, true);
            let idx_bits = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
            for py in 0..4 {
                for px in 0..4 {
                    let i = py * 4 + px;
                    let idx = ((idx_bits >> (i * 2)) & 3) as usize;
                    let [r, g, b] = cols[idx];
                    let dx = bx * 4 + px;
                    let dy = by * 4 + py;
                    if dx < w as usize && dy < h as usize {
                        let o = (dy * w as usize + dx) * 4;
                        out[o..o + 4].copy_from_slice(&[r, g, b, alphas[i]]);
                    }
                }
            }
        }
    }
    Ok(out)
}

// ── Header parser ─────────────────────────────────────────────────────────────

fn parse_texv_header(data: &[u8]) -> Result<TexvHeader> {
    let mut pos = 0;

    // TEXV magic
    let texv = read_ntstr(data, &mut pos).context("TEXV: reading magic")?;
    if !texv.starts_with("TEXV") {
        bail!("Not a TEXV texture (got {:?})", texv);
    }

    // TEXI section
    let texi = read_ntstr(data, &mut pos).context("TEXV: reading TEXI")?;
    if !texi.starts_with("TEXI") {
        bail!("TEXV missing TEXI section (got {:?})", texi);
    }
    let format = read_u32le(data, &mut pos)?; // TextureFormat
    let flags = read_u32le(data, &mut pos)?;
    let _rw = read_u32le(data, &mut pos)?;
    let _rh = read_u32le(data, &mut pos)?;
    let w = read_u32le(data, &mut pos)?;
    let h = read_u32le(data, &mut pos)?;
    let _bgcol = read_u32le(data, &mut pos)?;

    // TEXB section
    let texb = read_ntstr(data, &mut pos).context("TEXV: reading TEXB")?;
    let fif: u32;
    if texb.starts_with("TEXB0003") || texb.starts_with("TEXB0004") {
        let _image_count = read_u32le(data, &mut pos)?;
        fif = read_u32le(data, &mut pos)?;
        if texb.starts_with("TEXB0004") {
            // TEXB0004 adds an "is MP4 video" flag after the image format
            // (RePKG: IsVideoMp4); skipping it keeps the mip header aligned.
            let _is_mp4 = read_u32le(data, &mut pos)?;
        }
    } else if texb.starts_with("TEXB0002") || texb.starts_with("TEXB0001") {
        fif = FIF_UNKNOWN;
        let _image_count = read_u32le(data, &mut pos)?;
    } else {
        bail!("TEXV: unknown TEXB version {:?}", texb);
    }

    // First image, first mipmap
    let _mip_count = read_u32le(data, &mut pos)?;
    let mip_w = read_u32le(data, &mut pos)?;
    let mip_h = read_u32le(data, &mut pos)?;

    let compression;
    let uncompressed;
    let data_size;

    if texb.starts_with("TEXB0003") || texb.starts_with("TEXB0004") || texb.starts_with("TEXB0002")
    {
        compression = read_u32le(data, &mut pos)?;
        uncompressed = read_u32le(data, &mut pos)?;
        data_size = read_u32le(data, &mut pos)?;
    } else {
        // TEXB0001: no compression fields, but a byte count precedes the data
        // (820654165: 4194304 for a 2048x2048 DXT5 mip). Skipping it shifted
        // the data by 4 bytes, which decodes as white static.
        compression = 0;
        uncompressed = 0;
        data_size = read_u32le(data, &mut pos)?;
    }

    Ok(TexvHeader {
        format,
        flags,
        fif,
        w,
        h,
        mip_w,
        mip_h,
        compression,
        uncompressed,
        data_size,
        data_off: pos,
    })
}

/// WE `TextureFlags` bits relevant to sampler state.
const TEX_FLAG_NO_INTERPOLATION: u32 = 1; // nearest-neighbour filtering
const TEX_FLAG_CLAMP_UVS: u32 = 2; // clamp instead of repeat
const TEX_FLAG_VIDEO: u32 = 32; // payload is an MP4 (RePKG IsVideoTexture)
const TEX_FLAG_GIF: u32 = 4; // animated: a TEXS frame table follows the image (RePKG IsGif)

/// A `.tex` animation (IsGif) laid out as a uniform, row-major grid of equal
/// cells from the top-left, which is what an image layer's sprite sheet plays.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteGrid {
    pub cols: u32,
    pub rows: u32,
    pub frames: u32,
    pub fps: f64,
    pub cell_w: u32,
    pub cell_h: u32,
}

/// Parse an IsGif texture's TEXS0002/0003 frame table. Returns None unless it
/// is one uniform grid (single image, equal cells and frame times, unrotated).
/// 2391441510: 28 frames of 600x600 at 0.1 s, 6 columns, on a 4096x4096 sheet.
pub fn parse_sprite_grid(data: &[u8]) -> Option<SpriteGrid> {
    let hdr = parse_texv_header(data).ok()?;
    if hdr.flags & TEX_FLAG_GIF == 0 {
        return None;
    }
    let from = hdr.data_off.checked_add(hdr.data_size as usize)?.min(data.len());
    let at = from + data[from..].windows(7).position(|w| w == b"TEXS000")?;
    let version = *data.get(at + 7)?;
    let mut pos = at + 9;
    let n = read_u32le(data, &mut pos).ok()? as usize;
    match version {
        b'2' => {}
        b'3' => pos += 8, // whole-animation width and height
        _ => return None,
    }
    let f32_at = |p: usize| data.get(p..p + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut frames = Vec::with_capacity(n);
    for k in 0..n {
        let p = pos + 32 * k;
        let img = u32::from_le_bytes(data.get(p..p + 4)?.try_into().ok()?);
        let v: Vec<f32> = (1..8).map(|i| f32_at(p + 4 * i)).collect::<Option<_>>()?;
        // time, x, y, width, (two rotation terms), height
        frames.push((img, v[0], v[1], v[2], v[3], v[4], v[5], v[6]));
    }
    let &(_, t0, _, _, w, _, _, h) = frames.first()?;
    if n < 2 || t0 <= 0.0 || w < 1.0 || h < 1.0 {
        return None;
    }
    let cols = frames.iter().take_while(|f| f.3 == 0.0).count() as u32;
    if cols == 0 {
        return None;
    }
    let uniform = frames.iter().enumerate().all(|(k, f)| {
        let (cx, cy) = ((k as u32 % cols) as f32 * w, (k as u32 / cols) as f32 * h);
        // Frame times may wobble by a few ms (3140318938's jellyfish sheet:
        // 0.11 s, then 0.10 s); the geometry must be exact.
        f.0 == 0 && (f.1 - t0).abs() < 0.02 && f.2 == cx && f.3 == cy
            && f.4 == w && f.7 == h && f.5 == 0.0 && f.6 == 0.0
    });
    if !uniform {
        return None;
    }
    let rows = (n as u32).div_ceil(cols);
    let mean_t = frames.iter().map(|f| f.1 as f64).sum::<f64>() / n as f64;
    Some(SpriteGrid { cols, rows, frames: n as u32, fps: (1000.0 / mean_t).round() / 1000.0, cell_w: w as u32, cell_h: h as u32 })
}

/// The first frame's rectangle `(x, y, w, h)` of an IsGif texture whose frame
/// table is not one uniform grid (a packed atlas with rotated frames or a
/// second image). Pixel Falls 2164591875's night layer packs 4 frames of
/// 624x384 into 1024x1024; drawing the whole atlas zoomed into its corner.
/// None for a rotated first frame or one on another image.
pub fn parse_first_frame(data: &[u8]) -> Option<(u32, u32, u32, u32)> {
    let hdr = parse_texv_header(data).ok()?;
    if hdr.flags & TEX_FLAG_GIF == 0 {
        return None;
    }
    let from = hdr.data_off.checked_add(hdr.data_size as usize)?.min(data.len());
    let at = from + data[from..].windows(7).position(|w| w == b"TEXS000")?;
    let mut pos = at + 9;
    let n = read_u32le(data, &mut pos).ok()?;
    match *data.get(at + 7)? {
        b'2' => {}
        b'3' => pos += 8,
        _ => return None,
    }
    let img = u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?);
    let v: Vec<f32> = (1..8)
        .map(|i| data.get(pos + 4 * i..pos + 4 * i + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])))
        .collect::<Option<_>>()?;
    let (x, y, w, r1, r2, h) = (v[1], v[2], v[3], v[4], v[5], v[6]);
    if n == 0 || img != 0 || r1 != 0.0 || r2 != 0.0 || w < 1.0 || h < 1.0 || x < 0.0 || y < 0.0 {
        return None;
    }
    Some((x as u32, y as u32, w as u32, h as u32))
}

/// Parse a `.tex` blob's sampler flags: `(clamp_uvs, nearest)`. Returns None for
/// non-TEXV blobs (raw PNG/JPEG passthrough) that carry no flags. Used by the
/// converter to set per-iChannel wrap/filter so tileable textures (noise, clouds,
/// flow maps with ClampUVs unset) repeat instead of clamping.
pub fn parse_tex_flags(data: &[u8]) -> Option<(bool, bool)> {
    let hdr = parse_texv_header(data).ok()?;
    Some((
        hdr.flags & TEX_FLAG_CLAMP_UVS != 0,
        hdr.flags & TEX_FLAG_NO_INTERPOLATION != 0,
    ))
}

fn read_ntstr(data: &[u8], pos: &mut usize) -> Result<String> {
    let start = *pos;
    let end = data[start..]
        .iter()
        .position(|&b| b == 0)
        .map(|i| start + i)
        .ok_or_else(|| anyhow::anyhow!("Unterminated string at offset {}", start))?;
    let s = std::str::from_utf8(&data[start..end]).context("Non-UTF-8 string in TEXV header")?;
    *pos = end + 1;
    Ok(s.to_string())
}

fn read_u32le(data: &[u8], pos: &mut usize) -> Result<u32> {
    if *pos + 4 > data.len() {
        bail!("Unexpected EOF at offset {} reading u32", pos);
    }
    let v = u32::from_le_bytes(data[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    Ok(v)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Build a minimal TEXB0003 TEXV file.
    pub(crate) fn build_texv(
        fmt: u32,
        w: u32,
        h: u32,
        fif: u32,
        compression: u32,
        uncompressed: u32,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"TEXV0005\0");
        buf.extend_from_slice(b"TEXI0001\0");
        for v in [fmt, 0u32, w, h, w, h, 0u32] {
            // format, flags, rw, rh, w, h, bgcolor
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend_from_slice(b"TEXB0003\0");
        buf.extend_from_slice(&1u32.to_le_bytes()); // imageCount
        buf.extend_from_slice(&fif.to_le_bytes()); // freeImageFormat
        buf.extend_from_slice(&1u32.to_le_bytes()); // mipmapCount
        buf.extend_from_slice(&w.to_le_bytes()); // mip_w
        buf.extend_from_slice(&h.to_le_bytes()); // mip_h
        buf.extend_from_slice(&compression.to_le_bytes());
        buf.extend_from_slice(&uncompressed.to_le_bytes());
        buf.extend_from_slice(&(payload.len() as u32).to_le_bytes()); // data_size
        buf.extend_from_slice(payload);
        buf
    }

    #[test]
    fn uniform_gif_frame_table_is_a_sprite_grid() {
        let mut data = build_texv(FMT_ARGB8888, 4, 2, FIF_UNKNOWN, 0, 0, &[0u8; 32]);
        data[22..26].copy_from_slice(&4u32.to_le_bytes()); // IsGif
        let table = |cells: &[(f32, f32)]| {
            let mut t = b"TEXS0003\0".to_vec();
            t.extend_from_slice(&(cells.len() as u32).to_le_bytes());
            t.extend_from_slice(&[0u8; 8]);
            for (k, &(x, y)) in cells.iter().enumerate() {
                t.extend_from_slice(&0u32.to_le_bytes());
                let time = if k == 0 { 0.11f32 } else { 0.1 }; // a few ms of wobble
                for v in [time, x, y, 1.0, 0.0, 0.0, 1.0] {
                    t.extend_from_slice(&v.to_le_bytes());
                }
            }
            t
        };
        let mut good = data.clone();
        good.extend(table(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (0.0, 1.0), (1.0, 1.0)]));
        let g = parse_sprite_grid(&good).unwrap();
        assert_eq!((g.cols, g.rows, g.frames, g.cell_w, g.cell_h), (3, 2, 5, 1, 1));
        assert!((g.fps - 9.804).abs() < 1e-3, "{}", g.fps); // mean frame time 0.102 s
        let mut odd = data.clone();
        odd.extend(table(&[(0.0, 0.0), (1.0, 0.0), (0.5, 1.0)]));
        assert!(parse_sprite_grid(&odd).is_none());
        // A packed atlas still yields its first frame.
        assert_eq!(parse_first_frame(&odd), Some((0, 0, 1, 1)));
        assert!(parse_sprite_grid(&build_texv(FMT_ARGB8888, 4, 2, FIF_UNKNOWN, 0, 0, &[0u8; 32])).is_none());
    }

    #[test]
    fn texb0001_reads_its_byte_count() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"TEXV0005\0");
        buf.extend_from_slice(b"TEXI0001\0");
        for v in [FMT_R8, 0u32, 2, 1, 2, 1, 0u32] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend_from_slice(b"TEXB0001\0");
        for v in [1u32, 1, 2, 1, 2] {
            // image count, mip count, w, h, byte count
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend_from_slice(&[0x11, 0x22]);
        let hdr = parse_texv_header(&buf).unwrap();
        assert_eq!(hdr.data_size, 2);
        assert_eq!(&buf[hdr.data_off..hdr.data_off + 2], &[0x11, 0x22]);
    }

    #[test]
    fn video_flagged_texture_is_written_as_mp4() {
        let mp4 = b"\x00\x00\x00\x18ftypmp42-rest-of-the-file-bytes"; // at least 4x2 RGBA bytes
        let mut data = build_texv(FMT_ARGB8888, 4, 2, FIF_UNKNOWN, 0, 0, mp4);
        data[22..26].copy_from_slice(&34u32.to_le_bytes()); // clamp | video
        let dir = std::env::temp_dir();
        let out = extract_color_tex(&data, &dir, "test_video_tex", &mut vec![])
            .unwrap()
            .unwrap();
        assert_eq!(out.extension().unwrap(), "mp4");
        assert_eq!(std::fs::read(&out).unwrap(), mp4);
        // Without the flag the same bytes are pixels, not a video.
        data[22..26].copy_from_slice(&2u32.to_le_bytes());
        let mut w = vec![];
        let out = extract_tex(&data, &dir, "test_video_tex_noflag", &mut w).unwrap();
        assert!(out.map_or(true, |p| p.extension().unwrap() != "mp4"));
    }

    #[test]
    fn test_parse_header_argb8888() {
        let payload = vec![0u8; 4 * 4 * 4];
        let data = build_texv(FMT_ARGB8888, 4, 4, FIF_UNKNOWN, 0, 0, &payload);
        let hdr = parse_texv_header(&data).unwrap();
        assert_eq!(hdr.format, FMT_ARGB8888);
        assert_eq!(hdr.w, 4);
        assert_eq!(hdr.h, 4);
        assert_eq!(hdr.fif, FIF_UNKNOWN);
        assert_eq!(hdr.compression, 0);
    }

    #[test]
    fn test_extract_argb8888_raw() {
        // 2×1 pixels stored R,G,B,A: red, then green.
        let pixels: Vec<u8> = vec![
            0xff, 0x00, 0x00, 0xff, // red
            0x00, 0xff, 0x00, 0xff, // green
        ];
        let data = build_texv(FMT_ARGB8888, 2, 1, FIF_UNKNOWN, 0, 0, &pixels);
        let dir = std::env::temp_dir();
        let mut w = vec![];
        let out = extract_tex(&data, &dir, "test_argb", &mut w)
            .unwrap()
            .unwrap();
        assert!(w.is_empty(), "unexpected warnings: {w:?}");
        // Byte order is kept: no BGRA swap.
        let img = image::open(&out).unwrap().into_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [0xff, 0x00, 0x00, 0xff]); // red
        assert_eq!(img.get_pixel(1, 0).0, [0x00, 0xff, 0x00, 0xff]); // green
    }

    #[test]
    fn test_extract_r8_raw() {
        let pixels: Vec<u8> = vec![0x00, 0x80, 0xff, 0x40];
        let data = build_texv(FMT_R8, 4, 1, FIF_UNKNOWN, 0, 0, &pixels);
        let dir = std::env::temp_dir();
        let mut w = vec![];
        let out = extract_tex(&data, &dir, "test_r8", &mut w)
            .unwrap()
            .unwrap();
        assert!(w.is_empty(), "unexpected warnings: {w:?}");
        assert_eq!(out.extension().unwrap(), "png");
    }

    #[test]
    fn test_texb0004_has_mp4_flag_before_mips() {
        // TEXV0005/TEXB0004 as Wallpaper Engine writes it: R8 2x1, raw.
        let mut buf = Vec::new();
        buf.extend_from_slice(b"TEXV0005\0TEXI0001\0");
        for v in [FMT_R8, 0, 2, 1, 2, 1, 0] {
            buf.extend_from_slice(&u32::to_le_bytes(v));
        }
        buf.extend_from_slice(b"TEXB0004\0");
        // image count, FIF, is-mp4 flag, mip count, w, h, compression, uncompressed, size
        for v in [1, FIF_UNKNOWN, 0, 1, 2, 1, 0, 0, 2] {
            buf.extend_from_slice(&u32::to_le_bytes(v));
        }
        buf.extend_from_slice(&[10, 20]);
        let dir = std::env::temp_dir();
        let mut w = vec![];
        let out = extract_tex(&buf, &dir, "test_texb4", &mut w)
            .unwrap()
            .unwrap();
        let im = image::open(&out).unwrap().to_luma8();
        assert_eq!(
            (im.width(), im.height(), im.get_pixel(1, 0).0[0]),
            (2, 1, 20)
        );
    }

    #[test]
    fn test_color_tex_one_and_two_channel_formats() {
        let dir = std::env::temp_dir();
        let mut w = vec![];
        // RG88 as colour: luminance + alpha (WE `rrrg`).
        let data = build_texv(FMT_RG88, 2, 1, FIF_UNKNOWN, 0, 0, &[200, 50, 10, 255]);
        let out = extract_color_tex(&data, &dir, "test_rg88_color", &mut w)
            .unwrap()
            .unwrap();
        let im = image::open(&out).unwrap().to_rgba8();
        assert_eq!(im.get_pixel(0, 0).0, [200, 200, 200, 50]);
        assert_eq!(im.get_pixel(1, 0).0, [10, 10, 10, 255]);
        // ...but raw (an effect mask) keeps R and G.
        let out = extract_tex(&data, &dir, "test_rg88_raw", &mut w)
            .unwrap()
            .unwrap();
        assert_eq!(
            image::open(&out).unwrap().to_rgba8().get_pixel(0, 0).0,
            [200, 50, 0, 255]
        );
        // R8 as colour: alpha mask over white (WE `1,1,1,r`).
        let data = build_texv(FMT_R8, 1, 1, FIF_UNKNOWN, 0, 0, &[77]);
        let out = extract_color_tex(&data, &dir, "test_r8_color", &mut w)
            .unwrap()
            .unwrap();
        assert_eq!(
            image::open(&out).unwrap().to_rgba8().get_pixel(0, 0).0,
            [255, 255, 255, 77]
        );
        assert!(w.is_empty(), "unexpected warnings: {w:?}");
    }

    #[test]
    fn test_extract_jpeg_passthrough() {
        let jpeg_stub = vec![0xffu8, 0xd8, 0xff, 0xd9];
        let data = build_texv(FMT_ARGB8888, 4, 4, FIF_JPEG, 0, 0, &jpeg_stub);
        let dir = std::env::temp_dir();
        let mut w = vec![];
        let out = extract_tex(&data, &dir, "test_jpeg", &mut w)
            .unwrap()
            .unwrap();
        assert!(w.is_empty());
        assert_eq!(out.extension().unwrap(), "jpg");
        assert_eq!(std::fs::read(&out).unwrap(), jpeg_stub);
    }

    #[test]
    fn test_extract_png_passthrough() {
        let png_stub: Vec<u8> = b"\x89PNG\r\n\x1a\n".to_vec();
        let data = build_texv(FMT_ARGB8888, 4, 4, FIF_PNG, 0, 0, &png_stub);
        let dir = std::env::temp_dir();
        let mut w = vec![];
        let out = extract_tex(&data, &dir, "test_png_pt", &mut w)
            .unwrap()
            .unwrap();
        assert!(w.is_empty());
        assert_eq!(out.extension().unwrap(), "png");
        assert_eq!(std::fs::read(&out).unwrap(), png_stub);
    }

    #[test]
    fn test_extract_argb8888_lz4() {
        // Compress a 2×1 RGBA image with lz4 and verify extraction
        let pixels: Vec<u8> = vec![
            0xff, 0x00, 0x00, 0xff, // red
            0x00, 0x00, 0xff, 0xff, // blue
        ];
        let uncompressed = pixels.len() as u32;
        let compressed = lz4_flex::compress(&pixels);
        let data = build_texv(
            FMT_ARGB8888,
            2,
            1,
            FIF_UNKNOWN,
            1,
            uncompressed,
            &compressed,
        );
        let dir = std::env::temp_dir();
        let mut w = vec![];
        let out = extract_tex(&data, &dir, "test_argb_lz4", &mut w)
            .unwrap()
            .unwrap();
        assert!(w.is_empty(), "unexpected warnings: {w:?}");
        let img = image::open(&out).unwrap().into_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [0xff, 0x00, 0x00, 0xff]); // red
        assert_eq!(img.get_pixel(1, 0).0, [0x00, 0x00, 0xff, 0xff]); // blue
    }

    #[test]
    fn test_unsupported_format_warns() {
        // BC7 (format 12) is not yet supported; expect None + warning
        let data = build_texv(12 /* BC7 */, 4, 4, FIF_UNKNOWN, 0, 0, &[0u8; 16]);
        let dir = std::env::temp_dir();
        let mut w = vec![];
        let result = extract_tex(&data, &dir, "test_bc7", &mut w).unwrap();
        assert!(result.is_none());
        assert!(!w.is_empty(), "expected warning for unsupported format");
    }

    #[test]
    fn test_invalid_magic_rejected() {
        let bad = b"NOTV0001\0...".to_vec();
        assert!(parse_texv_header(&bad).is_err());
    }

    #[test]
    #[ignore = "requires real scene.pkg from Wallpaper Engine"]
    fn test_real_mask_extraction() {
        use crate::wallpaper::pkg::PkgArchive;
        let pkg_path = std::path::Path::new(
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960/3417620731/scene.pkg",
        );
        if !pkg_path.exists() {
            return;
        }
        let mut pkg = PkgArchive::open(pkg_path).unwrap();

        let dir = std::env::temp_dir();
        for (tex_name, stem) in [
            (
                "materials/masks/waterripple_mask_82db17cc.tex",
                "test_mask_r8",
            ),
            (
                "materials/effects/waterripplenormal.tex",
                "test_normal_argb",
            ),
        ] {
            let tex_data = pkg.read_file(tex_name).unwrap().expect("not found");
            let mut w = vec![];
            let out = extract_tex(&tex_data, &dir, stem, &mut w).unwrap();
            println!("{stem}: out={out:?} warnings={w:?}");
            assert!(w.is_empty(), "unexpected warnings for {stem}: {w:?}");
            assert!(out.is_some(), "expected output for {stem}");
        }
    }
}
