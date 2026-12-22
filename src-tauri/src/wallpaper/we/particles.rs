//! WE particle system → Mural ParticleConfig + procedural GLSL.

use std::collections::HashMap;
use std::path::Path;

use super::helpers::we_visible;
use super::transform::parse_we_vec3;
use crate::wallpaper::manifest::{
    BlendMode, ColorStop, LayerDef, LayerTransform, LayerType, ParticleConfig, VideoFit,
};
use crate::wallpaper::pkg::PkgArchive;

/// The drawn quad width per unit of authored particle size.
pub(super) const WE_PARTICLE_SIZE_FACTOR: f64 = 0.5;

/// Convert a WE particle object to a Mural Particle layer.
///
/// Parses the WE particle JSON and generates a `ParticleConfig` plus a
/// procedural GLSL fragment shader that simulates the particles. The scene
/// converts objects with `convert_particle_system`, which adds child systems.
#[cfg(test)]
pub fn convert_particle_object(
    particle_val: &serde_json::Value,
    obj: &super::types::WeObject,
    layer_id: &str,
    obj_name: &str,
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    warnings: &mut Vec<String>,
    canvas_w: f64,
    canvas_h: f64,
) -> Option<LayerDef> {
    let particle_json = load_particle_json(particle_val, obj_name, pkg, we_dir, warnings)?;
    convert_particle_json(
        &particle_json,
        obj,
        layer_id,
        obj_name,
        pkg,
        we_dir,
        dest,
        warnings,
        canvas_w,
        canvas_h,
    )
}

/// How many levels of static child systems are converted below an object's
/// own system.
const MAX_CHILD_DEPTH: usize = 4;

/// Where a converted particle object's layers are written and read from.
pub struct ParticleContext<'a> {
    pub pkg: &'a mut PkgArchive,
    pub we_dir: &'a Path,
    pub dest: &'a Path,
    pub warnings: &'a mut Vec<String>,
    pub canvas_w: f64,
    pub canvas_h: f64,
}

/// Convert a WE particle object with its static child systems: the object's
/// own layer first (id `layer_id`), each static child's layer right after its
/// parent's, depth first (`<parent id>-child-<n>`, n its index in the
/// parent's `children`). Empty when the object's own system is not
/// converted. Event-driven children are left out, with one warning.
pub fn convert_particle_system(
    particle_val: &serde_json::Value,
    obj: &super::types::WeObject,
    layer_id: &str,
    obj_name: &str,
    ctx: &mut ParticleContext,
) -> Vec<LayerDef> {
    let mut layers = Vec::new();
    let Some(json) = load_particle_json(particle_val, obj_name, ctx.pkg, ctx.we_dir, ctx.warnings)
    else {
        return layers;
    };
    let Some(layer) = convert_particle_json(
        &json,
        obj,
        layer_id,
        obj_name,
        ctx.pkg,
        ctx.we_dir,
        ctx.dest,
        ctx.warnings,
        ctx.canvas_w,
        ctx.canvas_h,
    ) else {
        return layers;
    };
    layers.push(layer);
    let mut ancestors: Vec<String> = particle_val
        .as_str()
        .map(str::to_string)
        .into_iter()
        .collect();
    let mut not_converted = 0;
    convert_static_children(
        &json,
        obj,
        layer_id,
        obj_name,
        1,
        &mut ancestors,
        &mut not_converted,
        &mut layers,
        ctx,
    );
    if not_converted > 0 {
        ctx.warnings.push(format!(
            "Particle '{obj_name}': {not_converted} event-driven child system(s) not converted"
        ));
    }
    layers
}

/// Convert the static children of one system (at nesting `depth`, 1 for the
/// object's own children) and theirs, appending their layers.
#[allow(clippy::too_many_arguments)]
fn convert_static_children(
    particle_json: &serde_json::Value,
    obj: &super::types::WeObject,
    layer_id: &str,
    name: &str,
    depth: usize,
    ancestors: &mut Vec<String>,
    not_converted: &mut usize,
    layers: &mut Vec<LayerDef>,
    ctx: &mut ParticleContext,
) {
    let (children, events) = static_children(particle_json, obj, ctx.canvas_w, ctx.canvas_h);
    *not_converted += events;
    for (n, path, child_obj) in children {
        // A system that (directly or not) contains itself would never end;
        // a chain deeper than the cap is cut there.
        if ancestors.contains(&path) || depth > MAX_CHILD_DEPTH {
            ctx.warnings.push(format!(
                "Particle '{name}': child system '{path}' nests itself or deeper than {MAX_CHILD_DEPTH} levels, not converted"
            ));
            continue;
        }
        let child_id = format!("{layer_id}-child-{n}");
        let stem = Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let child_name = format!("{name} / {stem}");
        let path_val = serde_json::Value::String(path.clone());
        let Some(json) =
            load_particle_json(&path_val, &child_name, ctx.pkg, ctx.we_dir, ctx.warnings)
        else {
            continue;
        };
        let Some(layer) = convert_particle_json(
            &json,
            &child_obj,
            &child_id,
            &child_name,
            ctx.pkg,
            ctx.we_dir,
            ctx.dest,
            ctx.warnings,
            ctx.canvas_w,
            ctx.canvas_h,
        ) else {
            continue;
        };
        layers.push(layer);
        ancestors.push(path);
        convert_static_children(
            &json,
            &child_obj,
            &child_id,
            &child_name,
            depth + 1,
            ancestors,
            not_converted,
            layers,
            ctx,
        );
        ancestors.pop();
    }
}

/// The static child systems of a particle definition, as (index in
/// `children`, particle file path, the object each runs as), and how many
/// other (event-driven) children there are. WE spawns a static child once at
/// its parent's origin, with the entry's origin/angles/scale as its local
/// transform; an absent or null `type` is static.
pub fn static_children(
    particle_json: &serde_json::Value,
    obj: &super::types::WeObject,
    canvas_w: f64,
    canvas_h: f64,
) -> (Vec<(usize, String, super::types::WeObject)>, usize) {
    let mut statics = Vec::new();
    let mut events = 0;
    let entries = particle_json.get("children").and_then(|v| v.as_array());
    for (n, entry) in entries.into_iter().flatten().enumerate() {
        let is_static = match entry.get("type") {
            None | Some(serde_json::Value::Null) => true,
            Some(t) => t.as_str() == Some("static"),
        };
        if !is_static {
            events += 1;
            continue;
        }
        let Some(path) = entry.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let mut child = compose_child_transform(obj, entry, canvas_w, canvas_h);
        child.instanceoverride = child_instance_override(obj, entry);
        statics.push((n, path.to_string(), child));
    }
    (statics, events)
}

/// The instance overrides (count, rate, size, speed, alpha, lifetime,
/// colorn, ... and their scripts) a static child system runs with: all of
/// its parent's. The one place this is decided.
fn child_instance_override(
    parent: &super::types::WeObject,
    _child_entry: &serde_json::Value,
) -> serde_json::Value {
    parent.instanceoverride.clone()
}

/// The parent object with a child entry's local transform composed in
/// (parent * child): the child's origin is placed through the parent's scale
/// and rotation, scales multiply and z angles add, so the child's model
/// matrix equals the parent's times the child's local one. A child entry
/// without origin, scale or angles gets exactly the parent's transform.
///
/// A rotated child under a non-uniformly scaled parent shears, which
/// origin/scale/angle cannot express; scales are then still multiplied
/// componentwise and angles added, an approximation.
fn compose_child_transform(
    parent: &super::types::WeObject,
    entry: &serde_json::Value,
    canvas_w: f64,
    canvas_h: f64,
) -> super::types::WeObject {
    let mut child = parent.clone();
    let local = |k: &str| entry.get(k).and_then(parse_we_vec3);
    let (c_origin, c_scale, c_angles) = (local("origin"), local("scale"), local("angles"));
    if c_origin.is_none() && c_scale.is_none() && c_angles.is_none() {
        return child;
    }
    // The parent's transform as convert_particle_json reads it.
    let [ox, oy, oz] =
        parse_we_vec3(&parent.origin).unwrap_or([canvas_w / 2.0, canvas_h / 2.0, 0.0]);
    let [sx, sy, sz] = parse_we_vec3(&parent.scale).unwrap_or([1.0, 1.0, 1.0]);
    let [ax, ay, az] = parse_we_vec3(&parent.angles).unwrap_or([0.0, 0.0, 0.0]);
    let [cx, cy, cz] = c_origin.unwrap_or([0.0, 0.0, 0.0]);
    let [csx, csy, csz] = c_scale.unwrap_or([1.0, 1.0, 1.0]);
    let [cax, cay, caz] = c_angles.unwrap_or([0.0, 0.0, 0.0]);
    // world = origin + Rz(az) * (scale ∘ local), WE y-up, CCW positive.
    let (cos_a, sin_a) = (az.cos(), az.sin());
    let (lx, ly) = (cx * sx, cy * sy);
    let v3 = |[x, y, z]: [f64; 3]| serde_json::Value::String(format!("{x} {y} {z}"));
    child.origin = v3([
        ox + lx * cos_a - ly * sin_a,
        oy + lx * sin_a + ly * cos_a,
        oz + cz * sz,
    ]);
    child.scale = v3([sx * csx, sy * csy, sz * csz]);
    child.angles = v3([ax + cax, ay + cay, az + caz]);
    child
}

/// The particle definition a particle value names: a path into the pkg, the
/// wallpaper directory or Wallpaper Engine's assets (the lookup materials
/// use), or the definition itself inline.
fn load_particle_json(
    particle_val: &serde_json::Value,
    obj_name: &str,
    pkg: &mut PkgArchive,
    we_dir: &Path,
    warnings: &mut Vec<String>,
) -> Option<serde_json::Value> {
    // Parse particle JSON - WE stores a path to a .json file or inline data
    let particle_json = if let Some(s) = particle_val.as_str() {
        // It's a path to a particle file in the pkg
        match pkg.read_file(s) {
            Ok(Some(bytes)) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(v) => v,
                Err(e) => {
                    warnings.push(format!(
                        "Particle '{}': parse error: {} — skipped",
                        obj_name, e
                    ));
                    return None;
                }
            },
            _ => {
                // Try filesystem
                // Then the wallpaper directory, then WE's assets.
                let fs_path = std::iter::once(we_dir.join(s))
                    .chain(
                        super::assets::find_we_assets_dir().and_then(|d| Some(d.parent()?.join(s))),
                    )
                    .find(|p| p.exists())
                    .unwrap_or_else(|| we_dir.join(s));
                if fs_path.exists() {
                    match std::fs::read_to_string(&fs_path) {
                        Ok(content) => match serde_json::from_str(&content) {
                            Ok(v) => v,
                            Err(e) => {
                                warnings.push(format!(
                                    "Particle '{}': parse error: {} — skipped",
                                    obj_name, e
                                ));
                                return None;
                            }
                        },
                        Err(e) => {
                            warnings.push(format!(
                                "Particle '{}': read error: {} — skipped",
                                obj_name, e
                            ));
                            return None;
                        }
                    }
                } else {
                    warnings.push(format!(
                        "Particle '{}': file '{}' not found — skipped",
                        obj_name, s
                    ));
                    return None;
                }
            }
        }
    } else {
        particle_val.clone()
    };
    Some(particle_json)
}

/// Convert a loaded WE particle definition to a Mural Particle layer.
#[allow(clippy::too_many_arguments)]
fn convert_particle_json(
    particle_json: &serde_json::Value,
    obj: &super::types::WeObject,
    layer_id: &str,
    obj_name: &str,
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    warnings: &mut Vec<String>,
    canvas_w: f64,
    canvas_h: f64,
) -> Option<LayerDef> {
    // Helper: find an initializer entry by name
    let find_init = |name: &str| -> Option<&serde_json::Value> {
        particle_json
            .get("initializer")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(name))
            })
    };

    // Per-instance overrides: multipliers applied on top of the preset defaults.
    let inst = &obj.instanceoverride;
    let inst_count = inst.get("count").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let inst_rate = inst.get("rate").and_then(|v| v.as_f64()).unwrap_or(1.0);
    // The object's scale is WE's model matrix for the whole system: it scales
    // emitter offsets, velocities and the particle quads alike.
    let [obj_sx, obj_sy, obj_sz] = parse_we_vec3(&obj.scale).unwrap_or([1.0, 1.0, 1.0]);
    let obj_size_scale = (obj_sx * obj_sy).abs().sqrt();
    let inst_size = inst.get("size").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let inst_speed = inst.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let inst_alpha = inst.get("alpha").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let inst_life = inst.get("lifetime").and_then(|v| v.as_f64()).unwrap_or(1.0);
    // colorn: optional RGB 0-1 color override (replaces per-particle random colors).
    let inst_colorn: Option<[f64; 3]> = inst.get("colorn").and_then(|v| v.as_str()).and_then(|s| {
        let parts: Vec<f64> = s
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        if parts.len() >= 3 {
            Some([parts[0], parts[1], parts[2]])
        } else {
            None
        }
    });

    // Extract particle parameters — WE uses flat keys OR initializer/emitter arrays.
    let count = {
        let base = particle_json
            .get("count")
            .or_else(|| particle_json.get("maxcount"))
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as f64;
        ((base * inst_count).round() as u32).max(1)
    };

    // Lifetime from lifetimerandom initializer or flat "lifetime" key, scaled by inst_life.
    let (lifetime_min, lifetime_max) = {
        let (mn, mx) = find_init("lifetimerandom")
            .map(|e| {
                (
                    e.get("min").and_then(|v| v.as_f64()).unwrap_or(2.0),
                    e.get("max").and_then(|v| v.as_f64()).unwrap_or(3.0),
                )
            })
            .unwrap_or_else(|| {
                let mn = particle_json
                    .get("lifetime")
                    .and_then(|v| v.get("min").and_then(|w| w.as_f64()).or_else(|| v.as_f64()))
                    .unwrap_or(2.0);
                let mx = particle_json
                    .get("lifetime")
                    .and_then(|v| v.get("max"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(mn * 1.5);
                (mn, mx)
            });
        (mn * inst_life, mx * inst_life)
    };

    // Size from sizerandom initializer (px at scene resolution → converted to 1080p px).
    // WE sizerandom: each particle spawns with a random size in [min, max] and keeps it.
    // Scale from scene pixels to 1080p-equivalent pixels for the harness vertex shader.
    let (size_start, size_min_opt) = find_init("sizerandom")
        .map(|e| {
            let max_scene = e.get("max").and_then(|v| v.as_f64()).unwrap_or(20.0);
            let min_scene = e.get("min").and_then(|v| v.as_f64());
            let size_max_1080p = max_scene * 1080.0 / canvas_h;
            let size_min_1080p = min_scene.map(|m| m * 1080.0 / canvas_h);
            (size_max_1080p, size_min_1080p)
        })
        .unwrap_or_else(|| {
            let s = particle_json
                .get("size")
                .and_then(|v| {
                    v.get("start")
                        .and_then(|w| w.as_f64())
                        .or_else(|| v.as_f64())
                })
                .unwrap_or(10.0);
            (s * 1080.0 / canvas_h, None)
        });
    // Apply instance size multiplier, then derive sizeEnd. WE's particle
    // vertex data carries half the authored size (the quad spans `size / 2`,
    // as CaptSilver/wallpaper-scene-renderer feeds genericparticle.vert); the
    // full size drew Ender Jellyfish 3140318938's sprites 2x too wide.
    let size_start = size_start * inst_size * WE_PARTICLE_SIZE_FACTOR;
    let size_min_opt = size_min_opt.map(|s| s * inst_size * WE_PARTICLE_SIZE_FACTOR);
    // sizeEnd = sizeStart so particles keep their birth size (WE default behaviour).
    let size_end = size_start;

    // Velocity: extract directional range from velocityrandom (pixels/s → UV/s).
    // WE coordinate system: x+ = right, y+ = up.
    // Our UV coordinate system has y=0 at the top, so negate y.
    // We also need to apply the object's rotation to the velocity vectors.
    let obj_z_angle = parse_we_vec3(&obj.angles).map(|[_, _, z]| z).unwrap_or(0.0);
    let (cos_a, sin_a) = (obj_z_angle.cos(), obj_z_angle.sin());
    // Rotate a 2D vector by the object's z-angle (WE y-up, so rotation is CCW).
    let rotate_vel =
        |vx: f64, vy: f64| -> [f64; 2] { [vx * cos_a - vy * sin_a, vx * sin_a + vy * cos_a] };
    let parse_vel2 = |s: &str| -> Option<[f64; 2]> {
        let v: Vec<f64> = s
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        if v.len() >= 2 {
            // Apply object rotation to the local velocity, then convert WE px/s → UV/s.
            // Negate y because WE y+ is up but UV y+ is down.
            let [rx, ry] = rotate_vel(v[0] * obj_sx, v[1] * obj_sy);
            Some([rx / canvas_w, -ry / canvas_h])
        } else {
            None
        }
    };
    let vel_dir: Option<([f64; 2], [f64; 2])> = find_init("velocityrandom").and_then(|e| {
        let min_str = e.get("min").and_then(|v| v.as_str())?;
        let max_str = e.get("max").and_then(|v| v.as_str())?;
        let vmin = parse_vel2(min_str)?;
        let vmax = parse_vel2(max_str)?;
        Some((
            [vmin[0].min(vmax[0]), vmin[1].min(vmax[1])],
            [vmin[0].max(vmax[0]), vmin[1].max(vmax[1])],
        ))
    });

    // Scalar speed fallback — used by random-direction path when vel_dir is None.
    // Apply inst_speed to both vel_dir components and scalar speed.
    let vel_dir = vel_dir.map(|([xmin, ymin], [xmax, ymax])| {
        (
            [xmin * inst_speed, ymin * inst_speed],
            [xmax * inst_speed, ymax * inst_speed],
        )
    });
    let (speed_min, speed_max) = vel_dir
        .map(|([xmin, ymin], [xmax, ymax])| {
            let mag_min = (xmin.powi(2) + ymin.powi(2)).sqrt();
            let mag_max = (xmax.powi(2) + ymax.powi(2)).sqrt();
            (mag_min.min(mag_max), mag_min.max(mag_max))
        })
        .unwrap_or_else(|| {
            // No directional velocity — try explicit "speed" key, then fall back to turbulence
            // operator speed (most WE presets without velocityrandom use turbulence for movement).
            let mn = particle_json
                .get("speed")
                .and_then(|v| v.get("min").and_then(|w| w.as_f64()).or_else(|| v.as_f64()));
            let mx = particle_json
                .get("speed")
                .and_then(|v| v.get("max").and_then(|v| v.as_f64()));
            let (mn, mx) = if let Some(mn) = mn {
                (mn, mx.unwrap_or(mn * 1.5))
            } else {
                // Fall back to turbulence operator speed range (px/s → UV/s via canvas_w).
                let turb = particle_json
                    .get("operator")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| {
                        arr.iter()
                            .find(|e| e.get("name").and_then(|n| n.as_str()) == Some("turbulence"))
                    });
                let t_min = turb
                    .and_then(|t| t.get("speedmin").and_then(|v| v.as_f64()))
                    .unwrap_or(30.0);
                let t_max = turb
                    .and_then(|t| t.get("speedmax").and_then(|v| v.as_f64()))
                    .unwrap_or(t_min * 1.5);
                (t_min / canvas_w, t_max / canvas_w)
            };
            (
                mn * inst_speed * obj_size_scale,
                mx * inst_speed * obj_size_scale,
            )
        });

    // Gravity from movement operator
    let gravity_y = particle_json
        .get("operator")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|e| e.get("name").and_then(|n| n.as_str()) == Some("movement"))
        })
        .and_then(|e| e.get("gravity").and_then(|v| v.as_str()))
        .and_then(|s| {
            let parts: Vec<f64> = s
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            parts.get(1).copied()
        })
        .unwrap_or(0.0);
    // WE Y gravity is in screen pixels/s² (up = positive). Convert to UV/s².
    // Negate y because our UV has y=0 at the top.
    let gravity = [0.0f64, -gravity_y * obj_sy / canvas_h];

    // Color gradient from colorrandom initializer or legacy keys.
    // Apply inst_alpha (overall opacity scale) and inst_colorn (color override) on top.
    let color_gradient = {
        let mut grad = extract_color_gradient(particle_json);
        if let Some([cr, cg, cb]) = inst_colorn {
            // colorn replaces the RGB of every gradient stop; alpha is preserved.
            for stop in &mut grad {
                let r = (cr * 255.0).round() as u8;
                let g = (cg * 255.0).round() as u8;
                let b = (cb * 255.0).round() as u8;
                stop.color = format!("#{:02x}{:02x}{:02x}", r, g, b);
            }
        }
        // alpharandom: each particle's initial alpha is random in [min, max]
        // (linux-wallpaperengine's defaults: 0.05..1); use the mean.
        let alpha_init = find_init("alpharandom")
            .map(|e| {
                let mn = e.get("min").and_then(|v| v.as_f64()).unwrap_or(0.05);
                let mx = e.get("max").and_then(|v| v.as_f64()).unwrap_or(1.0);
                (mn + mx) / 2.0
            })
            .unwrap_or(1.0);
        let alpha_scale = inst_alpha * alpha_init;
        if (alpha_scale - 1.0).abs() > 0.001 {
            for stop in &mut grad {
                stop.alpha *= alpha_scale;
            }
        }
        // If no gradient from preset but we have a colorn, create a simple two-stop gradient.
        if grad.is_empty() {
            if let Some([cr, cg, cb]) = inst_colorn {
                let r = (cr * 255.0).round() as u8;
                let g = (cg * 255.0).round() as u8;
                let b = (cb * 255.0).round() as u8;
                let hex = format!("#{:02x}{:02x}{:02x}", r, g, b);
                grad.push(ColorStop {
                    t: 0.0,
                    color: hex.clone(),
                    alpha: inst_alpha,
                });
                grad.push(ColorStop {
                    t: 1.0,
                    color: hex,
                    alpha: 0.0,
                });
            }
        }
        grad
    };
    let has_colorrandom = !color_gradient.is_empty();

    // Animation mode: "sequence" cycles frames over time (e.g. flapping wings);
    // anything else picks a random frame per particle.
    let is_sequence = particle_json
        .get("animationmode")
        .and_then(|v| v.as_str())
        .map(|s| s == "sequence")
        .unwrap_or(false);

    // Sprite texture — extracted from the material referenced by the particle JSON
    let sprite = extract_sprite(pkg, we_dir, dest, layer_id, particle_json, warnings);

    // Blending mode from the particle material JSON.
    // "translucent" = standard alpha-over compositing; anything else = additive.
    let material_pass: Option<serde_json::Value> = particle_json
        .get("material")
        .and_then(|v| v.as_str())
        .and_then(|mat_path| {
            let mat_bytes = pkg
                .read_file(mat_path)
                .ok()
                .flatten()
                .or_else(|| std::fs::read(we_dir.join(mat_path)).ok())
                .or_else(|| {
                    super::assets::find_we_assets_dir()
                        .and_then(|d| std::fs::read(d.parent()?.join(mat_path)).ok())
                })?;
            let mat: serde_json::Value = serde_json::from_slice(&mat_bytes).ok()?;
            mat.get("passes")?.get(0).cloned()
        });
    // genericparticle's REFRACT combo multiplies the sprite by the scene
    // behind it; `g_Overbright` scales its colour.
    let refract = material_pass
        .as_ref()
        .and_then(|m| m.get("combos")?.get("REFRACT")?.as_i64())
        .is_some_and(|v| v != 0);
    let overbright = material_pass
        .as_ref()
        .and_then(|m| {
            let v = m
                .get("constantshadervalues")?
                .get("ui_editor_properties_overbright")?;
            v.get("value").unwrap_or(v).as_f64()
        })
        .unwrap_or(1.0);
    let is_additive = {
        let mat_blending = particle_json
            .get("material")
            .and_then(|v| v.as_str())
            .and_then(|mat_path| {
                // Try pkg first, then filesystem, then WE global assets
                let mat_bytes = pkg
                    .read_file(mat_path)
                    .ok()
                    .flatten()
                    .or_else(|| std::fs::read(we_dir.join(mat_path)).ok())
                    .or_else(|| {
                        super::assets::find_we_assets_dir()
                            .and_then(|d| std::fs::read(d.parent()?.join(mat_path)).ok())
                    })?;
                let mat: serde_json::Value = serde_json::from_slice(&mat_bytes).ok()?;
                mat.get("passes")?
                    .get(0)?
                    .get("blending")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            });
        mat_blending.as_deref() != Some("translucent")
    };

    // Sprite sheet grid dimensions: use alpha-channel gap detection on the extracted PNG.
    // WE sprite sheets can be 1D horizontal strips or 2D grids (cols × rows).
    // An animated texture's own frame table (TEXS) wins over gap detection:
    // 3140318938's jellyfish sheet (18 frames on 4038x1869) has no alpha gaps,
    // so every particle drew the whole sheet.
    let (sprite, sheet_grid) = match sprite {
        Some((name, grid)) => (Some(name), grid),
        None => (None, None),
    };
    let (sprite_cols, sprite_rows) = if let Some(ref sprite_name) = sprite {
        let sprite_path = dest.join(sprite_name);
        match sheet_grid
            .and_then(|g| super::scene::crop_to_sprite_grid(&sprite_path, &g, warnings))
        {
            Some(sheet) => (sheet.cols, sheet.rows),
            None => count_sprite_grid(&sprite_path),
        }
    } else {
        (1, 1)
    };

    // Emitter type from emitter array (sphererandom → sphere, else box)
    let emitter_type = particle_json
        .get("emitter")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|e| e.get("name").and_then(|n| n.as_str()))
        .map(|s| {
            if s.contains("sphere") {
                "sphere"
            } else {
                "box"
            }
            .to_string()
        })
        .unwrap_or_else(|| "box".to_string());

    // Emission rate from emitter array or fallback
    let rate = particle_json
        .get("emitter")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|e| e.get("rate").and_then(|r| r.as_f64()))
        .map(|r| r * inst_rate)
        .unwrap_or_else(|| {
            if lifetime_min > 0.0 {
                count as f64 / lifetime_min
            } else {
                10.0
            }
        });

    // Emitter centre and radius.
    // WE particle emitters have a local origin offset (in object-local space, before
    // the object's rotation and scale) and a distancemax radius.
    // Transform: local_offset → scale → rotate(obj_z_angle) → translate(obj_world_center).
    let obj_scale = parse_we_vec3(&obj.scale).unwrap_or([1.0, 1.0, 1.0]);
    let (sx, sy) = (obj_scale[0], obj_scale[1]);

    let we_emitter = particle_json
        .get("emitter")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first());

    let local_emitter_offset = we_emitter
        .and_then(|e| e.get("origin"))
        .and_then(|v| parse_we_vec3(v))
        .map(|[lx, ly, _]| [lx, ly])
        .unwrap_or([0.0, 0.0]);

    let emitter_origin = {
        // WE uses a y-UP coordinate system (origin at BOTTOM-LEFT, y increases upward).
        // Object origins and emitter local offsets are all in this y-up world space.
        let [ox, oy, _] =
            parse_we_vec3(&obj.origin).unwrap_or([canvas_w / 2.0, canvas_h / 2.0, 0.0]);
        // 1. Scale local offset (local y-up space)
        let scaled_x = local_emitter_offset[0] * sx;
        let scaled_y = local_emitter_offset[1] * sy;
        // 2. Rotate by obj z-angle (CCW positive in y-up space)
        let world_dx = scaled_x * cos_a - scaled_y * sin_a;
        let world_dy = scaled_x * sin_a + scaled_y * cos_a;
        // 3. Add rotated offset to y-up world position.
        let wx = ox + world_dx;
        let wy = oy + world_dy;
        // 4. Convert y-up world coords to UV (y-down: 0=top, 1=bottom).
        let ux = (wx / canvas_w).clamp(0.0, 1.0);
        let uy = (1.0 - wy / canvas_h).clamp(0.0, 1.0);
        if (ux - 0.5).abs() < 0.01 && (uy - 0.5).abs() < 0.01 {
            None // on-centre; omit to keep JSON smaller
        } else {
            Some([ux, uy])
        }
    };

    // Sphere emitter radii: WE emitter has a `distancemax` scalar radius and a `directions`
    // vec3 that scales the ellipsoid per axis.  After applying the object's scale and rotation,
    // the emitter maps to screen-space UV ellipse radii [rx, ry].
    //
    //   local-space ellipse half-extents:  [distancemax * dir.x, distancemax * dir.y]
    //   scaled by object scale [sx, sy]:   [dist * dir.x * sx, dist * dir.y * sy]
    //   rotated by object z-angle (CCW):   screen_x <- scaled_y rotated, screen_y <- scaled_x rotated
    //     (full 2D rotation: screen_rx = sqrt((scaled_x*cos - scaled_y*sin)^2 + ...) — approximate
    //     with axis-aligned bounding box of the rotated ellipse.)
    let emitter_radius: Option<[f64; 2]> = we_emitter.and_then(|e| {
        let dist = e.get("distancemax").and_then(|v| v.as_f64())?;
        let dirs = e
            .get("directions")
            .and_then(|v| v.as_str())
            .and_then(|s| {
                let p: Vec<f64> = s
                    .split_whitespace()
                    .filter_map(|x| x.parse().ok())
                    .collect();
                if p.len() >= 2 {
                    Some([p[0], p[1]])
                } else {
                    None
                }
            })
            .unwrap_or([1.0, 1.0]);
        // Local-space half-extents (2D, after scale)
        let hx = dist * dirs[0] * sx;
        let hy = dist * dirs[1] * sy;
        // AABB of the rotated ellipse in screen space
        let screen_rx = (hx * cos_a.abs() + hy * sin_a.abs()) / canvas_w;
        let screen_ry = (hx * sin_a.abs() + hy * cos_a.abs()) / canvas_h;
        // Skip if both are effectively the default 0.5 full-screen
        if screen_rx > 0.49 && screen_ry > 0.49 {
            return None;
        }
        Some([screen_rx, screen_ry])
    });

    // Alpha fade from alphafade operator (fadeintime / fadeouttime as lifetime fractions).
    let find_op = |name: &str| -> Option<&serde_json::Value> {
        particle_json
            .get("operator")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(name))
            })
    };
    // Absent keys default to 0.5 (fade in over the first half, out over the
    // second), as in linux-wallpaperengine's parser.
    let fade_in = find_op("alphafade")
        .map(|e| e.get("fadeintime").and_then(|v| v.as_f64()).unwrap_or(0.5))
        .filter(|&v| v > 0.0);
    let fade_out = find_op("alphafade")
        .map(|e| e.get("fadeouttime").and_then(|v| v.as_f64()).unwrap_or(0.5))
        .filter(|&v| v < 1.0);

    // Turbulent random velocity from turbulentvelocityrandom initializer.
    // Adds an additional random-direction velocity on top of velocityrandom.
    // WE's noise-coherent direction is approximated with a uniform random angle.
    // Speed is in px/s at scene resolution; convert to UV/s (divide by canvas_w for isotropy).
    let find_op = |name: &str| {
        particle_json
            .get("operator")
            .and_then(|v| v.as_array())
            .and_then(|ops| {
                ops.iter()
                    .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(name))
            })
    };
    let drag = find_op("movement")
        .and_then(|m| m.get("drag"))
        .and_then(|v| v.as_f64())
        .filter(|d| *d > 0.0);
    let color_change = find_op("colorchange").map(|c| {
        let v3 = |k: &str| {
            let p: Vec<f64> = c
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or("1 1 1")
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            [
                p.first().copied().unwrap_or(1.0),
                p.get(1).copied().unwrap_or(1.0),
                p.get(2).copied().unwrap_or(1.0),
            ]
        };
        let [r0, g0, b0] = v3("startvalue");
        let [r1, g1, b1] = v3("endvalue");
        let t = |k: &str, d: f64| c.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
        [
            r0,
            g0,
            b0,
            r1,
            g1,
            b1,
            t("starttime", 0.0),
            t("endtime", 1.0),
        ]
    });
    // spritetrail: quads stretch along velocity, clamped in local units.
    let trail = particle_json
        .get("renderer")
        .and_then(|v| v.as_array())
        .and_then(|rs| {
            rs.iter()
                .find(|r| r.get("name").and_then(|n| n.as_str()) == Some("spritetrail"))
        })
        .map(|r| {
            let f = |k: &str, d: f64| r.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
            [
                f("length", 0.05),
                f("maxlength", 10.0),
                f("minlength", 0.0),
                cos_a * obj_sx / canvas_w,
                -sin_a * obj_sy / canvas_w,
                -sin_a * obj_sx / canvas_h,
                -cos_a * obj_sy / canvas_h,
                canvas_h / 1080.0,
            ]
        });
    // The definition the harness simulates natively, in object-local units.
    let we_sim = {
        let [ox, oy, oz] =
            parse_we_vec3(&obj.origin).unwrap_or([canvas_w / 2.0, canvas_h / 2.0, 0.0]);
        // Flag 4 draws the system through WE's perspective camera, so depth
        // (from 3D velocities and emitters) changes a particle's size and place.
        let perspective = particle_json
            .get("flags")
            .and_then(|v| v.as_u64())
            .is_some_and(|f| f & 4 != 0);
        let list = |k: &str| {
            particle_json
                .get(k)
                .cloned()
                .filter(|v| v.is_array())
                .unwrap_or_else(|| serde_json::json!([]))
        };
        serde_json::json!({
            "model": [
                cos_a * obj_sx / canvas_w,
                -sin_a * obj_sy / canvas_w,
                -sin_a * obj_sx / canvas_h,
                -cos_a * obj_sy / canvas_h,
                ox / canvas_w,
                1.0 - oy / canvas_h,
            ],
            "sizeK": WE_PARTICLE_SIZE_FACTOR * 1080.0 / canvas_h,
            "objAngle": obj_z_angle,
            "maxcount": count,
            "emitter": list("emitter"),
            "initializer": list("initializer"),
            "operator": list("operator"),
            "renderer": list("renderer"),
            "controlpoint": list("controlpoint"),
            "override": inst,
            "starttime": particle_json.get("starttime").and_then(|v| v.as_f64()).unwrap_or(0.0),
            "refract": refract,
            "overbright": overbright,
            "perspective": perspective,
            "depth": [oz, obj_sz],
        })
    };
    let turb_speed: Option<[f64; 2]> = find_init("turbulentvelocityrandom").and_then(|e| {
        let mn = e.get("speedmin").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let mx = e.get("speedmax").and_then(|v| v.as_f64()).unwrap_or(mn);
        if mx <= 0.0 {
            return None;
        }
        // Apply instance speed multiplier then convert px/s → UV/s using canvas_w.
        let mn_uv = mn * inst_speed / canvas_w;
        let mx_uv = mx * inst_speed / canvas_w;
        Some([mn_uv.min(mx_uv), mn_uv.max(mx_uv)])
    });

    // Angular velocity from angularvelocityrandom initializer.
    // WE stores 3D angular velocity in degrees/sec; we only use the Z axis for 2D rotation.
    // Convert degrees/sec → radians/sec.
    let angular_velocity = find_init("angularvelocityrandom").and_then(|e| {
        let min_str = e.get("min").and_then(|v| v.as_str())?;
        let max_str = e.get("max").and_then(|v| v.as_str())?;
        let parse_z = |s: &str| -> Option<f64> {
            let parts: Vec<f64> = s
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            parts.get(2).or_else(|| parts.first()).copied()
        };
        let z_min = parse_z(min_str)? * std::f64::consts::PI / 180.0;
        let z_max = parse_z(max_str)? * std::f64::consts::PI / 180.0;
        Some([z_min.min(z_max), z_min.max(z_max)])
    });

    // Velocity direction: store the per-axis [min, max] range in UV/s.
    let vel_dir_stored = vel_dir.map(|(vmin, vmax)| [vmin, vmax]);

    let config = ParticleConfig {
        count,
        lifetime: [lifetime_min, lifetime_max],
        sprite: sprite.clone(),
        gravity,
        speed: [speed_min, speed_max],
        size: [size_start, size_end],
        color_gradient,
        emitter_type,
        rate,
        spr_cols: sprite_cols,
        spr_rows: sprite_rows,
        is_sequence,
        vel_dir: vel_dir_stored,
        emitter_origin,
        emitter_radius,
        size_min: size_min_opt,
        fade_in,
        fade_out,
        sprite_scale: Some([obj_sx, obj_sy]),
        birth_angle: Some({
            let init = find_init("rotationrandom");
            let angle = |key: &str| {
                init.and_then(|v| v.get(key))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    + obj_z_angle
            };
            [angle("min"), angle("max")]
        }),
        angular_velocity,
        turb_speed,
        trail,
        drag,
        color_change,
        we: Some(we_sim),
    };

    if sprite_cols > 1 || sprite_rows > 1 {
        warnings.push(format!(
            "Particle '{}': sprite sheet {}×{} grid ({} frames)",
            obj_name,
            sprite_cols,
            sprite_rows,
            sprite_cols * sprite_rows
        ));
    }

    // Velocity direction hint stored as a conversion warning so the JS engine can
    // use it. The ParticleConfig already contains gravity + speed which is sufficient
    // for a random-direction emitter; directional emitters use the vel_dir range.
    if let Some(([xmin, ymin], [xmax, ymax])) = vel_dir {
        warnings.push(format!(
            "Particle '{}': directional velocity x=[{:.3},{:.3}] y=[{:.3},{:.3}] UV/s",
            obj_name, xmin, xmax, ymin, ymax
        ));
    }

    let blend_mode = if is_additive {
        BlendMode::Add
    } else {
        BlendMode::Normal
    };

    warnings.push(format!(
        "Particle '{}': converted {} particles (lifetime {:.1}–{:.1}s) — JS particle system",
        obj_name, count, lifetime_min, lifetime_max
    ));

    Some(LayerDef {
        texture_size: None,
        property_scripts: Default::default(),
        property_animations: Default::default(),
        opacity_animation: obj.alpha.animation.clone(),
        opacity_script: obj.alpha.script.clone(),
        id: layer_id.to_string(),
        name: obj_name.to_string(),
        layer_type: LayerType::Particle,
        src: None,
        visible: we_visible(&obj.visible),
        opacity: obj.alpha.value.unwrap_or(1.0),
        blend_mode,
        properties: HashMap::new(),
        loop_video: false,
        fit: VideoFit::Cover,
        muted: false,
        color: None,
        transform: LayerTransform::default(),
        parallax: 0.0,
        we_parallax: None,
        inputs: HashMap::new(),
        mask_id: None,
        sprite_sheet: None,
        puppet: None,
        text_config: None,
        input_configs: HashMap::new(),
        vertex_src: None,
        particle_config: Some(config),
        passes: vec![],
    })
}

fn extract_color_gradient(particle_json: &serde_json::Value) -> Vec<ColorStop> {
    // WE stores color either as:
    // - colorgradient: [{time, color, alpha}, ...]
    // - initializer[{name:"colorrandom", min:"R G B", max:"R G B"}]  (0-255 integers)
    // - color: "R G B"  (flat key, 0-1 floats)
    if let Some(arr) = particle_json
        .get("colorgradient")
        .and_then(|v| v.as_array())
    {
        return arr
            .iter()
            .filter_map(|stop| {
                let t = stop.get("time").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let color = stop
                    .get("color")
                    .and_then(|v| v.as_str())
                    .and_then(we_color_to_hex)
                    .unwrap_or_else(|| "#ffffff".to_string());
                let alpha = stop.get("alpha").and_then(|v| v.as_f64()).unwrap_or(1.0);
                Some(ColorStop { t, color, alpha })
            })
            .collect();
    }

    // colorrandom initializer: min/max are "R G B" strings with 0-255 integers
    if let Some(cr) = particle_json
        .get("initializer")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|e| e.get("name").and_then(|n| n.as_str()) == Some("colorrandom"))
        })
    {
        // WE picks one colour in [min, max] per particle and keeps it; the
        // gradient approximates that spread over the lifetime. Alpha stays
        // constant: fading is the alphafade operator's job (fade_in/fade_out).
        let min_hex = cr
            .get("min")
            .and_then(|v| v.as_str())
            .and_then(we_color_to_hex_0_255)
            .unwrap_or_else(|| "#ffffff".to_string());
        let max_hex = cr
            .get("max")
            .and_then(|v| v.as_str())
            .and_then(we_color_to_hex_0_255)
            .unwrap_or_else(|| "#ffffff".to_string());
        return vec![
            ColorStop {
                t: 0.0,
                color: min_hex,
                alpha: 1.0,
            },
            ColorStop {
                t: 1.0,
                color: max_hex,
                alpha: 1.0,
            },
        ];
    }

    // Flat "color" key fallback (0-1 float components)
    let color = particle_json
        .get("color")
        .and_then(|v| v.as_str())
        .and_then(we_color_to_hex)
        .unwrap_or_else(|| "#ffffff".to_string());
    vec![
        ColorStop {
            t: 0.0,
            color: color.clone(),
            alpha: 1.0,
        },
        ColorStop {
            t: 1.0,
            color,
            alpha: 1.0,
        },
    ]
}

/// Parse a "R G B" string where components are 0–1 floats.
fn we_color_to_hex(value: &str) -> Option<String> {
    let parts: Vec<f64> = value
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let r = (parts[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (parts[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (parts[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(format!("#{:02x}{:02x}{:02x}", r, g, b))
}

/// Parse a "R G B" string where components are 0–255 integers.
fn we_color_to_hex_0_255(value: &str) -> Option<String> {
    let parts: Vec<f64> = value
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let r = parts[0].clamp(0.0, 255.0).round() as u8;
    let g = parts[1].clamp(0.0, 255.0).round() as u8;
    let b = parts[2].clamp(0.0, 255.0).round() as u8;
    Some(format!("#{:02x}{:02x}{:02x}", r, g, b))
}

fn extract_sprite(
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    layer_id: &str,
    particle_json: &serde_json::Value,
    warnings: &mut Vec<String>,
) -> Option<(String, Option<crate::wallpaper::tex::SpriteGrid>)> {
    // WE particle JSON has a "material" field pointing to a material JSON file.
    // That material JSON has passes[0].textures[0] = the actual sprite texture path
    // (relative to the WE assets "materials/" directory, e.g. "particle/nature/rosepetals").
    // Fall back to inline "sprite"/"texture" keys for simpler particle formats.
    let sprite_path: String =
        if let Some(mat_path) = particle_json.get("material").and_then(|v| v.as_str()) {
            // Read the material JSON
            let mat_bytes = pkg
                .read_file(mat_path)
                .ok()
                .flatten()
                .or_else(|| {
                    let p = we_dir.join(mat_path);
                    std::fs::read(p).ok()
                })
                .or_else(|| {
                    // Also try WE global assets
                    let we_assets = super::assets::find_we_assets_dir()
                        .map(|d| d.parent().unwrap_or(&d).to_path_buf());
                    we_assets.and_then(|a| std::fs::read(a.join(mat_path)).ok())
                });

            if let Some(bytes) = mat_bytes {
                if let Ok(mat) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if let Some(tex_path) = mat
                        .get("passes")
                        .and_then(|p| p.as_array())
                        .and_then(|a| a.first())
                        .and_then(|p| p.get("textures"))
                        .and_then(|t| t.as_array())
                        .and_then(|a| a.first())
                        .and_then(|v| v.as_str())
                    {
                        tex_path.to_string()
                    } else {
                        return None; // material has no textures
                    }
                } else {
                    return None;
                }
            } else {
                // No material file — fall through to inline fields
                particle_json
                    .get("sprite")
                    .or_else(|| particle_json.get("texture"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())?
            }
        } else {
            particle_json
                .get("sprite")
                .or_else(|| particle_json.get("texture"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())?
        };

    let basename = format!("{}-sprite", layer_id);
    let out_name_png = format!("{}.png", basename);
    let out_path_png = dest.join(&out_name_png);

    // The sprite_path is typically extensionless (e.g. "particle/nature/rosepetals").
    // Look for it as a .tex in: pkg → we_dir → WE global assets/materials/
    let tex_pkg_path = format!("materials/{}.tex", sprite_path);

    // 1. Try in scene pkg
    if let Ok(Some(bytes)) = pkg.read_file(&tex_pkg_path) {
        let basename2 = format!("{}-sprite", layer_id);
        if let Ok(Some(out)) =
            crate::wallpaper::tex::extract_color_tex(&bytes, dest, &basename2, warnings)
        {
            return out.file_name().map(|n| (n.to_string_lossy().into_owned(), crate::wallpaper::tex::parse_sprite_grid(&bytes)));
        }
    }

    // 2. Try in we_dir (wallpaper-local assets)
    let local_tex = we_dir.join(&tex_pkg_path);
    if local_tex.exists() {
        if let Ok(bytes) = std::fs::read(&local_tex) {
            let basename2 = format!("{}-sprite", layer_id);
            if let Ok(Some(out)) =
                crate::wallpaper::tex::extract_color_tex(&bytes, dest, &basename2, warnings)
            {
                return out.file_name().map(|n| (n.to_string_lossy().into_owned(), crate::wallpaper::tex::parse_sprite_grid(&bytes)));
            }
        }
    }

    // 3. Try in WE global assets/materials/
    if let Some(we_assets) =
        super::assets::find_we_assets_dir().map(|d| d.parent().unwrap_or(&d).to_path_buf())
    {
        let global_tex = we_assets.join(&tex_pkg_path);
        if global_tex.exists() {
            if let Ok(bytes) = std::fs::read(&global_tex) {
                let basename2 = format!("{}-sprite", layer_id);
                if let Ok(Some(out)) =
                    crate::wallpaper::tex::extract_color_tex(&bytes, dest, &basename2, warnings)
                {
                    return out.file_name().map(|n| (n.to_string_lossy().into_owned(), crate::wallpaper::tex::parse_sprite_grid(&bytes)));
                }
            }
        }

        // Also try without "materials/" prefix (in case path already includes it)
        let global_tex2 = we_assets.join(format!(
            "materials/{}.tex",
            sprite_path.trim_start_matches("materials/")
        ));
        if global_tex2.exists() && global_tex2 != global_tex {
            if let Ok(bytes) = std::fs::read(&global_tex2) {
                let basename2 = format!("{}-sprite", layer_id);
                if let Ok(Some(out)) =
                    crate::wallpaper::tex::extract_color_tex(&bytes, dest, &basename2, warnings)
                {
                    return out.file_name().map(|n| (n.to_string_lossy().into_owned(), crate::wallpaper::tex::parse_sprite_grid(&bytes)));
                }
            }
        }
    }

    // 4. Try a plain PNG/JPG copy (for non-.tex sprites)
    let ext = std::path::Path::new(&sprite_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ext.is_empty() && ext != "tex" {
        let out_name = format!("{}-sprite.{}", layer_id, ext);
        let out_path = dest.join(&out_name);
        if let Ok(Some(bytes)) = pkg.read_file(&sprite_path) {
            if std::fs::write(&out_path, &bytes).is_ok() {
                return Some((out_name, None));
            }
        }
        let fs_path = we_dir.join(&sprite_path);
        if fs_path.exists() {
            if std::fs::copy(&fs_path, &out_path).is_ok() {
                return Some((out_name, None));
            }
        }
    }

    warnings.push(format!(
        "Particle sprite '{}': not found in pkg, wallpaper dir, or WE assets — using SDF circle fallback",
        sprite_path
    ));
    let _ = out_path_png; // suppress unused warning
    None
}

/// Generate a procedural GLSL fragment shader for a particle system.
/// Retained for backward compatibility with existing converted wallpapers that
/// have a GLSL `src` on their particle layer.  New conversions use the JS
/// particle engine and do not call this function.
/// `vel_dir`: if `Some(([xmin,ymin], [xmax,ymax]))`, use directional velocity
/// (already in UV space) instead of a random angle + scalar speed.
/// `is_additive`: true = additive blending (fire/glow), false = alpha-over (leaves/petals).
#[allow(dead_code)]
fn generate_particle_glsl(
    config: &ParticleConfig,
    has_sprite: bool,
    sprite_cols: u32,
    sprite_rows: u32,
    vel_dir: Option<([f64; 2], [f64; 2])>,
    is_additive: bool,
    has_colorrandom: bool,
    is_sequence: bool,
) -> String {
    let count = config.count;
    let lt_min = config.lifetime[0];
    let lt_max = config.lifetime[1];
    let sp_min = config.speed[0];
    let sp_max = config.speed[1];
    // Normalize size from px at 1080p to UV-space fraction
    let sz_start = config.size[0] / 1920.0;
    let sz_end = config.size[1] / 1920.0;
    let grav_x = config.gravity[0];
    let grav_y = config.gravity[1];

    // Build color gradient GLSL
    let gradient_glsl = build_gradient_glsl(&config.color_gradient);

    // Velocity GLSL: directional if WE specifies a direction range, random otherwise.
    let velocity_glsl = if let Some(([xmin, ymin], [xmax, ymax])) = vel_dir {
        format!(
            "// Velocity direction (from WE velocityrandom)\n\
             vec2 vel = vec2(mix({xmin:.6}, {xmax:.6}, hash(fi + 200.0)), \
                            mix({ymin:.6}, {ymax:.6}, hash(fi + 201.0)));",
            xmin = xmin,
            xmax = xmax,
            ymin = ymin,
            ymax = ymax
        )
    } else {
        format!(
            "// Velocity direction (random)\n\
             float angle = hash(fi + 200.0) * 6.28318;\n\
             float speed = mix({sp_min:.6}, {sp_max:.6}, hash(fi + 300.0));\n\
             vec2 vel = vec2(cos(angle), sin(angle)) * speed;",
            sp_min = sp_min,
            sp_max = sp_max
        )
    };

    // Compositing: translucent particles use alpha-over (avoids white-out from overlap),
    // additive particles add light (fire, glows).
    let composite_glsl = if is_additive {
        "// Additive compositing\nresult += vec4(col * alpha, alpha);".to_string()
    } else {
        "// Alpha-over compositing (translucent)\nvec4 particle = vec4(col * alpha, alpha);\nresult = particle + result * (1.0 - alpha);".to_string()
    };

    let total_frames = sprite_cols * sprite_rows;

    // Frame selection: sequence mode cycles frames over the particle lifetime (animated);
    // random mode picks a fixed frame per particle at birth (static variety).
    let frame_index_glsl = if total_frames > 1 {
        if is_sequence {
            format!(
                "float frame = mod(floor(t * {total}.0 * 2.0), {total}.0);",
                total = total_frames
            )
        } else {
            format!(
                "float frame = floor(hash(fi + 99.7) * {total}.0);",
                total = total_frames
            )
        }
    } else {
        String::new()
    };

    // UV into the sprite sheet.
    let sprite_uv_glsl = if total_frames > 1 {
        format!(
            "{frame_index}\n\
             float sCol = mod(frame, {cols}.0);\n\
             float sRow = floor(frame / {cols}.0);\n\
             vec2 spriteUV = vec2((particleUV.x + sCol) / {cols}.0, (particleUV.y + sRow) / {rows}.0);",
            frame_index = frame_index_glsl,
            cols = sprite_cols,
            rows = sprite_rows,
        )
    } else if has_sprite {
        "vec2 spriteUV = particleUV;".to_string()
    } else {
        String::new()
    };

    // Alpha (and optionally colour) from sprite or SDF.
    let sprite_sample = if has_sprite {
        if !has_colorrandom {
            // No colour tint: use the sprite's actual RGBA so black birds stay black.
            format!("{uv}\nvec4 _sc = texture(iChannel0, spriteUV);\nfloat alpha = _sc.a;\nvec3 spriteRgb = _sc.rgb;",
                uv = sprite_uv_glsl)
        } else {
            format!(
                "{uv}\nfloat alpha = texture(iChannel0, spriteUV).a;",
                uv = sprite_uv_glsl
            )
        }
    } else {
        // SDF circle fallback (no sprite texture).
        "float dist = length(particleUV - vec2(0.5));\nfloat alpha = 1.0 - smoothstep(0.45, 0.5, dist);".to_string()
    };

    // Colour line: use sprite RGB when available and no tint, else gradient.
    let color_glsl = if has_sprite && !has_colorrandom {
        "vec3 col = spriteRgb;".to_string()
    } else {
        "vec3 col = sampleGradient(hash(fi + 50.0));".to_string()
    };

    format!(
        "// Procedural particle system (Mural)\n\
         // {count} particles, lifetime {lt_min:.2}–{lt_max:.2}s\n\
         out vec4 fragColor;\n\
         \n\
         float hash(float n) {{ return fract(sin(n) * 43758.5453123); }}\n\
         \n\
         {gradient_glsl}\n\
         \n\
         void main() {{\n\
             vec4 result = vec4(0.0);\n\
             float N = float({count});\n\
         \n\
             for (int i = 0; i < {count}; i++) {{\n\
                 float fi = float(i);\n\
         \n\
                 // Per-particle random seed\n\
                 float seed = hash(fi + 17.3);\n\
         \n\
                 // Lifetime and birth time\n\
                 float lt = mix({lt_min:.6}, {lt_max:.6}, hash(fi + 0.5));\n\
                 float birthTime = fi / N * lt; // staggered starts\n\
                 float t = mod(iTime - birthTime, lt) / lt; // [0, 1] within lifetime\n\
         \n\
                 // Initial position (random in [0, 1] screen space)\n\
                 vec2 pos0 = vec2(hash(fi), hash(fi + 100.0));\n\
         \n\
                 {velocity_glsl}\n\
         \n\
                 // Apply gravity over lifetime\n\
                 vec2 grav = vec2({grav_x:.6}, {grav_y:.6});\n\
                 vec2 pos = pos0 + vel * t * lt + 0.5 * grav * t * t * lt * lt;\n\
         \n\
                 // Wrap position\n\
                 pos = fract(pos);\n\
         \n\
                 // Size (lerp from start to end, in UV space)\n\
                 float sz = mix({sz_start:.6}, {sz_end:.6}, t);\n\
                 if (sz <= 0.0) continue;\n\
         \n\
                 // Check if this fragment is inside the particle\n\
                 vec2 uv = vUv;\n\
                 vec2 delta = uv - pos;\n\
                 delta.x *= iResolution.x / iResolution.y; // aspect correction\n\
         \n\
                 if (abs(delta.x) > sz || abs(delta.y) > sz) continue;\n\
         \n\
                 vec2 particleUV = (delta / sz) * 0.5 + 0.5;\n\
         \n\
                 {sprite_sample}\n\
         \n\
                 {color_glsl}\n\
                 float fadeIn = smoothstep(0.0, 0.1, t);\n\
                 float fadeOut = smoothstep(1.0, 0.85, t);\n\
                 alpha *= fadeIn * fadeOut;\n\
         \n\
                 {composite_glsl}\n\
             }}\n\
         \n\
             fragColor = clamp(result, 0.0, 1.0);\n\
         }}\n",
        count = count,
        lt_min = lt_min,
        lt_max = lt_max,
        sz_start = sz_start,
        sz_end = sz_end,
        grav_x = grav_x,
        grav_y = grav_y,
        velocity_glsl = velocity_glsl,
        sprite_sample = sprite_sample,
        color_glsl = color_glsl,
        gradient_glsl = gradient_glsl,
        composite_glsl = composite_glsl,
    )
}

#[allow(dead_code)]
fn build_gradient_glsl(stops: &[ColorStop]) -> String {
    if stops.is_empty() {
        return "vec3 sampleGradient(float t) { return vec3(1.0); }".to_string();
    }

    fn stop_rgb(stop: &ColorStop) -> Option<(f32, f32, f32)> {
        let hex = stop.color.trim_start_matches('#');
        if hex.len() < 6 {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
        Some((r, g, b))
    }

    if stops.len() == 1 {
        if let Some((r, g, b)) = stop_rgb(&stops[0]) {
            return format!(
                "vec3 sampleGradient(float t) {{ return vec3({:.4}, {:.4}, {:.4}); }}\n",
                r, g, b
            );
        }
    }

    // Emit one mix() segment per consecutive stop pair.
    // Each segment handles t in [stop[i].t, stop[i+1].t).
    // The last stop just returns its color for t >= last.
    let mut cases = String::new();
    for i in 0..stops.len().saturating_sub(1) {
        let a = &stops[i];
        let b = &stops[i + 1];
        let (ar, ag, ab) = match stop_rgb(a) {
            Some(v) => v,
            None => continue,
        };
        let (br, bg, bb) = match stop_rgb(b) {
            Some(v) => v,
            None => continue,
        };
        let range = b.t - a.t;
        let range = if range.abs() < 1e-9 { 1.0 } else { range };
        cases.push_str(&format!(
            "    if (t < {:.4}) return mix(vec3({:.4}, {:.4}, {:.4}), vec3({:.4}, {:.4}, {:.4}), (t - {:.4}) / {:.4});\n",
            b.t, ar, ag, ab, br, bg, bb, a.t, range
        ));
    }

    if let Some(last) = stops.last() {
        if let Some((r, g, b)) = stop_rgb(last) {
            cases.push_str(&format!("    return vec3({:.4}, {:.4}, {:.4});\n", r, g, b));
        }
    }

    if cases.is_empty() {
        return "vec3 sampleGradient(float t) { return vec3(1.0); }".to_string();
    }

    format!("vec3 sampleGradient(float t) {{\n{cases}}}\n")
}

/// Count the columns and rows in a sprite sheet PNG using alpha-channel gap detection.
///
/// Sums alpha values along each axis; runs where the sum stays below 1% of the
/// maximum are treated as transparent gutters between frames.  This correctly
/// handles 1-D horizontal strips and 2-D grids alike, and doesn't assume frames
/// are square.  Falls back to the `width / height` heuristic for dense strips
/// with no transparent gutters (e.g. the sakura sheet).
fn count_sprite_grid(sprite_path: &std::path::Path) -> (u32, u32) {
    use image::GenericImageView;

    let img = match image::open(sprite_path) {
        Ok(i) => i,
        Err(_) => return (1, 1),
    };
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return (1, 1);
    }

    let rgba = img.to_rgba8();

    let count_regions = |sums: &[u64]| -> u32 {
        let max = sums.iter().copied().max().unwrap_or(0);
        if max == 0 {
            return 1;
        }
        let threshold = max / 100;
        let mut regions = 0u32;
        let mut in_content = false;
        for &s in sums {
            if s > threshold {
                if !in_content {
                    regions += 1;
                    in_content = true;
                }
            } else {
                in_content = false;
            }
        }
        regions.max(1)
    };

    // Column sums (→ frame columns).
    let mut col_alpha = vec![0u64; w as usize];
    // Row sums (→ frame rows).
    let mut row_alpha = vec![0u64; h as usize];
    for y in 0..h {
        for x in 0..w {
            let a = rgba.get_pixel(x, y)[3] as u64;
            col_alpha[x as usize] += a;
            row_alpha[y as usize] += a;
        }
    }

    let cols = count_regions(&col_alpha);
    let rows = count_regions(&row_alpha);

    // If gap detection found only 1 column, fall back to square-frame heuristic.
    let cols = if cols <= 1 && h > 0 && w > h && w % h == 0 {
        w / h
    } else {
        cols
    };

    (cols.max(1), rows.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpaper::manifest::ColorStop;
    use crate::wallpaper::pkg::PkgArchive;

    fn make_empty_pkg(path: &std::path::Path) -> PkgArchive {
        let ver = b"PKGV0013\0";
        let mut v = Vec::new();
        v.extend_from_slice(&(ver.len() as u32).to_le_bytes());
        v.extend_from_slice(ver);
        v.extend_from_slice(&0u32.to_le_bytes());
        std::fs::write(path, &v).unwrap();
        PkgArchive::open(path).unwrap()
    }

    #[test]
    fn test_we_color_to_hex_basic() {
        assert_eq!(we_color_to_hex("1.0 0.0 0.0"), Some("#ff0000".to_string()));
        assert_eq!(we_color_to_hex("0.0 1.0 0.0"), Some("#00ff00".to_string()));
        assert_eq!(we_color_to_hex("0 0 1"), Some("#0000ff".to_string()));
        assert_eq!(we_color_to_hex("1 1 1"), Some("#ffffff".to_string()));
    }

    #[test]
    fn test_we_color_to_hex_invalid() {
        assert_eq!(we_color_to_hex(""), None);
        assert_eq!(we_color_to_hex("red"), None);
        assert_eq!(we_color_to_hex("1.0 0.5"), None); // only 2 components
    }

    #[test]
    fn test_build_gradient_glsl_empty() {
        let glsl = build_gradient_glsl(&[]);
        assert!(glsl.contains("return vec3(1.0)"));
    }

    #[test]
    fn test_build_gradient_glsl_two_stops() {
        let stops = vec![
            ColorStop {
                t: 0.0,
                color: "#ff0000".to_string(),
                alpha: 1.0,
            },
            ColorStop {
                t: 1.0,
                color: "#0000ff".to_string(),
                alpha: 0.0,
            },
        ];
        let glsl = build_gradient_glsl(&stops);
        assert!(glsl.contains("sampleGradient"));
        assert!(glsl.contains("1.0000, 0.0000, 0.0000")); // red
        assert!(glsl.contains("0.0000, 0.0000, 1.0000")); // blue
    }

    #[test]
    #[allow(deprecated)]
    fn test_generate_particle_glsl_no_sprite() {
        let config = ParticleConfig {
            count: 50,
            lifetime: [2.0, 4.0],
            sprite: None,
            gravity: [0.0, -0.1],
            speed: [0.05, 0.15],
            size: [8.0, 0.0],
            color_gradient: vec![
                ColorStop {
                    t: 0.0,
                    color: "#ffffff".to_string(),
                    alpha: 1.0,
                },
                ColorStop {
                    t: 1.0,
                    color: "#aaaaaa".to_string(),
                    alpha: 0.0,
                },
            ],
            emitter_type: "box".to_string(),
            rate: 10.0,
            spr_cols: 1,
            spr_rows: 1,
            is_sequence: false,
            vel_dir: None,
            emitter_origin: None,
            emitter_radius: None,
            size_min: None,
            fade_in: None,
            fade_out: None,
            sprite_scale: None,
            birth_angle: None,
            angular_velocity: None,
            turb_speed: None,
            trail: None,
            drag: None,
            color_change: None,
            we: None,
        };
        let glsl = generate_particle_glsl(&config, false, 1, 1, None, true, false, false);
        assert!(glsl.contains("void main()"));
        assert!(glsl.contains("smoothstep(0.45, 0.5, dist)")); // SDF circle
        assert!(glsl.contains("50")); // particle count
    }

    #[test]
    #[allow(deprecated)]
    fn test_generate_particle_glsl_with_sprite() {
        let config = ParticleConfig {
            count: 20,
            lifetime: [1.0, 2.0],
            sprite: Some("particle.png".to_string()),
            gravity: [0.0, 0.0],
            speed: [0.1, 0.2],
            size: [16.0, 4.0],
            color_gradient: vec![],
            emitter_type: "sphere".to_string(),
            rate: 5.0,
            spr_cols: 1,
            spr_rows: 1,
            is_sequence: false,
            vel_dir: None,
            emitter_origin: None,
            emitter_radius: None,
            size_min: None,
            fade_in: None,
            fade_out: None,
            sprite_scale: None,
            birth_angle: None,
            angular_velocity: None,
            turb_speed: None,
            trail: None,
            drag: None,
            color_change: None,
            we: None,
        };
        let glsl = generate_particle_glsl(&config, true, 1, 1, None, true, false, false);
        assert!(glsl.contains("texture(iChannel0, spriteUV)")); // sprite sampling
        assert!(!glsl.contains("smoothstep(0.45")); // no SDF circle
    }

    #[test]
    fn test_convert_particle_object_missing_file() {
        let tmp = std::env::temp_dir().join("mural_test_particle_missing");
        std::fs::create_dir_all(&tmp).unwrap();
        let pkg_path = tmp.join("scene_part.pkg");
        let mut pkg = make_empty_pkg(&pkg_path);
        let dest = tmp.join("dest_particle_missing");
        std::fs::create_dir_all(&dest).unwrap();

        let obj = super::super::types::WeObject {
            id: Some(10),
            name: Some("Sparks".to_string()),
            image: None,
            visible: serde_json::Value::Bool(true),
            alpha: Default::default(),
            color: serde_json::Value::Null,
            color_blend_mode: serde_json::Value::Null,
            origin: serde_json::Value::Null,
            scale: serde_json::Value::Null,
            angles: serde_json::Value::Null,
            size: serde_json::Value::Null,
            alignment: serde_json::Value::Null,
            parent: None,
            parallax_depth: serde_json::Value::Null,
            copybackground: serde_json::Value::Null,
            effects: None,
            animationlayers: vec![],
            text: None,
            particle: Some(serde_json::json!("particles/sparks.json")),
            sound: None,
            light: None,
            shape: None,
            model: None,
            instanceoverride: serde_json::Value::Null,
        };

        let particle_val = serde_json::json!("particles/sparks.json");
        let mut warnings = Vec::new();
        let result = convert_particle_object(
            &particle_val,
            &obj,
            "obj-10",
            "Sparks",
            &mut pkg,
            &tmp,
            &dest,
            &mut warnings,
            1920.0,
            1080.0,
        );

        assert!(result.is_none());
        assert!(warnings.iter().any(|w| w.contains("not found")));
    }

    #[test]
    fn test_convert_particle_object_inline() {
        let tmp = std::env::temp_dir().join("mural_test_particle_inline");
        std::fs::create_dir_all(&tmp).unwrap();
        let pkg_path = tmp.join("scene_part_inline.pkg");
        let mut pkg = make_empty_pkg(&pkg_path);
        let dest = tmp.join("dest_particle_inline");
        std::fs::create_dir_all(&dest).unwrap();

        let obj = super::super::types::WeObject {
            id: Some(11),
            name: Some("Fog".to_string()),
            image: None,
            visible: serde_json::Value::Bool(true),
            alpha: crate::wallpaper::we::types::WeScalar::fixed(0.7),
            color: serde_json::Value::Null,
            color_blend_mode: serde_json::Value::Null,
            origin: serde_json::Value::Null,
            scale: serde_json::json!("-2 1 1"),
            angles: serde_json::Value::Null,
            size: serde_json::Value::Null,
            alignment: serde_json::Value::Null,
            parent: None,
            parallax_depth: serde_json::Value::Null,
            copybackground: serde_json::Value::Null,
            effects: None,
            animationlayers: vec![],
            text: None,
            particle: Some(serde_json::json!({"count": 30, "lifetime": {"min": 3.0, "max": 6.0}})),
            sound: None,
            light: None,
            shape: None,
            model: None,
            instanceoverride: serde_json::Value::Null,
        };

        // Inline particle data (not a path string)
        let particle_val = serde_json::json!({"count": 30, "lifetime": {"min": 3.0, "max": 6.0}});
        let mut warnings = Vec::new();
        let result = convert_particle_object(
            &particle_val,
            &obj,
            "obj-11",
            "Fog",
            &mut pkg,
            &tmp,
            &dest,
            &mut warnings,
            1920.0,
            1080.0,
        );

        assert!(result.is_some());
        let layer = result.unwrap();
        assert_eq!(layer.layer_type, LayerType::Particle);
        assert_eq!(layer.id, "obj-11");
        assert_eq!(layer.opacity, 0.7);
        assert!(layer.src.is_none(), "JS particle layers have no GLSL src");
        assert!(
            layer.inputs.is_empty(),
            "JS particle layers use particleConfig, not iChannel"
        );
        assert!(layer.particle_config.is_some());
        let cfg = layer.particle_config.unwrap();
        assert_eq!(cfg.sprite_scale, Some([-2.0, 1.0]));
        // Scale each sprite axis, not the base size; WE draws half the
        // authored size.
        assert_eq!(cfg.size, [10.0 * WE_PARTICLE_SIZE_FACTOR, 10.0 * WE_PARTICLE_SIZE_FACTOR]);
        assert_eq!(cfg.count, 30);
        assert!((cfg.lifetime[0] - 3.0).abs() < 1e-6);
        assert!((cfg.lifetime[1] - 6.0).abs() < 1e-6);
        // The harness simulates the WE definition natively: local units map
        // through the object's scale and canvas position (centre) to UV.
        let we = cfg.we.expect("native WE particle definition");
        let model: Vec<f64> = serde_json::from_value(we["model"].clone()).unwrap();
        let want = [-2.0 / 1920.0, 0.0, 0.0, -1.0 / 1080.0, 0.5, 0.5];
        for (got, want) in model.iter().zip(want) {
            assert!((got - want).abs() < 1e-9, "{model:?}");
        }
        assert_eq!(we["maxcount"], 30);
        assert_eq!(we["emitter"], serde_json::json!([]));
        assert!((we["sizeK"].as_f64().unwrap() - WE_PARTICLE_SIZE_FACTOR).abs() < 1e-9);
    }

    /// A scratch wallpaper directory holding particle files at `particles/`.
    fn child_fixture(
        name: &str,
        files: &[(&str, serde_json::Value)],
    ) -> (std::path::PathBuf, PkgArchive) {
        let tmp = std::env::temp_dir().join(format!("mural_test_particle_children_{name}"));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("particles")).unwrap();
        std::fs::create_dir_all(tmp.join("dest")).unwrap();
        for (file, json) in files {
            std::fs::write(tmp.join("particles").join(file), json.to_string()).unwrap();
        }
        let pkg = make_empty_pkg(&tmp.join("scene.pkg"));
        (tmp, pkg)
    }

    fn particle_obj(extra: serde_json::Value) -> super::super::types::WeObject {
        let mut v = serde_json::json!({"id": 18, "name": "Ember", "visible": true,
            "particle": "particles/ember.json"});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    fn convert_system(
        tmp: &std::path::Path,
        pkg: &mut PkgArchive,
        obj: &super::super::types::WeObject,
        warnings: &mut Vec<String>,
    ) -> Vec<LayerDef> {
        let dest = tmp.join("dest");
        let mut ctx = ParticleContext {
            pkg,
            we_dir: tmp,
            dest: &dest,
            warnings,
            canvas_w: 1920.0,
            canvas_h: 1080.0,
        };
        convert_particle_system(
            &serde_json::json!("particles/ember.json"),
            obj,
            "obj-18",
            "Ember",
            &mut ctx,
        )
    }

    fn model_of(layer: &LayerDef) -> Vec<f64> {
        let we = layer.particle_config.as_ref().unwrap().we.as_ref().unwrap();
        serde_json::from_value(we["model"].clone()).unwrap()
    }

    #[test]
    fn static_child_becomes_the_next_layer() {
        let (tmp, mut pkg) = child_fixture(
            "static",
            &[
                (
                    "ember.json",
                    serde_json::json!({"count": 10,
                "children": [{"id": 12, "name": "particles/emberglow.json"}]}),
                ),
                ("emberglow.json", serde_json::json!({"count": 3})),
            ],
        );
        let mut warnings = Vec::new();
        let layers = convert_system(
            &tmp,
            &mut pkg,
            &particle_obj(serde_json::json!({})),
            &mut warnings,
        );
        let ids: Vec<&str> = layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["obj-18", "obj-18-child-0"]);
        assert_eq!(super::super::helpers::sanitize_layer_id(ids[1]), ids[1]);
        assert_eq!(layers[1].name, "Ember / emberglow");
        assert_eq!(layers[1].particle_config.as_ref().unwrap().count, 3);
        assert!(
            !warnings.iter().any(|w| w.contains("child system")),
            "{warnings:?}"
        );
    }

    #[test]
    fn child_transform_composes_with_the_parents() {
        let parent = particle_obj(serde_json::json!({"origin": "960 540 0", "scale": "2 2 1",
            "angles": format!("0 0 {}", std::f64::consts::FRAC_PI_2)}));
        let entry = serde_json::json!({"name": "particles/glow.json", "origin": "100 50 0",
            "scale": "0.5 0.5 1", "angles": "0 0 0.3"});
        let (children, events) = static_children(
            &serde_json::json!({"children": [entry]}),
            &parent,
            1920.0,
            1080.0,
        );
        assert_eq!(events, 0);
        let child = &children[0].2;
        // (100, 50) scaled by 2 and turned 90 degrees CCW (y up) is (-100, 200).
        let [x, y, _] = parse_we_vec3(&child.origin).unwrap();
        assert!(
            (x - 860.0).abs() < 1e-9 && (y - 740.0).abs() < 1e-9,
            "{x} {y}"
        );

        let (tmp, mut pkg) = child_fixture(
            "transform",
            &[
                (
                    "ember.json",
                    serde_json::json!({"count": 10, "children": [entry]}),
                ),
                ("glow.json", serde_json::json!({"count": 3})),
            ],
        );
        let mut warnings = Vec::new();
        let layers = convert_system(&tmp, &mut pkg, &parent, &mut warnings);
        let (pm, cm) = (model_of(&layers[0]), model_of(&layers[1]));
        let apply = |m: &[f64], [px, py]: [f64; 2]| {
            [m[0] * px + m[1] * py + m[4], m[2] * px + m[3] * py + m[5]]
        };
        // A point in the child's space lands where the parent's model puts
        // the child's local transform of it.
        let (ca, cs) = (0.3f64, 0.5);
        for p in [[0.0, 0.0], [10.0, 0.0], [0.0, -7.0], [3.0, 4.0]] {
            let local = [
                100.0 + cs * (p[0] * ca.cos() - p[1] * ca.sin()),
                50.0 + cs * (p[0] * ca.sin() + p[1] * ca.cos()),
            ];
            let (want, got) = (apply(&pm, local), apply(&cm, p));
            assert!(
                (want[0] - got[0]).abs() < 1e-9 && (want[1] - got[1]).abs() < 1e-9,
                "{p:?}: {want:?} vs {got:?}"
            );
        }
    }

    #[test]
    fn child_without_transform_runs_as_its_parent() {
        let parent = particle_obj(
            serde_json::json!({"origin": {"script": "x", "value": "1 2 3"},
            "scale": "-2 1 1", "angles": "0 0 0.5", "instanceoverride": {"count": 0.5, "alpha": {"script": "y", "value": 1}}}),
        );
        let (children, _) = static_children(
            &serde_json::json!({"children": [{"name": "particles/glow.json", "type": null}]}),
            &parent,
            1920.0,
            1080.0,
        );
        let child = &children[0].2;
        assert_eq!(child.origin, parent.origin);
        assert_eq!(child.scale, parent.scale);
        assert_eq!(child.angles, parent.angles);
        assert_eq!(child.instanceoverride, parent.instanceoverride);
    }

    #[test]
    fn event_children_are_left_out_with_one_warning() {
        let (tmp, mut pkg) = child_fixture(
            "events",
            &[
                (
                    "ember.json",
                    serde_json::json!({"count": 10, "children": [
                {"name": "particles/glow.json", "type": "eventspawn"},
                {"name": "particles/glow.json", "type": "eventdeath"},
                {"name": "particles/glow.json", "type": "static"},
                {"name": "particles/glow.json", "type": "eventfollow"}]}),
                ),
                ("glow.json", serde_json::json!({"count": 3})),
            ],
        );
        let mut warnings = Vec::new();
        let layers = convert_system(
            &tmp,
            &mut pkg,
            &particle_obj(serde_json::json!({})),
            &mut warnings,
        );
        let ids: Vec<&str> = layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["obj-18", "obj-18-child-2"]);
        let event: Vec<&String> = warnings
            .iter()
            .filter(|w| w.contains("event-driven"))
            .collect();
        assert_eq!(
            event,
            ["Particle 'Ember': 3 event-driven child system(s) not converted"]
        );
    }

    #[test]
    fn self_referencing_children_terminate() {
        let (tmp, mut pkg) = child_fixture(
            "cycle",
            &[
                (
                    "ember.json",
                    serde_json::json!({"count": 10, "children": [{"name": "particles/a.json"}]}),
                ),
                (
                    "a.json",
                    serde_json::json!({"count": 2, "children": [{"name": "particles/a.json"}, {"name": "particles/ember.json"}]}),
                ),
            ],
        );
        let mut warnings = Vec::new();
        let layers = convert_system(
            &tmp,
            &mut pkg,
            &particle_obj(serde_json::json!({})),
            &mut warnings,
        );
        let ids: Vec<&str> = layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["obj-18", "obj-18-child-0"]);
        assert_eq!(
            warnings
                .iter()
                .filter(|w| w.contains("nests itself"))
                .count(),
            2
        );
    }

    #[test]
    fn nested_children_stop_at_the_depth_cap() {
        let chain: Vec<(String, serde_json::Value)> = (0..7)
            .map(|i| (format!("c{i}.json"), serde_json::json!({"count": 1, "children": [{"name": format!("particles/c{}.json", i + 1)}]})))
            .collect();
        let mut files: Vec<(&str, serde_json::Value)> =
            chain.iter().map(|(f, j)| (f.as_str(), j.clone())).collect();
        files.push((
            "ember.json",
            serde_json::json!({"count": 1, "children": [{"name": "particles/c0.json"}]}),
        ));
        let (tmp, mut pkg) = child_fixture("depth", &files);
        let mut warnings = Vec::new();
        let layers = convert_system(
            &tmp,
            &mut pkg,
            &particle_obj(serde_json::json!({})),
            &mut warnings,
        );
        assert_eq!(layers.len(), 1 + MAX_CHILD_DEPTH);
        assert_eq!(layers[2].id, "obj-18-child-0-child-0");
        assert_eq!(layers[2].name, "Ember / c0 / c1");
    }

    #[test]
    fn hidden_parent_hides_its_children_and_missing_child_keeps_parent() {
        let (tmp, mut pkg) = child_fixture(
            "hidden",
            &[
                (
                    "ember.json",
                    serde_json::json!({"count": 10, "children": [
                {"name": "particles/missing.json"}, {"name": "particles/glow.json"}]}),
                ),
                ("glow.json", serde_json::json!({"count": 3})),
            ],
        );
        let mut warnings = Vec::new();
        let obj = particle_obj(serde_json::json!({"visible": false}));
        let layers = convert_system(&tmp, &mut pkg, &obj, &mut warnings);
        let ids: Vec<&str> = layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["obj-18", "obj-18-child-1"]);
        assert!(layers.iter().all(|l| !l.visible));
        assert!(
            warnings.iter().any(|w| w
                == "Particle 'Ember / missing': file 'particles/missing.json' not found — skipped"),
            "{warnings:?}"
        );
    }
}

#[cfg(test)]
mod dump_tests {
    use super::*;
    use crate::wallpaper::pkg::PkgArchive;

    #[test]
    #[ignore]
    fn dump_sakura_particle_json() {
        let pkg_path = std::path::Path::new(
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960/3006959414/scene.pkg",
        );
        let mut pkg = PkgArchive::open(pkg_path).expect("open pkg");
        // List all particle files
        let names: Vec<String> = pkg
            .entries()
            .iter()
            .filter(|e| e.name.contains("particle") || e.name.ends_with(".json"))
            .map(|e| e.name.clone())
            .collect();
        for name in &names {
            println!("FILE: {name}");
            if let Ok(Some(bytes)) = pkg.read_file(name) {
                if let Ok(s) = std::str::from_utf8(&bytes) {
                    println!("{s}");
                }
            }
            println!("---");
        }
    }
}

#[cfg(test)]
mod sprite_tests {
    #[test]
    #[ignore]
    fn dump_halo3_sprite() {
        use crate::wallpaper::tex::extract_tex;
        let tex_path = std::path::Path::new(
            "/home/peter/.local/share/Steam/steamapps/common/wallpaper_engine/assets/materials/particle/halo_3.tex"
        );
        let bytes = std::fs::read(tex_path).expect("read halo_3.tex");
        let dest = std::path::Path::new("/tmp/halo3_test");
        std::fs::create_dir_all(dest).ok();
        let mut warnings = vec![];
        let result = extract_tex(&bytes, dest, "halo3", &mut warnings);
        println!("result: {:?}", result);
        for w in &warnings {
            println!("warn: {w}");
        }
    }
}
