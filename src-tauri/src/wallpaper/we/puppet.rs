//! Wallpaper Engine puppet warp: a picture cut into a mesh whose corners hang
//! from a skeleton of bones, plus the animations that move those bones. WE
//! keeps it all in one `.mdl` file (`models/<name>_puppet.mdl`): the mesh
//! (`MDLV`), the skeleton (`MDLS`), attachments (`MDAT`), animations (`MDLA`),
//! morphs (`MDMP`) and world binds (`MDLE`), each with a version of its own.
//!
//! The layout follows the community reverse-engineering (apolline-scene's
//! `puppet` module and open-wallpaper-engine's `MdlParser.cpp`) checked
//! against the Workshop corpus: MDLV 16/19/23 puppets with MDLS 2–4 and MDLA
//! 3–6. Only what the harness draws is read: corner positions (in the
//! picture's pixels from its centre, y up), UVs, bone bindings, the bones'
//! rest poses and each animation's per-bone frames. Everything else is
//! skipped through the blocks' own end offsets.

use serde::Serialize;

/// Corner layout bits of a mesh's flags.
const F_NORMAL: u32 = 0x2;
const F_TANGENT: u32 = 0x4;
const F_UV: u32 = 0x8;
const F_UV2: u32 = 0x20;
const F_EXTRA4: u32 = 0x1_0000;
const F_SKIN_BLEND: u32 = 0x80_0000;
const F_SKIN_WEIGHT: u32 = 0x100_0000;

const MAX_CORNERS: usize = 1 << 20;
const MAX_BONES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Puppet {
    /// Picture size the corner positions are relative to is the layer's.
    pub corners: Vec<Corner>,
    /// Triangles in draw order (parts already applied).
    pub triangles: Vec<[u32; 3]>,
    /// Each after its parent.
    pub bones: Vec<Bone>,
    pub animations: Vec<Animation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Corner {
    /// In the picture's pixels from its centre, y up.
    pub position: [f32; 2],
    /// 0..1 from the picture's top left.
    pub uv: [f32; 2],
    pub bones: [u16; 4],
    pub weights: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Bone {
    pub parent: Option<usize>,
    /// Where it sits from its parent when nothing moves it.
    pub rest: Pose,
}

/// A bone's place from its parent: moved, turned about the view axis
/// (radians), and scaled.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Pose {
    pub position: [f32; 2],
    pub angle: f32,
    pub scale: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Animation {
    /// The id `animationlayers[].animation` refers to.
    pub id: u32,
    pub name: String,
    pub fps: f32,
    /// Frames it runs; tracks hold one more (the first again, for a loop).
    pub frames: u32,
    /// `loop`, `mirror` or `single`.
    pub mode: String,
    /// Each bone's pose per frame, in skeleton order.
    pub tracks: Vec<Vec<Pose>>,
}

impl Pose {
    /// The pose a column-major 4×4 bone matrix holds, turned only about the
    /// view axis.
    fn from_matrix(m: &[f32; 16]) -> Pose {
        let [a, b, c, d] = [m[0], m[1], m[4], m[5]];
        let flipped = a * d - b * c < 0.0;
        let sy = c.hypot(d);
        Pose {
            position: [m[12], m[13]],
            angle: b.atan2(a),
            scale: [a.hypot(b), if flipped { -sy } else { sy }],
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or_else(|| "puppet model cut short".to_string())?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.take(n).map(drop)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        let v = f32::from_le_bytes(self.take(4)?.try_into().unwrap());
        if v.is_finite() {
            Ok(v)
        } else {
            Err("puppet number is not finite".into())
        }
    }
    fn floats<const N: usize>(&mut self) -> Result<[f32; N], String> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.f32()?;
        }
        Ok(out)
    }
    fn text(&mut self) -> Result<String, String> {
        let rest = &self.b[self.at.min(self.b.len())..];
        let end = rest
            .iter()
            .position(|&c| c == 0)
            .filter(|e| *e <= 4096)
            .ok_or_else(|| "puppet name cut short".to_string())?;
        let s = String::from_utf8_lossy(&rest[..end]).into_owned();
        self.at += end + 1;
        Ok(s)
    }
    fn peek_tag(&self, tag: &[u8; 4]) -> bool {
        self.b.get(self.at..self.at + 4) == Some(tag)
    }
    /// A block's tag and four-digit version, ended by a zero byte.
    fn version(&mut self, tag: &[u8; 4]) -> Result<u32, String> {
        let head = self.take(9)?;
        if &head[..4] != tag || head[8] != 0 {
            return Err(format!("not a {} block", String::from_utf8_lossy(tag)));
        }
        std::str::from_utf8(&head[4..8])
            .ok()
            .and_then(|d| d.trim().parse().ok())
            .ok_or_else(|| format!("bad {} version", String::from_utf8_lossy(tag)))
    }
}

fn stride(flags: u32) -> usize {
    let mut s = 12;
    if flags & F_NORMAL != 0 {
        s += 12;
    }
    if flags & F_TANGENT != 0 {
        s += 16;
    }
    if flags & F_EXTRA4 != 0 {
        s += 4;
    }
    if flags & F_SKIN_BLEND != 0 {
        s += 16;
    }
    if flags & F_SKIN_WEIGHT != 0 {
        s += 16;
    }
    if flags & (F_UV | F_UV2) != 0 {
        s += 8;
    }
    if flags & F_UV2 != 0 {
        s += 8;
    }
    s
}

struct Mesh {
    corners: Vec<Corner>,
    triangles: Vec<[u32; 3]>,
    /// `(start, size)` index ranges in draw order (MDLV ≥ 21).
    parts: Vec<(u32, u32)>,
}

fn mesh(r: &mut Reader, mdlv: u32, header_flags: u32, skins: u32) -> Result<Mesh, String> {
    for _ in 0..skins {
        r.text()?;
    }
    if mdlv >= 4 {
        let fa = r.u32()?;
        if fa & 2 != 0 {
            r.u32()?;
        }
    }
    if mdlv >= 17 {
        r.skip(24)?; // bounding box
    }
    let flags = if mdlv > 14 { r.u32()? } else { header_flags };
    let st = stride(flags);
    let size = r.u32()? as usize;
    if !size.is_multiple_of(st) || size / st > MAX_CORNERS {
        return Err(format!(
            "puppet mesh size {size} does not fit stride {st} (flags {flags:#x})"
        ));
    }
    let n = size / st;
    let skinned = flags & F_SKIN_BLEND != 0;
    let mut corners = Vec::with_capacity(n);
    for _ in 0..n {
        let [x, y, _] = r.floats::<3>()?;
        if flags & F_NORMAL != 0 {
            r.skip(12)?;
        }
        if flags & F_TANGENT != 0 {
            r.skip(16)?;
        }
        if flags & F_EXTRA4 != 0 {
            r.skip(4)?;
        }
        let bones = if skinned {
            let ids = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
            ids.map(|i| i.min(u16::MAX as u32) as u16)
        } else {
            [0; 4]
        };
        let weights = if flags & F_SKIN_WEIGHT != 0 {
            r.floats::<4>()?
        } else if skinned {
            [1.0, 0.0, 0.0, 0.0]
        } else {
            [0.0; 4]
        };
        let uv = if flags & (F_UV | F_UV2) != 0 {
            r.floats::<2>()?
        } else {
            [0.0; 2]
        };
        if flags & F_UV2 != 0 {
            r.skip(8)?;
        }
        corners.push(Corner {
            position: [x, y],
            uv,
            bones,
            weights,
        });
    }
    let isize = r.u32()? as usize;
    let wide = n > u16::MAX as usize;
    let ist = if wide { 12 } else { 6 };
    if !isize.is_multiple_of(ist) {
        return Err(format!(
            "puppet index size {isize} is not a multiple of {ist}"
        ));
    }
    let mut triangles = Vec::with_capacity(isize / ist);
    for _ in 0..isize / ist {
        let t = if wide {
            [r.u32()?, r.u32()?, r.u32()?]
        } else {
            [r.u16()? as u32, r.u16()? as u32, r.u16()? as u32]
        };
        if t.iter().any(|&i| i as usize >= n) {
            return Err("puppet triangle past its corners".into());
        }
        triangles.push(t);
    }
    let mut parts = Vec::new();
    if mdlv >= 21 {
        match r.u8()? {
            0 => {}
            1 => {
                if r.u8()? != 0 {
                    r.u16()?;
                    r.u8()?;
                    let ps = r.u32()? as usize;
                    if ps != 12 * n {
                        return Err(format!("puppet extras payload {ps} != 12*{n}"));
                    }
                    r.skip(ps)?;
                }
            }
            other => return Err(format!("puppet parts marker {other}")),
        }
        if r.u8()? != 0 {
            let pb = r.u32()? as usize;
            if !pb.is_multiple_of(16) {
                return Err(format!("puppet parts bytes {pb} not a multiple of 16"));
            }
            for _ in 0..pb / 16 {
                let _id = r.u32()?;
                let _order = r.u32()?;
                let start = r.u32()?;
                let size = r.u32()?;
                parts.push((start, size));
            }
        }
        if mdlv > 21 {
            // Masks: which parts clip which; not drawn.
            for _ in 0..r.u32()? {
                r.u32()?;
                r.u32()?;
                r.text()?;
                r.u32()?;
                let a = r.u32()? as usize;
                r.skip(4 * a)?;
                let b = r.u32()? as usize;
                r.skip(4 * b)?;
            }
        }
    }
    Ok(Mesh {
        corners,
        triangles,
        parts,
    })
}

fn skeleton(r: &mut Reader) -> Result<Vec<Bone>, String> {
    let _v = r.version(b"MDLS")?;
    let end = r.u32()? as usize;
    let count = r.u16()? as usize;
    r.u16()?;
    if count == 0 || count > MAX_BONES {
        return Err(format!("puppet with {count} bones"));
    }
    let mut bones = Vec::with_capacity(count);
    for at in 0..count {
        r.text()?; // name
        r.u32()?; // simulation type
        let parent = match r.u32()? {
            p if (p as usize) < at => Some(p as usize),
            _ => None,
        };
        if r.u32()? != 64 {
            return Err("puppet bone without its matrix".into());
        }
        let m = r.floats::<16>()?;
        r.text()?; // simulation json
        bones.push(Bone {
            parent,
            rest: Pose::from_matrix(&m),
        });
    }
    // Past the bones: binds, IK and per-bone extras, laid out per version;
    // the block's end offset skips them all.
    if end < r.at || end > r.b.len() {
        return Err("puppet skeleton of the wrong size".into());
    }
    r.at = end;
    Ok(bones)
}

/// Every animation in the MDLA block. What follows each animation's frames
/// (curves, events, clips) differs between versions, so instead of walking
/// them the block is scanned for animation headers: `id u32, 0 u32, name\0,
/// mode\0, fps f32, frames u32, flags u32, bone count u32` where the mode is
/// one of WE's three and the bone count matches the skeleton; each header's
/// per-bone tracks follow directly and are validated against `frames`.
fn animations(r: &mut Reader, bones: usize) -> Result<Vec<Animation>, String> {
    let _v = r.version(b"MDLA")?;
    let end = r.u32()? as usize;
    let count = r.u32()? as usize;
    if end < r.at || end > r.b.len() {
        return Err("puppet animations of the wrong size".into());
    }
    let blk = &r.b[r.at..end];
    r.at = end;
    let mut out = Vec::new();
    if count == 0 {
        return Ok(out);
    }
    let modes: [&[u8]; 3] = [b"loop\0", b"mirror\0", b"single\0"];
    let mut i = 0;
    while i + 20 < blk.len() {
        let Some(mode) = modes.iter().find(|m| blk[i..].starts_with(m)) else {
            i += 1;
            continue;
        };
        // The name ends right before the mode; the zero u32 and id before it.
        let Some(name_end) = i.checked_sub(1).filter(|&e| blk[e] == 0) else {
            i += 1;
            continue;
        };
        let name_start = blk[..name_end]
            .iter()
            .rposition(|&c| c == 0)
            .map_or(0, |p| p + 1);
        if name_start < 8 {
            i += 1;
            continue;
        }
        let id = u32::from_le_bytes(blk[name_start - 8..name_start - 4].try_into().unwrap());
        let zero = u32::from_le_bytes(blk[name_start - 4..name_start].try_into().unwrap());
        let mut a = Reader {
            b: blk,
            at: i + mode.len(),
        };
        let (Ok(fps), Ok(frames), Ok(_flags), Ok(bc)) = (a.f32(), a.u32(), a.u32(), a.u32()) else {
            i += 1;
            continue;
        };
        if zero != 0 || bc as usize != bones || !(fps > 0.0 && fps <= 1000.0) || frames > 1_000_000
        {
            i += 1;
            continue;
        }
        let mut tracks = Vec::with_capacity(bones);
        let mut ok = true;
        for _ in 0..bones {
            let (Ok(_), Ok(size)) = (a.u32(), a.u32()) else {
                ok = false;
                break;
            };
            let size = size as usize;
            if !size.is_multiple_of(36) || size == 0 || size / 36 > frames as usize + 1 {
                ok = false;
                break;
            }
            let mut track = Vec::with_capacity(size / 36);
            for _ in 0..size / 36 {
                let Ok([x, y, _, _, _, angle, sx, sy, _]) = a.floats::<9>() else {
                    ok = false;
                    break;
                };
                track.push(Pose {
                    position: [x, y],
                    angle,
                    scale: [sx, sy],
                });
            }
            if !ok {
                break;
            }
            tracks.push(track);
        }
        if !ok {
            i += 1;
            continue;
        }
        out.push(Animation {
            id,
            name: String::from_utf8_lossy(&blk[name_start..name_end]).into_owned(),
            fps,
            frames,
            mode: String::from_utf8_lossy(&mode[..mode.len() - 1]).into_owned(),
            tracks,
        });
        i = a.at;
    }
    Ok(out)
}

/// Parse a `.mdl` puppet. Only the first mesh is kept.
pub fn parse(bytes: &[u8]) -> Result<Puppet, String> {
    let mut r = Reader { b: bytes, at: 0 };
    let mdlv = r.version(b"MDLV")?;
    if !(13..=23).contains(&mdlv) {
        return Err(format!("puppet mesh version {mdlv}"));
    }
    let header_flags = r.u32()?;
    let skins = r.u32()?;
    let meshes = r.u32()?;
    if skins == 0 || meshes == 0 {
        return Err("puppet without a mesh".into());
    }
    let first = mesh(&mut r, mdlv, header_flags, skins)?;
    for _ in 1..meshes {
        mesh(&mut r, mdlv, header_flags, skins)?;
    }
    let triangles = if first.parts.is_empty() {
        first.triangles
    } else {
        let mut out = Vec::with_capacity(first.triangles.len());
        for (start, size) in &first.parts {
            let (s, n) = (*start as usize / 3, *size as usize / 3);
            out.extend(first.triangles.iter().skip(s).take(n));
        }
        out
    };
    let bones = if r.peek_tag(b"MDLS") {
        skeleton(&mut r)?
    } else {
        Vec::new()
    };
    if first.corners.iter().any(|c| {
        c.weights.iter().any(|w| *w > 0.0) && c.bones.iter().any(|&b| b as usize >= bones.len())
    }) {
        return Err("puppet corner on a bone it doesn't have".into());
    }
    if r.peek_tag(b"MDAT") {
        r.version(b"MDAT")?;
        let end = r.u32()? as usize;
        if end < r.at || end > r.b.len() {
            return Err("puppet attachments of the wrong size".into());
        }
        r.at = end;
    }
    let animations = if !bones.is_empty() && r.peek_tag(b"MDLA") {
        animations(&mut r, bones.len())?
    } else {
        Vec::new()
    };
    Ok(Puppet {
        corners: first.corners,
        triangles,
        bones,
        animations,
    })
}

fn round(v: f32, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v as f64 * k).round() / k
}

impl Puppet {
    /// The compact form the scene harness loads: flat arrays, rounded.
    pub fn harness_json(&self) -> serde_json::Value {
        let pose = |p: &Pose| -> Vec<f64> {
            vec![
                round(p.position[0], 3),
                round(p.position[1], 3),
                round(p.angle, 5),
                round(p.scale[0], 5),
                round(p.scale[1], 5),
            ]
        };
        serde_json::json!({
            "pos": self.corners.iter().flat_map(|c| c.position.map(|v| round(v, 2))).collect::<Vec<_>>(),
            "uv": self.corners.iter().flat_map(|c| c.uv.map(|v| round(v, 5))).collect::<Vec<_>>(),
            "bones": self.corners.iter().flat_map(|c| c.bones).collect::<Vec<_>>(),
            "weights": self.corners.iter().flat_map(|c| c.weights.map(|v| round(v, 4))).collect::<Vec<_>>(),
            "tris": self.triangles.iter().flatten().collect::<Vec<_>>(),
            "skeleton": self.bones.iter().map(|b| serde_json::json!({
                "parent": b.parent,
                "rest": pose(&b.rest),
            })).collect::<Vec<_>>(),
            "animations": self.animations.iter().map(|a| serde_json::json!({
                "id": a.id,
                "fps": a.fps,
                "frames": a.frames,
                "mode": a.mode,
                "tracks": a.tracks.iter().map(|t| t.iter().flat_map(&pose).collect::<Vec<_>>()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }
    fn u32s(out: &mut Vec<u8>, v: &[u32]) {
        for x in v {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    fn f32s(out: &mut Vec<u8>, v: &[f32]) {
        for x in v {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }

    /// A one-triangle MDLV0023 puppet with two bones and one animation,
    /// laid out like the Workshop files (bbox, skin + weights, parts, masks,
    /// MDLS0004 with trailing bytes, MDLA0006 with trailing bytes).
    fn sample() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"MDLV0023\0");
        u32s(&mut b, &[0x180_0009, 1, 1]);
        text(&mut b, "materials/p.json");
        u32s(&mut b, &[0]); // flag_a
        f32s(&mut b, &[0.0; 6]); // bbox
        u32s(&mut b, &[F_UV | F_SKIN_BLEND | F_SKIN_WEIGHT]);
        let corners = [
            ([-10.0f32, -10.0], [0.0f32, 1.0]),
            ([10.0, -10.0], [1.0, 1.0]),
            ([0.0, 10.0], [0.5, 0.0]),
        ];
        u32s(&mut b, &[(corners.len() * 52) as u32]);
        for (i, (p, uv)) in corners.iter().enumerate() {
            f32s(&mut b, &[p[0], p[1], 0.0]);
            u32s(&mut b, &[i as u32 % 2, 0, 0, 0]);
            f32s(&mut b, &[1.0, 0.0, 0.0, 0.0]);
            f32s(&mut b, uv);
        }
        u32s(&mut b, &[6]);
        b.extend_from_slice(&[0, 0, 1, 0, 2, 0]);
        b.push(0); // no extras
        b.push(1); // parts
        u32s(&mut b, &[16, 7, 0, 0, 3]);
        u32s(&mut b, &[0]); // masks
                            // MDLS
        let mdls_at = b.len();
        b.extend_from_slice(b"MDLS0004\0");
        u32s(&mut b, &[0]); // end, patched below
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        for (i, x) in [0.0f32, 5.0].iter().enumerate() {
            text(&mut b, "bone");
            u32s(&mut b, &[0, if i == 0 { u32::MAX } else { 0 }, 64]);
            let mut m = [0.0f32; 16];
            m[0] = 1.0;
            m[5] = 1.0;
            m[10] = 1.0;
            m[15] = 1.0;
            m[12] = *x;
            f32s(&mut b, &m);
            text(&mut b, "");
        }
        b.extend_from_slice(&[9, 9, 9]); // trailing per-version extras
        let end = b.len() as u32;
        b[mdls_at + 9..mdls_at + 13].copy_from_slice(&end.to_le_bytes());
        // MDLA
        let mdla_at = b.len();
        b.extend_from_slice(b"MDLA0006\0");
        u32s(&mut b, &[0, 1]);
        u32s(&mut b, &[1678, 0]);
        text(&mut b, "idle");
        text(&mut b, "loop");
        f32s(&mut b, &[30.0]);
        u32s(&mut b, &[2, 0, 2]);
        for bone in 0..2u32 {
            u32s(&mut b, &[0, 3 * 36]);
            for f in 0..3 {
                f32s(
                    &mut b,
                    &[
                        bone as f32 + f as f32,
                        0.0,
                        0.0,
                        0.0,
                        0.0,
                        0.5,
                        1.0,
                        1.0,
                        1.0,
                    ],
                );
            }
        }
        b.extend_from_slice(&[0, 0, 0, 0, 0, 7, 7]); // curves/events, unread
        let end = b.len() as u32;
        b[mdla_at + 9..mdla_at + 13].copy_from_slice(&end.to_le_bytes());
        b.push(0);
        b
    }

    #[test]
    fn parses_mesh_skeleton_and_animation() {
        let p = parse(&sample()).expect("parse");
        assert_eq!(p.corners.len(), 3);
        assert_eq!(p.corners[2].position, [0.0, 10.0]);
        assert_eq!(p.corners[2].uv, [0.5, 0.0]);
        assert_eq!(p.corners[1].bones[0], 1);
        assert_eq!(p.triangles, vec![[0, 1, 2]]);
        assert_eq!(p.bones.len(), 2);
        assert_eq!(p.bones[1].parent, Some(0));
        assert_eq!(p.bones[1].rest.position, [5.0, 0.0]);
        assert_eq!(p.animations.len(), 1);
        let a = &p.animations[0];
        assert_eq!(
            (a.id, a.name.as_str(), a.mode.as_str(), a.fps, a.frames),
            (1678, "idle", "loop", 30.0, 2)
        );
        assert_eq!(a.tracks.len(), 2);
        assert_eq!(a.tracks[1][2].position, [3.0, 0.0]);
        assert_eq!(a.tracks[1][2].angle, 0.5);
    }

    #[test]
    fn harness_json_is_flat() {
        let j = parse(&sample()).unwrap().harness_json();
        assert_eq!(j["pos"].as_array().unwrap().len(), 6);
        assert_eq!(j["tris"], serde_json::json!([0, 1, 2]));
        assert_eq!(j["skeleton"][1]["parent"], 0);
        assert_eq!(
            j["animations"][0]["tracks"][1].as_array().unwrap().len(),
            15
        );
    }

    #[test]
    fn rejects_other_files() {
        assert!(parse(b"MDLV0099\0").is_err());
        assert!(parse(b"hello").is_err());
    }

    #[test]
    fn pose_from_matrix_reads_rotation_and_scale() {
        let (s, c) = (0.5f32.sin(), 0.5f32.cos());
        let mut m = [0.0; 16];
        m[0] = 2.0 * c;
        m[1] = 2.0 * s;
        m[4] = -3.0 * s;
        m[5] = 3.0 * c;
        m[12] = 7.0;
        m[13] = -1.0;
        let p = Pose::from_matrix(&m);
        assert!((p.angle - 0.5).abs() < 1e-6);
        assert!((p.scale[0] - 2.0).abs() < 1e-5 && (p.scale[1] - 3.0).abs() < 1e-5);
        assert_eq!(p.position, [7.0, -1.0]);
    }
}
