//! Multi-pass WE effect → ShaderPass sequence extraction.
//!
//! Each WE effect pass becomes one Mural `ShaderPass`. The caller (scene.rs)
//! promotes passes[0] into a `LayerDef` (setting `src` and `inputs` from it)
//! and stores passes[1..] in `LayerDef::passes` for multi-pass rendering.

use std::collections::HashMap;
use std::path::Path;

use super::blend::object_blend_mode_to_mural;
use super::shader::{convert_we_glsl_ctx, extract_default_texture_assets, WeGlslContext};
use super::types::{WeEffect, WeEffectFile, WeMaterialFile};
use crate::wallpaper::manifest::{BlendMode, ShaderPass};
use crate::wallpaper::pkg::PkgArchive;

/// Extract a multi-pass WE effect as a sequence of `ShaderPass` entries.
///
/// Pass 0's `inputs[0]` is set to `prev_layer_id` (the image/layer this effect
/// is applied to). Subsequent passes leave `inputs[0]` unset — the harness
/// auto-wires iChannel0 to the previous pass's scratch FBO.
///
/// Returns an empty Vec if extraction fails completely.
pub fn extract_effect_pipeline(
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    effect_file: &str,
    effect: &WeEffect,
    base_layer_id: &str,
    prev_layer_id: &str,
    self_object_id: u64,
    object_blend_mode: Option<u32>,
    solid_layer_size: Option<[f64; 2]>,
    warnings: &mut Vec<String>,
) -> Vec<ShaderPass> {
    let display_name = effect
        .name
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or(effect_file);

    // Read effect.json
    let effect_bytes = match pkg.read_file(effect_file) {
        Ok(Some(b)) => b,
        _ => {
            warnings.push(format!("Effect '{}': not found in pkg", display_name));
            return vec![];
        }
    };
    let effect_json: WeEffectFile = match serde_json::from_slice(&effect_bytes) {
        Ok(v) => v,
        Err(e) => {
            warnings.push(format!("Effect '{}': parse error: {}", display_name, e));
            return vec![];
        }
    };

    let num_passes = effect_json.passes.len();
    if num_passes == 0 {
        warnings.push(format!("Effect '{}': no passes found", display_name));
        return vec![];
    }

    let mut passes: Vec<ShaderPass> = Vec::new();
    // Effect fbos some later pass reads by name (see NAMED_FBO_INPUT).
    let mut named_fbos: std::collections::HashSet<String> = std::collections::HashSet::new();
    let scene_passes = effect.passes.as_deref().unwrap_or(&[]);
    // The fbo each emitted pass writes, in `passes` order.
    let mut pass_targets: Vec<Option<&str>> = Vec::new();

    for (pass_idx, effect_pass) in effect_json.passes.iter().enumerate() {
        let material_path = match &effect_pass.material {
            Some(m) => m.clone(),
            None => {
                // `copy` keeps a buffer for the next frame: motionblur copies
                // this frame's accumulation into `_rt_FullCompoBuffer1`, which
                // its first pass mixes in on the next. Without it the trail
                // read black and halved the scene (1444077782).
                if let Some(copy) = copy_command_pass(
                    effect_pass,
                    &effect_json.fbos,
                    dest,
                    &format!("{}-pass{}", base_layer_id, pass_idx),
                    warnings,
                ) {
                    named_fbos.insert(effect_pass.source.clone().unwrap_or_default());
                    passes.push(copy);
                    pass_targets.push(effect_pass.target.as_deref());
                }
                continue;
            }
        };

        // Read material
        let mat_bytes = match pkg.read_file(&material_path) {
            Ok(Some(b)) => b,
            _ => {
                warnings.push(format!(
                    "Effect '{}' pass {}: material '{}' not found",
                    display_name, pass_idx, material_path
                ));
                continue;
            }
        };
        let material: WeMaterialFile = match serde_json::from_slice(&mat_bytes) {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!(
                    "Effect '{}' pass {}: material parse error: {}",
                    display_name, pass_idx, e
                ));
                continue;
            }
        };

        let mat_pass = match material.passes.first() {
            Some(p) => p,
            None => continue,
        };

        let shader_stem = match &mat_pass.shader {
            Some(s) => s.clone(),
            None => continue,
        };

        // Read fragment shader
        let frag_path = format!("shaders/{}.frag", shader_stem);
        let shader_bytes = match pkg.read_file(&frag_path) {
            Ok(Some(b)) => b,
            _ => {
                warnings.push(format!(
                    "Effect '{}' pass {}: shader '{}' not found",
                    display_name, pass_idx, frag_path
                ));
                continue;
            }
        };
        let shader_src = String::from_utf8_lossy(&shader_bytes).into_owned();

        // Read the matching vertex shader, if present — needed to reconstruct
        // blur/bloom tap arrays (`varying vec2 v_TexCoord[N]`).
        let vert_path = format!("shaders/{}.vert", shader_stem);
        let vertex_src = pkg
            .read_file(&vert_path)
            .ok()
            .flatten()
            .map(|b| String::from_utf8_lossy(&b).into_owned());

        // Build context from scene pass overrides
        let scene_pass = scene_passes.get(pass_idx);
        let mat_textures = mat_pass.textures.as_slice();
        let scene_textures = scene_pass.map(|p| p.textures.as_slice()).unwrap_or(&[]);

        let max_tex = mat_textures.len().max(scene_textures.len()).min(8);
        let assigned_slots: Vec<bool> = (0..max_tex)
            .map(|i| {
                let sv = scene_textures.get(i).unwrap_or(&serde_json::Value::Null);
                let mv = mat_textures.get(i).unwrap_or(&serde_json::Value::Null);
                !sv.is_null() || !mv.is_null()
            })
            .collect();

        let assigned_slots_copy = assigned_slots.clone();
        let glsl_ctx = WeGlslContext {
            combo_overrides: scene_pass.map(|p| p.combos.clone()).unwrap_or_default(),
            const_shader_values: scene_pass
                .map(|p| p.const_shader_values.clone())
                .unwrap_or_default(),
            assigned_slots,
            base_dir: Some(we_dir.to_path_buf()),
            vertex_src,
        };

        let shader_src =
            super::shader::material_user_alpha(&shader_src, &glsl_ctx.const_shader_values);
        let (converted, extracted_props, issues) = convert_we_glsl_ctx(&shader_src, &glsl_ctx);
        let converted = match solid_layer_size {
            Some(size) => super::shader::solid_layer_resolution(&converted, size),
            None => converted,
        };
        let mut property_scripts =
            super::shader::scripted_material_uniforms(&shader_src, &glsl_ctx);
        property_scripts.retain(|k, _| extracted_props.contains_key(k));
        let property_animations =
            super::shader::animated_material_uniforms(&shader_src, &glsl_ctx, &extracted_props);

        // Generate file ID: base for single-pass, base-pass0 etc for multi-pass
        let pass_id = if num_passes == 1 {
            base_layer_id.to_string()
        } else {
            format!("{}-pass{}", base_layer_id, pass_idx)
        };

        let glsl_filename = format!("{}.glsl", pass_id);
        if let Err(e) = std::fs::write(dest.join(&glsl_filename), &converted) {
            warnings.push(format!(
                "Effect '{}' pass {}: write failed: {}",
                display_name, pass_idx, e
            ));
            continue;
        }

        for issue in &issues {
            warnings.push(format!(
                "Effect '{}' pass {} ({}): {}",
                display_name, pass_idx, frag_path, issue
            ));
        }
        if issues.is_empty() {
            warnings.push(format!(
                "Effect '{}' pass {}: shader auto-converted from '{}' — review recommended",
                display_name, pass_idx, frag_path
            ));
        }

        // Build inputs for this pass:
        // - Pass 0: iChannel0 = prev_layer_id (the image/layer being processed)
        // - Pass 1..N: iChannel0 is NOT set — harness auto-wires to previous pass FBO
        let mut inputs: HashMap<u8, String> = HashMap::new();
        let mut input_configs: HashMap<u8, crate::wallpaper::manifest::InputConfig> =
            HashMap::new();
        // Unless pass 0 declares slot 0 as one of the effect's own buffers:
        // cursorripple's first pass reads last frame's ripple state
        // (`_rt_EightBuffer2`), which starts empty. Feeding it the scene made
        // the image's colours a displacement field (3150076389). The harness
        // binds transparent black to an unset slot.
        if pass_idx == 0 && first_pass_reads_previous(&effect_pass.bind) {
            inputs.insert(0u8, prev_layer_id.to_string());
        }

        // A later pass that samples the chain's input says where: effect.json
        // `bind: [{"name": "previous", "index": i}]`. localcontrast's combine
        // reads it from slot 2 (slot 1 is its mask); guessing slot 1 left the
        // shader's albedo unbound and the layer flat grey (2183718817).
        // Slot 0 of a later pass is the previous pass's output, which the
        // harness wires itself.
        let previous_slots: Vec<u8> = effect_pass
            .bind
            .iter()
            .filter(|b| b.name == "previous" && b.index > 0)
            .map(|b| b.index)
            .collect();
        // A later pass that names the previous pass's own target reads that
        // output, and one that binds `previous` to slot 0 reads the chain
        // input there instead: glitter's combine samples the image in slot 0
        // and its tile pattern (`_rt_GlitterTiles`) in slot 1; auto-wiring
        // the tiles into slot 0 turned Rem 3663369963 black.
        let prev_target = pass_idx
            .checked_sub(1)
            .and_then(|i| effect_json.passes.get(i))
            .and_then(|p| p.target.clone());
        let rebound = if pass_idx > 0 {
            previous_at_slot_0(&effect_pass.bind, prev_target.as_deref(), prev_layer_id)
        } else {
            None
        };
        let previous_at_0 = rebound.is_some();
        if let Some(r) = rebound {
            inputs.extend(r);
        }
        if pass_idx > 0 && !previous_slots.is_empty() {
            for slot in previous_slots {
                inputs.insert(slot, prev_layer_id.to_string());
            }
        } else if previous_at_0 {
        } else if num_passes > 1
            && pass_idx + 1 == num_passes
            && effect_pass.bind.is_empty()
            && !inputs.contains_key(&1)
        {
            // No binding declared: the final "blend" pass usually wants the
            // source layer in slot 1.
            inputs.insert(1u8, prev_layer_id.to_string());
        }

        // Additional channels (1-3) with real texture assets
        let max_ch = mat_textures.len().max(scene_textures.len()).min(4);
        for ch in 1..max_ch {
            if inputs.contains_key(&(ch as u8)) {
                continue;
            }
            let val = scene_textures.get(ch).unwrap_or(&serde_json::Value::Null);
            let val = if val.is_null() {
                mat_textures.get(ch).unwrap_or(&serde_json::Value::Null)
            } else {
                val
            };
            if let Some(tex_ref) = val.as_str() {
                if let Some(object_id) = super::scene::image_layer_composite_object_id(tex_ref) {
                    inputs.insert(
                        ch as u8,
                        resolve_composite_input(object_id, self_object_id, prev_layer_id),
                    );
                } else if let Ok(Some((filename, cfg))) = super::scene::extract_effect_texture(
                    pkg, dest, &pass_id, ch as u8, tex_ref, warnings,
                ) {
                    inputs.insert(ch as u8, filename);
                    input_configs.insert(ch as u8, cfg);
                }
            }
        }

        // Fill unassigned slots that have "default":"ASSET_PATH" annotations.
        let default_assets = extract_default_texture_assets(&shader_src, &assigned_slots_copy);
        for (slot, asset_path) in &default_assets {
            if inputs.contains_key(slot) {
                continue;
            }
            if let Ok(Some((filename, cfg))) = super::scene::extract_effect_texture(
                pkg, dest, &pass_id, *slot, asset_path, warnings,
            ) {
                inputs.insert(*slot, filename);
                input_configs.insert(*slot, cfg);
            }
        }

        // The harness binds four channels. A shader that samples a higher
        // slot with a real texture (blend's opacity mask in slot 7) gets it in
        // a low slot the shader does not sample; otherwise iChannel7 degrades
        // to iChannel3 and the mask is ignored (3409898821's eye overlay).
        let texture_at = |slot: usize| -> Option<String> {
            let sv = scene_textures.get(slot).unwrap_or(&serde_json::Value::Null);
            let v = if sv.is_null() {
                mat_textures.get(slot).unwrap_or(&serde_json::Value::Null)
            } else {
                sv
            };
            v.as_str().map(str::to_string)
        };
        let mut remapped = converted.clone();
        for high in 4..8u8 {
            if !samples_channel(&remapped, high) {
                continue;
            }
            let Some(tex_ref) = texture_at(high as usize) else {
                continue;
            };
            if super::scene::image_layer_composite_object_id(&tex_ref).is_some() {
                continue;
            }
            let Some(low) = (1..4u8).find(|&c| !samples_channel(&remapped, c)) else {
                continue;
            };
            if let Ok(Some((filename, cfg))) =
                super::scene::extract_effect_texture(pkg, dest, &pass_id, low, &tex_ref, warnings)
            {
                remapped = move_channel(&remapped, high, low);
                inputs.insert(low, filename);
                input_configs.insert(low, cfg);
            }
        }
        if remapped != converted {
            if let Err(e) = std::fs::write(dest.join(&glsl_filename), &remapped) {
                warnings.push(format!(
                    "Effect '{}' pass {}: write failed: {}",
                    display_name, pass_idx, e
                ));
            }
        }

        // Blend mode: only the final pass gets the effect's blend mode
        let blend = if pass_idx + 1 == num_passes {
            object_blend_mode
                .map(object_blend_mode_to_mural)
                .unwrap_or(BlendMode::Normal)
        } else {
            BlendMode::Normal
        };

        // A later pass that reads one of the effect's downscaled buffers sees
        // that buffer's size in WE (blur's gaussian runs on a quarter-size
        // copy, so its taps are four layer pixels apart; Astroneon 2866924725).
        let input_scales = downscaled_inputs(pass_idx, &effect_pass.bind, &effect_json.fbos);

        // Buffers read out of order: a bind to one of the effect's fbos that
        // is not the previous pass's output (bokeh_blur 2798319181 reads its
        // `_coc` buffer in four passes, `_downscaled1` two passes later).
        // Named in `inputs`; the writing pass gets a `target` below.
        // Pass 0 binding one of the effect's own buffers reads what a later
        // pass left there on the previous frame (motionblur, cursorripple).
        {
            for (slot, name) in out_of_order_fbo_inputs(
                &effect_pass.bind,
                &effect_json.fbos,
                prev_target.as_deref(),
            ) {
                if let std::collections::hash_map::Entry::Vacant(e) = inputs.entry(slot) {
                    e.insert(format!("{NAMED_FBO_INPUT}{name}"));
                    named_fbos.insert(name);
                }
            }
        }

        passes.push(ShaderPass {
            src: glsl_filename,
            input_scales,
            target: None,
            target_scale: None,
            source_target: None,
            source_target_scale: None,
            blend_mode: blend,
            inputs,
            input_configs,
            properties: extracted_props,
            property_scripts,
            property_animations,
        });
        pass_targets.push(effect_pass.target.as_deref());
    }

    assign_named_targets(&mut passes, &pass_targets, &effect_json.fbos, &named_fbos);

    passes
}

/// Binds of a later pass to one of the effect's own fbos other than the
/// previous pass's output, by slot (0-3): buffers read out of order, which
/// the harness keeps by name (bokeh_blur 2798319181 reads `_coc` in four
/// passes and `_downscaled1` two passes after writing it).
fn out_of_order_fbo_inputs(
    bind: &[super::types::WeEffectBind],
    fbos: &[super::types::WeEffectFbo],
    prev_target: Option<&str>,
) -> Vec<(u8, String)> {
    bind.iter()
        .filter(|b| b.index < 4 && prev_target != Some(b.name.as_str()))
        .filter(|b| fbos.iter().any(|f| f.name == b.name))
        .map(|b| (b.index, b.name.clone()))
        .collect()
}

/// A `copy` command between two of the effect's own buffers, as a pass that
/// samples `source` and writes `target` (target assigned with the others).
fn copy_command_pass(
    pass: &super::types::WeEffectFilePass,
    fbos: &[super::types::WeEffectFbo],
    dest: &Path,
    pass_id: &str,
    warnings: &mut Vec<String>,
) -> Option<ShaderPass> {
    if pass.command.as_deref() != Some("copy") {
        return None;
    }
    let source = pass.source.as_deref()?;
    let target = pass.target.as_deref()?;
    if ![source, target]
        .iter()
        .all(|n| fbos.iter().any(|f| f.name == *n))
    {
        return None;
    }
    let src = format!("{pass_id}.glsl");
    let glsl = "out vec4 fragColor;\nvoid main() { fragColor = texture(iChannel0, vUv); }\n";
    if let Err(e) = std::fs::write(dest.join(&src), glsl) {
        warnings.push(format!("copy pass '{pass_id}': write failed: {e}"));
        return None;
    }
    Some(ShaderPass {
        src,
        input_scales: HashMap::new(),
        target: None,
        target_scale: None,
        source_target: None,
        source_target_scale: None,
        blend_mode: BlendMode::Normal,
        inputs: HashMap::from([(0u8, format!("{NAMED_FBO_INPUT}{source}"))]),
        input_configs: HashMap::new(),
        properties: HashMap::new(),
        property_scripts: Default::default(),
        property_animations: Default::default(),
    })
}

/// Marks the pass writing each named fbo with `target` (and the fbo's scale).
/// Pass 0 becomes the layer's own shader (scene.rs), not a `ShaderPass`, so
/// its target travels on the first remaining pass as `source_target`.
fn assign_named_targets(
    passes: &mut [ShaderPass],
    targets: &[Option<&str>],
    fbos: &[super::types::WeEffectFbo],
    named_fbos: &std::collections::HashSet<String>,
) {
    let fbo_scale = |t: &str| {
        fbos.iter()
            .find(|f| f.name == t)
            .and_then(|f| f.scale.filter(|s| *s > 1.0))
    };
    for (pass, target) in passes.iter_mut().zip(targets) {
        if let Some(t) = target.filter(|t| named_fbos.contains(*t)) {
            pass.target = Some(t.to_string());
            pass.target_scale = fbo_scale(t);
        }
    }
    if passes.len() > 1 {
        if let Some(t) = passes[0].target.take() {
            passes[0].target_scale = None;
            passes[1].source_target_scale = fbo_scale(&t);
            passes[1].source_target = Some(t);
        }
    }
}

/// Prefix of a pass input that names one of the effect's own fbos (its
/// writing pass carries the matching `target`): `"__fbo:_coc"`.
pub(super) const NAMED_FBO_INPUT: &str = "__fbo:";

/// Slots of a later pass bound to one of the effect's downscaled buffers, with
/// the buffer's divisor. Pass 0 reads the chain input, never a buffer of its own
/// size.
fn downscaled_inputs(
    pass_idx: usize,
    bind: &[super::types::WeEffectBind],
    fbos: &[super::types::WeEffectFbo],
) -> HashMap<u8, f64> {
    if pass_idx == 0 {
        return HashMap::new();
    }
    bind.iter()
        .filter_map(|b| {
            let fbo = fbos.iter().find(|f| f.name == b.name)?;
            Some((b.index, fbo.scale.filter(|s| *s > 1.0)?))
        })
        .collect()
}

/// A pass input naming the previous pass's output (the harness's scratch
/// buffer), for passes that move it out of slot 0.
pub(super) const PREVIOUS_PASS_INPUT: &str = "__prev_pass";

/// Inputs of a later pass that binds `previous` to slot 0: the chain input
/// there, and the previous pass's output wherever its target is bound.
fn previous_at_slot_0(
    bind: &[super::types::WeEffectBind],
    prev_target: Option<&str>,
    prev_layer_id: &str,
) -> Option<HashMap<u8, String>> {
    if !bind.iter().any(|b| b.name == "previous" && b.index == 0) {
        return None;
    }
    let mut out = HashMap::from([(0u8, prev_layer_id.to_string())]);
    for b in bind {
        if prev_target == Some(b.name.as_str()) {
            out.insert(b.index, PREVIOUS_PASS_INPUT.to_string());
        }
    }
    Some(out)
}

/// Whether an effect's first pass samples the chain input in slot 0: not when
/// it binds one of the effect's own buffers there.
fn first_pass_reads_previous(bind: &[super::types::WeEffectBind]) -> bool {
    !bind.iter().any(|b| b.index == 0 && b.name != "previous")
}

/// Resolve an effect texture that names `_rt_imageLayerComposite_<object_id>_a`.
///
/// A reference to the object's OWN composite from within its own effect chain
/// reads the composite *as built so far* (image + prior effects), which is this
/// effect's input. Resolving it to the object's terminal layer would form a
/// feedback cycle and leave that terminal layer consumed and never drawn (the
/// silent blanks in 2062877434 and 3357402729). A cross-object reference keeps
/// a marker that scene conversion rewrites to the referenced object's final
/// effect layer once all objects exist.
fn resolve_composite_input(object_id: u64, self_object_id: u64, prev_layer_id: &str) -> String {
    if object_id == self_object_id {
        prev_layer_id.to_string()
    } else {
        super::scene::image_layer_composite_marker(object_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_pass_with_previous_in_slot_0_rebinds_its_inputs() {
        use crate::wallpaper::we::types::WeEffectBind;
        let b = |n: &str, i: u8| WeEffectBind { name: n.into(), index: i };
        // glitter combine: image in 0, the prepare pass's tiles in 1.
        let r = previous_at_slot_0(&[b("previous", 0), b("_rt_GlitterTiles", 1)], Some("_rt_GlitterTiles"), "obj-17-shine").unwrap();
        assert_eq!(r.get(&0).map(String::as_str), Some("obj-17-shine"));
        assert_eq!(r.get(&1).map(String::as_str), Some(PREVIOUS_PASS_INPUT));
        assert!(previous_at_slot_0(&[b("previous", 2)], None, "x").is_none());
    }

    #[test]
    fn first_pass_with_its_own_buffer_in_slot_0_gets_no_previous() {
        use crate::wallpaper::we::types::WeEffectBind;
        let b = |n: &str, i: u8| WeEffectBind { name: n.into(), index: i };
        assert!(first_pass_reads_previous(&[]));
        assert!(first_pass_reads_previous(&[b("previous", 0)]));
        assert!(first_pass_reads_previous(&[b("_rt_Mask", 1)]));
        assert!(!first_pass_reads_previous(&[b("_rt_EightBuffer2", 0)]));
    }

    #[test]
    fn own_layer_composite_resolves_to_previous_layer_not_a_cycle() {
        assert_eq!(resolve_composite_input(13, 13, "obj-13-godrays"), "obj-13-godrays");
        assert_eq!(resolve_composite_input(13, 13, "obj-13"), "obj-13");
        // Another object's composite stays a forward-resolvable marker.
        let marker = crate::wallpaper::we::scene::image_layer_composite_marker(7);
        assert_eq!(resolve_composite_input(7, 13, "obj-13"), marker);
        assert_ne!(marker, "obj-13");
    }
    fn empty_pass() -> ShaderPass {
        serde_json::from_str(r#"{"src":"p.glsl"}"#).unwrap()
    }

    #[test]
    fn out_of_order_fbo_reads_are_named_and_their_writers_targeted() {
        use crate::wallpaper::we::types::{WeEffectBind, WeEffectFbo};
        let b = |n: &str, i: u8| WeEffectBind {
            name: n.into(),
            index: i,
        };
        let fbos = vec![
            WeEffectFbo {
                name: "_downscaled1".into(),
                scale: Some(4.0),
            },
            WeEffectFbo {
                name: "_coc".into(),
                scale: None,
            },
        ];
        // bokeh pass 3: its own `_downscaled1` two passes after writing it, `_coc`
        // from pass 1; the previous pass's `_full2` is the chain and stays out.
        let mut r = out_of_order_fbo_inputs(
            &[b("_downscaled1", 0), b("_coc", 1), b("_full2", 2)],
            &fbos,
            Some("_full2"),
        );
        r.sort();
        assert_eq!(
            r,
            vec![(0, "_downscaled1".to_string()), (1, "_coc".to_string())]
        );
        // The chain input and ordinary textures are not fbos.
        assert!(out_of_order_fbo_inputs(&[b("previous", 0)], &fbos, None).is_empty());

        let mut passes: Vec<ShaderPass> = (0..3).map(|_| empty_pass()).collect();
        let named: std::collections::HashSet<String> =
            ["_downscaled1".to_string(), "_coc".to_string()].into();
        assign_named_targets(
            &mut passes,
            &[Some("_downscaled1"), Some("_coc"), Some("_full1")],
            &fbos,
            &named,
        );
        // Pass 0 is the layer shader: its target rides on pass 1.
        assert_eq!(passes[0].target, None);
        assert_eq!(passes[1].source_target.as_deref(), Some("_downscaled1"));
        assert_eq!(passes[1].source_target_scale, Some(4.0));
        assert_eq!(passes[1].target.as_deref(), Some("_coc"));
        assert_eq!(passes[1].target_scale, None);
        // `_full1` is only read in order: no named buffer.
        assert_eq!(passes[2].target, None);
    }

    #[test]
    fn copy_command_becomes_a_pass_between_effect_buffers() {
        let effect: super::super::types::WeEffectFile = serde_json::from_str(
            r#"{"passes": [
                  {"material": "a", "target": "_rt_B2", "bind": [{"name": "previous", "index": 0}, {"name": "_rt_B1", "index": 1}]},
                  {"command": "copy", "target": "_rt_B1", "source": "_rt_B2"},
                  {"command": "copy", "target": "_rt_X", "source": "_rt_B2"}
                ],
                "fbos": [{"name": "_rt_B1"}, {"name": "_rt_B2"}]}"#,
        )
        .unwrap();
        let dir = std::env::temp_dir().join(format!("mural-copy-pass-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = Dir(dir);
        let mut w = Vec::new();
        let copy = copy_command_pass(
            &effect.passes[1],
            &effect.fbos,
            dir.path(),
            "l-pass1",
            &mut w,
        )
        .unwrap();
        assert_eq!(
            copy.inputs.get(&0).map(String::as_str),
            Some("__fbo:_rt_B2")
        );
        assert!(std::fs::read_to_string(dir.path().join(&copy.src))
            .unwrap()
            .contains("texture(iChannel0, vUv)"));
        // Not one of the effect's buffers; and a material pass is not a copy.
        assert!(
            copy_command_pass(&effect.passes[2], &effect.fbos, dir.path(), "x", &mut w).is_none()
        );
        assert!(
            copy_command_pass(&effect.passes[0], &effect.fbos, dir.path(), "y", &mut w).is_none()
        );
        // The first pass reads last frame's copy by name.
        assert_eq!(
            out_of_order_fbo_inputs(&effect.passes[0].bind, &effect.fbos, None),
            vec![(1, "_rt_B1".to_string())]
        );
    }

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn blur_passes_read_quarter_size_buffers() {
        // The shape of WE's effects/blur/effect.json.
        let e: crate::wallpaper::we::types::WeEffectFile = serde_json::from_str(
            r#"{"fbos": [{"name": "_rt_Q1", "scale": 4, "format": "rgba_backbuffer"},
                         {"name": "_rt_Q2", "scale": 4}, {"name": "_rt_Full"}],
                "passes": [
                  {"material": "d", "target": "_rt_Q1", "bind": [{"name": "previous", "index": 0}]},
                  {"material": "x", "target": "_rt_Q2", "bind": [{"name": "_rt_Q1", "index": 0}]},
                  {"material": "c", "bind": [{"name": "_rt_Q2", "index": 0}, {"name": "previous", "index": 2}, {"name": "_rt_Full", "index": 1}]}
                ]}"#,
        )
        .unwrap();
        let at = |i: usize| downscaled_inputs(i, &e.passes[i].bind, &e.fbos);
        assert!(at(0).is_empty());
        assert_eq!(at(1), HashMap::from([(0u8, 4.0)]));
        assert_eq!(at(2), HashMap::from([(0u8, 4.0)]));
    }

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
    fn test_extract_effect_pipeline_missing_effect_file() {
        let tmp = std::env::temp_dir().join("mural_test_eff_pipeline");
        std::fs::create_dir_all(&tmp).unwrap();
        let pkg_path = tmp.join("scene_efp.pkg");
        let mut pkg = make_empty_pkg(&pkg_path);
        let dest = tmp.join("dest_efp");
        std::fs::create_dir_all(&dest).unwrap();

        let effect = crate::wallpaper::we::types::WeEffect {
            name: Some("Bloom".to_string()),
            file: Some("effects/bloom/effect.json".to_string()),
            visible: serde_json::Value::Bool(true),
            passes: None,
        };

        let mut warnings = Vec::new();
        let passes = extract_effect_pipeline(
            &mut pkg,
            &tmp,
            &dest,
            "effects/bloom/effect.json",
            &effect,
            "obj1-bloom",
            "obj1",
            1,
            None,
            None,
            &mut warnings,
        );

        assert!(passes.is_empty());
        assert!(warnings.iter().any(|w| w.contains("not found in pkg")));
    }
}

/// Whether converted GLSL samples `iChannel{n}` outside the preamble's
/// `#define iChannel4 iChannel3` fallbacks.
fn samples_channel(glsl: &str, n: u8) -> bool {
    let word = regex::Regex::new(&format!(r"\biChannel{n}\b")).unwrap();
    glsl.lines()
        .filter(|l| !l.trim_start().starts_with("#define iChannel"))
        .any(|l| word.is_match(l))
}

/// Point a shader's uses of slot `from` (sampler and its resolution) at `to`,
/// leaving the preamble's fallback defines alone.
fn move_channel(glsl: &str, from: u8, to: u8) -> String {
    let sampler = regex::Regex::new(&format!(r"\biChannel{from}\b")).unwrap();
    let res = regex::Regex::new(&format!(r"\bg_Texture{from}Resolution\b")).unwrap();
    let mut out = String::with_capacity(glsl.len());
    for line in glsl.split_inclusive('\n') {
        if line.trim_start().starts_with("#define iChannel") {
            out.push_str(line);
        } else {
            let l = sampler.replace_all(line, format!("iChannel{to}").as_str());
            out.push_str(&res.replace_all(&l, format!("g_Texture{to}Resolution").as_str()));
        }
    }
    out
}

#[cfg(test)]
mod channel_remap_tests {
    use super::*;

    #[test]
    fn high_channel_moves_to_a_free_low_slot() {
        let glsl = "#define iChannel7 iChannel3\nvoid main() {\nvec4 a = texture2D(iChannel0, vUv) * texture2D(iChannel1, vUv);\nfloat m = texture2D(iChannel7, vUv * g_Texture7Resolution / g_Texture7Resolution).r;\n}\n";
        assert!(samples_channel(glsl, 7));
        assert!(!samples_channel(glsl, 2));
        assert!(!samples_channel(glsl, 3));
        let out = move_channel(glsl, 7, 2);
        assert!(out.starts_with("#define iChannel7 iChannel3\n"));
        assert!(
            out.contains("texture2D(iChannel2, vUv * g_Texture2Resolution / g_Texture2Resolution)")
        );
        assert!(!samples_channel(&out, 7));
    }
}
