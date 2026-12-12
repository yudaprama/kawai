//! Pose-bake: sample a rigged glTF 2.0 `.glb` (skin + animation clip + morph
//! targets) at a point in time into a POSED, static `.glb`.
//!
//! Why this lives here and not in the renderer: Jolteon's importer is a
//! static-mesh loader — it reads POSITION/NORMAL/indices, composes node TRS
//! matrices and materials, and has no skinning vocabulary at all. A BoneDry
//! rig+clip export therefore renders as its bind pose. Baking is pure
//! preprocessing instead: read the skin (`JOINTS_0`/`WEIGHTS_0`,
//! `inverseBindMatrices`), sample the animation channels at `t`, apply linear
//! blend skinning plus morph-target weights, and emit a fresh glb whose
//! vertices are already in the posed world space. The renderer keeps seeing a
//! static mesh; nothing downstream changes.
//!
//! What is sampled, per glTF 2.0 spec order:
//! * morph targets FIRST (mesh-space deltas: `v + Σ wₖ·Δₖ`),
//! * then skinning (`Σⱼ wⱼ·(globalJointⱼ · inverseBindⱼ)·v`), with skinned
//!   nodes ignoring their own node transform as the spec requires.
//!
//! What is emitted: one root node, one mesh, world-space-baked
//! POSITION/NORMAL, u32 indices, and the source materials' scalar factors
//! (`baseColorFactor`/`metallicFactor`/`roughnessFactor`/`doubleSided`/
//! `emissiveFactor`). Textures are deliberately NOT copied — the lane's rigged
//! inputs are procedural exports (BoneDry), not textured assets, and a posed
//! file lives in scratch for one render.
//!
//! Interpolation: LINEAR (rotations via shortest-path slerp), STEP, and
//! CUBICSPLINE are read; BoneDry's exporter writes LINEAR only, the other two
//! exist because the spec allows any producer. Only `JOINTS_0`/`WEIGHTS_0`
//! (the standard 4 influences) are read.

use serde_json::{json, Value};

/// A successful bake: the posed glb plus the counters the lane reports.
#[derive(Debug)]
pub struct PoseBake {
    /// The posed `.glb` bytes (single node, world-space baked vertices).
    pub glb: Vec<u8>,
    /// Joint count of the skin that was baked.
    pub joints: usize,
    /// The animation that was sampled (name when the source named it).
    pub clip: Option<String>,
    /// The sampled time, clamped into `[0, duration]`.
    pub seconds: f64,
    /// The clip's duration in seconds.
    pub duration: f64,
    /// Morph targets that rode the sampled weights channels.
    pub morph_targets: usize,
}

/// Bake `bytes` (a `.glb`) at time `at` seconds, choosing `clip` by name (or
/// the first animation when `None`).
///
/// Returns `Ok(None)` when the glb carries neither a skin nor an animation —
/// there is nothing to pose and the caller should keep importing the original
/// file unchanged.
pub fn bake(bytes: &[u8], at: f64, clip: Option<&str>) -> Result<Option<PoseBake>, String> {
    let (root, bin) = parse_glb(bytes)?;

    let animations = root
        .get("animations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let skins = root
        .get("skins")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if animations.is_empty() && skins.is_empty() {
        return Ok(None);
    }

    let nodes = nodes(&root)?;
    // Rest transforms first: nodes a channel never targets keep their own
    // static TRS (a translated static prop must not snap to the origin).
    let mut sampled: Vec<NodeLocal> = rest_locals(&root)?;

    // Animation: pick by name, else the first. Rest pose stays where a
    // channel does not target a node.
    let mut clip_name = None;
    let mut duration = 0.0_f64;
    if !animations.is_empty() {
        let anim = pick_animation(&animations, clip)?;
        clip_name = anim
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|s| !s.is_empty());
        let (_, dur) = sample_animation(anim, &root, &bin, at, &nodes, &mut sampled)?;
        duration = dur;
    }

    // Skins: inverse bind matrices per joint.
    let mut skins_parsed = Vec::with_capacity(skins.len());
    for skin in &skins {
        let joints: Vec<usize> = skin
            .get("joints")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_u64().map(|i| i as usize)).collect())
            .unwrap_or_default();
        let ibm = skin
            .get("inverseBindMatrices")
            .and_then(Value::as_u64)
            .map(|i| read_accessor_mat4(&root, &bin, i as usize))
            .transpose()?
            .unwrap_or_else(|| vec![Mat4::IDENTITY; joints.len()]);
        if ibm.len() < joints.len() {
            return Err(format!(
                "skin has {} joints but only {} inverse bind matrices",
                joints.len(),
                ibm.len()
            ));
        }
        skins_parsed.push(SkinData { joints, inverse_bind: ibm });
    }

    // World matrices from the sampled locals, walked from the scene roots.
    let world = world_matrices(&root, &nodes, &sampled)?;

    // Global joint matrices per skin: sampled pose × inverse bind.
    let joint_mats: Vec<Vec<Mat4>> = skins_parsed
        .iter()
        .map(|skin| {
            skin.joints
                .iter()
                .map(|&j| world.get(j).copied().unwrap_or(Mat4::IDENTITY) * skin.inverse_bind[j_index(&skin.joints, j)])
                .collect()
        })
        .collect();

    // Bake every mesh instance in the scene: skinned primitives via LBS,
    // static ones via their node's world matrix.
    let mut out_prims: Vec<OutPrim> = Vec::new();
    let mut morph_count = 0usize;
    let mut mesh_instances: Vec<(usize, usize, Option<usize>)> = Vec::new(); // (node, mesh, skin)
    for (ni, node) in nodes.iter().enumerate() {
        if let Some(mesh) = node.mesh {
            let skin = node.skin.map(|s| s as usize);
            mesh_instances.push((ni, mesh as usize, skin));
        }
    }
    mesh_instances.sort();
    for (ni, mesh_idx, skin_idx) in mesh_instances {
        let mesh = root
            .get("meshes")
            .and_then(Value::as_array)
            .and_then(|m| m.get(mesh_idx))
            .ok_or_else(|| format!("node {ni} references missing mesh {mesh_idx}"))?;
        let weights = sampled
            .get(ni)
            .map(|n| n.weights.clone())
            .unwrap_or_default();
        let skin = skin_idx.map(|s| (&skins_parsed[s], joint_mats[s].as_slice()));
        for prim_out in bake_primitive(&root, &bin, mesh, &world[ni], skin, &weights, &mut morph_count)? {
            out_prims.push(prim_out);
        }
    }
    if out_prims.is_empty() {
        return Err("the glb has no renderable primitive (every mesh lacks POSITION)".to_string());
    }

    let glb = write_glb(&root, &out_prims)?;
    let seconds = if duration > 0.0 { at.clamp(0.0, duration) } else { 0.0 };
    Ok(Some(PoseBake {
        glb,
        joints: skins_parsed.first().map(|s| s.joints.len()).unwrap_or(0),
        clip: clip_name,
        seconds,
        duration,
        morph_targets: morph_count,
    }))
}

// ─── glb reading ────────────────────────────────────────────────────────────

/// GLB container: one JSON chunk (the document) + one binary chunk (the
/// buffers), both 4-byte aligned per spec.
fn parse_glb(bytes: &[u8]) -> Result<(Value, Vec<u8>), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"glTF" {
        return Err("not a glb (bad magic)".to_string());
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != 2 {
        return Err(format!("unsupported glTF version {version}"));
    }
    let mut pos = 12usize;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin: Vec<u8> = Vec::new();
    while pos + 8 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let ctype = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
        pos += 8;
        if pos + len > bytes.len() {
            return Err("truncated glb chunk".to_string());
        }
        match ctype {
            0x4E4F_534A => json_chunk = Some(&bytes[pos..pos + len]), // 'JSON'
            0x004E_4942 => bin = bytes[pos..pos + len].to_vec(),       // 'BIN\0'
            _ => {}
        }
        pos += len;
    }
    let json_bytes = json_chunk.ok_or("glb has no JSON chunk")?;
    let root: Value = serde_json::from_slice(json_bytes).map_err(|e| format!("invalid glb JSON: {e}"))?;
    Ok((root, bin))
}

/// One node's own transform: TRS (with the animation overrides) or its
/// baked-in `matrix`, plus the morph weights its mesh instance shows.
#[derive(Clone)]
struct NodeLocal {
    translation: [f64; 3],
    rotation: [f64; 4],
    scale: [f64; 3],
    weights: Vec<f64>,
    matrix: Option<[f64; 16]>,
}

impl Default for NodeLocal {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            weights: Vec::new(),
            matrix: None,
        }
    }
}

struct NodeData {
    mesh: Option<u64>,
    skin: Option<u64>,
}

fn nodes(root: &Value) -> Result<Vec<NodeData>, String> {
    let nodes = root
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or("glb has no nodes")?;
    Ok(nodes
        .iter()
        .map(|n| NodeData {
            mesh: n.get("mesh").and_then(Value::as_u64),
            skin: n.get("skin").and_then(Value::as_u64),
        })
        .collect())
}

/// Every node's static transform as a `NodeLocal` — the base the animation
/// channels override component-wise.
fn rest_locals(root: &Value) -> Result<Vec<NodeLocal>, String> {
    let nodes = root
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or("glb has no nodes")?;
    Ok(nodes
        .iter()
        .map(|n| NodeLocal {
            translation: match n.get("translation").and_then(Value::as_array) {
                Some(a) if a.len() == 3 => [
                    a[0].as_f64().unwrap_or(0.0),
                    a[1].as_f64().unwrap_or(0.0),
                    a[2].as_f64().unwrap_or(0.0),
                ],
                _ => [0.0; 3],
            },
            rotation: match n.get("rotation").and_then(Value::as_array) {
                Some(a) if a.len() == 4 => [
                    a[0].as_f64().unwrap_or(0.0),
                    a[1].as_f64().unwrap_or(0.0),
                    a[2].as_f64().unwrap_or(0.0),
                    a[3].as_f64().unwrap_or(1.0),
                ],
                _ => [0.0, 0.0, 0.0, 1.0],
            },
            scale: match n.get("scale").and_then(Value::as_array) {
                Some(a) if a.len() == 3 => [
                    a[0].as_f64().unwrap_or(1.0),
                    a[1].as_f64().unwrap_or(1.0),
                    a[2].as_f64().unwrap_or(1.0),
                ],
                _ => [1.0; 3],
            },
            weights: n
                .get("weights")
                .and_then(Value::as_array)
                .map(|w| w.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect())
                .unwrap_or_default(),
            matrix: n
                .get("matrix")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 16)
                .map(|a| {
                    let mut m = [0.0_f64; 16];
                    for (i, v) in a.iter().enumerate() {
                        m[i] = v.as_f64().unwrap_or(0.0);
                    }
                    m
                }),
        })
        .collect())
}

fn pick_animation<'a>(animations: &'a [Value], clip: Option<&str>) -> Result<&'a Value, String> {
    if let Some(name) = clip {
        animations
            .iter()
            .find(|a| a.get("name").and_then(Value::as_str) == Some(name))
            .ok_or_else(|| {
                let names: Vec<&str> = animations
                    .iter()
                    .filter_map(|a| a.get("name").and_then(Value::as_str))
                    .collect();
                format!(
                    "clip {name:?} not found — the glb carries {}",
                    if names.is_empty() {
                        "unnamed clip(s)".to_string()
                    } else {
                        names.join(", ")
                    }
                )
            })
    } else {
        animations
            .first()
            .ok_or_else(|| "the glb has no animations".to_string())
    }
}

/// Apply every channel's sampled value at `at` into `sampled`. Returns the
/// clamped time and the clip duration (the last sampler key).
fn sample_animation(
    anim: &Value,
    root: &Value,
    bin: &[u8],
    at: f64,
    nodes: &[NodeData],
    sampled: &mut [NodeLocal],
) -> Result<(f64, f64), String> {
    let samplers = anim
        .get("samplers")
        .and_then(Value::as_array)
        .ok_or("animation has no samplers")?;
    let channels = anim
        .get("channels")
        .and_then(Value::as_array)
        .ok_or("animation has no channels")?;

    // Sampler inputs first: durations and cached key series.
    let mut inputs: Vec<Vec<f64>> = Vec::with_capacity(samplers.len());
    let mut duration = 0.0_f64;
    for sampler in samplers {
        let times = sampler
            .get("input")
            .and_then(Value::as_u64)
            .map(|i| read_accessor_scalars(root, bin, i as usize))
            .transpose()?
            .ok_or("animation sampler has no input")?;
        if let Some(last) = times.last() {
            duration = duration.max(*last);
        }
        inputs.push(times);
    }
    let t = at.clamp(0.0, duration);

    for channel in channels {
        let sampler_idx = channel.get("sampler").and_then(Value::as_u64).unwrap_or(0) as usize;
        let Some(sampler) = samplers.get(sampler_idx) else {
            continue;
        };
        let target = channel.get("target").ok_or("channel has no target")?;
        let node_idx = target.get("node").and_then(Value::as_u64).unwrap_or(0) as usize;
        if node_idx >= nodes.len() {
            continue;
        }
        let path = target.get("path").and_then(Value::as_str).unwrap_or("");
        let input = &inputs[sampler_idx.min(inputs.len() - 1)];
        let output_idx = sampler
            .get("output")
            .and_then(Value::as_u64)
            .ok_or("animation sampler has no output")? as usize;
        let interpolation = sampler
            .get("interpolation")
            .and_then(Value::as_str)
            .unwrap_or("LINEAR");

        match path {
            "weights" => {
                let count = nodes
                    .get(node_idx)
                    .and_then(|n| n.mesh)
                    .and_then(|mesh| {
                        root.get("meshes")
                            .and_then(Value::as_array)
                            .and_then(|m| m.get(mesh as usize))
                            .and_then(|m| m.get("weights"))
                            .and_then(Value::as_array)
                            .map(|w| w.len())
                            .or_else(|| {
                                // No default weights: count the morph targets of the
                                // first primitive.
                                m_first_target_count(root, mesh as usize)
                            })
                    })
                    .unwrap_or(0);
                if count == 0 {
                    continue;
                }
                let values = sample_channel(root, bin, output_idx, input, t, interpolation, count)?;
                let slot = &mut sampled[node_idx];
                if slot.weights.is_empty() {
                    // Start from the mesh's default weights when the channel
                    // does not cover every target.
                    slot.weights = default_weights(root, node_idx, count);
                }
                for (k, v) in values.iter().enumerate().take(count) {
                    if k < slot.weights.len() {
                        slot.weights[k] = *v;
                    } else {
                        slot.weights.push(*v);
                    }
                }
            }
            "translation" | "rotation" | "scale" => {
                let size = if path == "rotation" { 4 } else { 3 };
                let values = sample_channel(root, bin, output_idx, input, t, interpolation, size)?;
                let slot = &mut sampled[node_idx];
                match path {
                    "translation" => slot.translation = [values[0], values[1], values[2]],
                    "scale" => slot.scale = [values[0], values[1], values[2]],
                    _ => slot.rotation = [values[0], values[1], values[2], values[3]],
                }
            }
            _ => {}
        }
    }
    Ok((t, duration))
}

fn m_first_target_count(root: &Value, mesh_idx: usize) -> Option<usize> {
    root.get("meshes")?
        .as_array()?
        .get(mesh_idx)?
        .get("primitives")?
        .as_array()?
        .first()?
        .get("targets")?
        .as_array()
        .map(Vec::len)
}

fn default_weights(root: &Value, node_idx: usize, count: usize) -> Vec<f64> {
    let mesh = nodes(root).ok().and_then(|n| n.get(node_idx).and_then(|nd| nd.mesh));
    let defaults = mesh.and_then(|mesh| {
        root.get("meshes")?
            .as_array()?
            .get(mesh as usize)?
            .get("weights")?
            .as_array()
            .map(|w| w.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect())
    });
    defaults.unwrap_or_else(|| vec![0.0; count])
}

/// Evaluate one sampler at `t`. Output components are read per key; `count`
/// is the components per key (1 for scalar weights, 3 vec, 4 quat).
fn sample_channel(
    root: &Value,
    bin: &[u8],
    output_idx: usize,
    input: &[f64],
    t: f64,
    interpolation: &str,
    count: usize,
) -> Result<Vec<f64>, String> {
    match interpolation {
        "CUBICSPLINE" => {
            // Output layout per key: [inTangent, value, outTangent] — the
            // accessor is the ORDINARY vec type with count = 3 × keys, so
            // read it flat through its own components.
            let values = read_accessor_rows(root, bin, output_idx)?;
            // Keyframes are values.len() / (3 * keys)… the accessor holds
            // 3 rows per key in sequence.
            let keys = input.len();
            let rows_per_key = count * 3;
            if values.len() < keys * rows_per_key {
                return Err("CUBICSPLINE output shorter than its input".to_string());
            }
            let key = match last_key_at_or_before(input, t) {
                Some(k) if k + 1 < keys => k,
                _ => {
                    let start = (keys - 1) * rows_per_key + count;
                    return Ok(values[start..start + count].to_vec());
                }
            };
            let t1 = input[key];
            let t2 = input[key + 1];
            let dt = (t2 - t1).max(1e-9);
            let u = ((t - t1) / dt).clamp(0.0, 1.0);
            let base = key * rows_per_key;
            let next = base + rows_per_key;
            let mut out = Vec::with_capacity(count);
            for c in 0..count {
                let v1 = values[base + count + c];
                let a = values[base + 2 * count + c] * dt; // out-tangent of key
                let v2 = values[next + count + c];
                let b = values[next + c] * dt; // in-tangent of next key
                let u2 = u * u;
                let u3 = u2 * u;
                out.push(
                    (2.0 * u3 - 3.0 * u2) * v1 + (u3 - 2.0 * u2 + u) * a
                        + (-2.0 * u3 + 3.0 * u2) * v2
                        + (u3 - u2) * b,
                );
            }
            Ok(out)
        }
        _ => {
            let values = read_accessor_rows(root, bin, output_idx)?;
            let key = match last_key_at_or_before(input, t) {
                Some(k) => k,
                None => return Ok(values[..count].to_vec()),
            };
            if key + 1 >= input.len() || key + 1 >= values.len() {
                let start = key * count;
                if start + count > values.len() {
                    return Err("animation output shorter than its input".to_string());
                }
                return Ok(values[start..start + count].to_vec());
            }
            if interpolation == "STEP" {
                return Ok(values[key * count..key * count + count].to_vec());
            }
            // LINEAR (spec default). Vec paths lerp; a VEC4 path is a
            // rotation quaternion — component lerp is not a rotation, so it
            // slerps.
            let t1 = input[key];
            let t2 = input[key + 1];
            let u = if t2 > t1 { ((t - t1) / (t2 - t1)).clamp(0.0, 1.0) } else { 0.0 };
            let start = key * count;
            let next = (key + 1) * count;
            if next + count > values.len() {
                return Err(format!(
                    "animation output has {} floats, key {} needs {}..{}",
                    values.len(), key, next, next + count
                ));
            }
            let a = &values[start..start + count];
            let b = &values[next..next + count];
            if count == 4 {
                let qa = [a[0], a[1], a[2], a[3]];
                let qb = [b[0], b[1], b[2], b[3]];
                return Ok(lerp_quat(qa, qb, u).to_vec());
            }
            Ok(a.iter().zip(b).map(|(x, y)| x + (y - x) * u).collect())
        }
    }
}

fn last_key_at_or_before(input: &[f64], t: f64) -> Option<usize> {
    // Inputs are required ascending; a partition scan keeps this linear.
    input.iter().position(|&x| x > t).map_or(Some(input.len() - 1), |i| {
        if i == 0 {
            None
        } else {
            Some(i - 1)
        }
    })
}

// ─── accessors ──────────────────────────────────────────────────────────────

/// Read one accessor FLAT: every element's components in order (componentType
/// and normalized flags handled; interleaved layouts honoured via byteStride).
/// The element layout is the accessor's own declared type — callers index by
/// their own grouping (a CUBICSPLINE weights output, for instance, is SCALAR
/// with count = keys × targets × 3, never rows of `count`).
fn read_accessor_rows(root: &Value, bin: &[u8], idx: usize) -> Result<Vec<f64>, String> {
    let (bytes, stride, comp, normalized, elements, comps) = accessor_span(root, bin, idx)?;
    let comp_bytes = component_bytes(comp)?;
    let row = stride.max(comp_bytes * comps);
    let mut out = Vec::with_capacity(elements * comps);
    for r in 0..elements {
        let base = r * row;
        for c in 0..comps {
            let o = base + c * comp_bytes;
            let raw = component_f64(&bytes, o, comp, normalized)
                .map_err(|e| format!("accessor {idx} row {r} comp {c}: {e} (span {} bytes)", bytes.len()))?;
            out.push(raw);
        }
    }
    Ok(out)
}

fn read_accessor_scalars(root: &Value, bin: &[u8], idx: usize) -> Result<Vec<f64>, String> {
    read_accessor_rows(root, bin, idx)
}

fn read_accessor_vec3s(root: &Value, bin: &[u8], idx: usize) -> Result<Vec<[f64; 3]>, String> {
    let rows = read_accessor_rows(root, bin, idx)?;
    Ok(rows.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect())
}

fn read_accessor_mat4(root: &Value, bin: &[u8], idx: usize) -> Result<Vec<Mat4>, String> {
    let rows = read_accessor_rows(root, bin, idx)?;
    Ok(rows
        .chunks_exact(16)
        // glTF matrices are column-major; Mat4 is row-major.
        .map(|c| Mat4::from_column_major(&c.iter().map(|v| *v as f32).collect::<Vec<_>>()))
        .collect())
}

fn accessor_span<'a>(
    root: &'a Value,
    bin: &'a [u8],
    idx: usize,
) -> Result<(&'a [u8], usize, usize, bool, usize, usize), String> {
    let acc = root
        .get("accessors")
        .and_then(Value::as_array)
        .and_then(|a| a.get(idx))
        .ok_or_else(|| format!("accessor {idx} missing"))?;
    let bv_idx = acc
        .get("bufferView")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("accessor {idx} has no bufferView"))?;
    let bv = root
        .get("bufferViews")
        .and_then(Value::as_array)
        .and_then(|a| a.get(bv_idx as usize))
        .ok_or_else(|| format!("bufferView {bv_idx} missing"))?;
    let buf_idx = bv.get("buffer").and_then(Value::as_u64).unwrap_or(0);
    if buf_idx != 0 {
        return Err(format!("accessor {idx} references buffer {buf_idx}; only the glb's binary chunk (buffer 0) is read"));
    }
    let off = bv.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let acc_off = acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let comp = acc.get("componentType").and_then(Value::as_u64).unwrap_or(5126) as usize;
    let normalized = acc.get("normalized").and_then(Value::as_bool).unwrap_or(false);
    let ctype = acc
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("accessor {idx} has no type"))?;
    let comps = match ctype {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        other => return Err(format!("unsupported accessor type {other}")),
    };
    let n = acc.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
    let comp_bytes = component_bytes(comp)?;
    let stride = bv
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|s| s as usize)
        .unwrap_or(comp_bytes * comps);
    let byte_len = n * stride;
    let start = (off + acc_off).min(bin.len());
    let end = start.saturating_add(byte_len).min(bin.len());
    if end <= start {
        return Err(format!("accessor {idx} spans no bytes"));
    }
    Ok((&bin[start..end], stride, comp, normalized, n, comps))
}

fn component_bytes(comp: usize) -> Result<usize, String> {
    match comp {
        5120 | 5121 => Ok(1),
        5122 | 5123 => Ok(2),
        5125 | 5126 => Ok(4),
        other => Err(format!("unsupported componentType {other}")),
    }
}

fn component_f64(bytes: &[u8], o: usize, comp: usize, normalized: bool) -> Result<f64, String> {
    if o >= bytes.len() {
        return Err("accessor read past its buffer view".to_string());
    }
    Ok(match comp {
        5126 => f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as f64,
        5123 => {
            let v = u16::from_le_bytes(bytes[o..o + 2].try_into().unwrap());
            if normalized {
                v as f64 / 65535.0
            } else {
                v as f64
            }
        }
        5121 => {
            let v = bytes[o];
            if normalized {
                v as f64 / 255.0
            } else {
                v as f64
            }
        }
        5125 => u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as f64,
        5122 => i16::from_le_bytes(bytes[o..o + 2].try_into().unwrap()) as f64,
        5120 => bytes[o] as i8 as f64,
        _ => return Err("unsupported component".to_string()),
    })
}

// ─── math ───────────────────────────────────────────────────────────────────

/// Row-major 4×4. Tiny on purpose: the bake needs multiply, point/dir
/// transforms, TRS composition and nothing else.
#[derive(Clone, Copy)]
struct Mat4 {
    m: [[f32; 4]; 4],
}

impl Mat4 {
    const IDENTITY: Mat4 = Mat4 {
        m: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    /// glTF `matrix` arrays are column-major.
    fn from_column_major(a: &[f32]) -> Mat4 {
        let mut m = [[0.0_f32; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                m[r][c] = a[c * 4 + r];
            }
        }
        Mat4 { m }
    }

    fn from_trs(t: [f64; 3], r: [f64; 4], s: [f64; 3]) -> Mat4 {
        // Rest-pose quats from arbitrary files are not always unit; the
        // rotation formula below assumes one.
        let len = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2] + r[3] * r[3]).sqrt();
        let r = if len > 1e-9 {
            [r[0] / len, r[1] / len, r[2] / len, r[3] / len]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let (x, y, z, w) = (r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32);
        let (xx, yy, zz) = (x * x, y * y, z * z);
        let (xy, xz, yz) = (x * y, x * z, y * z);
        let (wx, wy, wz) = (w * x, w * y, w * z);
        let rot = [
            [1.0 - 2.0 * (yy + zz), 2.0 * (xy - wz), 2.0 * (xz + wy)],
            [2.0 * (xy + wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz - wx)],
            [2.0 * (xz - wy), 2.0 * (yz + wx), 1.0 - 2.0 * (xx + yy)],
        ];
        let mut m = [[0.0_f32; 4]; 4];
        for r in 0..3 {
            for c in 0..3 {
                m[r][c] = rot[r][c] * s[c] as f32;
            }
            m[r][3] = t[r] as f32;
        }
        m[3] = [0.0, 0.0, 0.0, 1.0];
        Mat4 { m }
    }

    fn mul(&self, rhs: &Mat4) -> Mat4 {
        let mut m = [[0.0_f32; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                m[r][c] = (0..4).map(|k| self.m[r][k] * rhs.m[k][c]).sum();
            }
        }
        Mat4 { m }
    }

    fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let m = &self.m;
        let (px, py, pz) = (p[0] as f32, p[1] as f32, p[2] as f32);
        [
            (m[0][0] * px + m[0][1] * py + m[0][2] * pz + m[0][3]) as f64,
            (m[1][0] * px + m[1][1] * py + m[1][2] * pz + m[1][3]) as f64,
            (m[2][0] * px + m[2][1] * py + m[2][2] * pz + m[2][3]) as f64,
        ]
    }

    /// The linear part — normals (rotation/scale/shear of the transform).
    fn dir(&self, d: [f64; 3]) -> [f64; 3] {
        let m = &self.m;
        let (dx, dy, dz) = (d[0] as f32, d[1] as f32, d[2] as f32);
        [
            (m[0][0] * dx + m[0][1] * dy + m[0][2] * dz) as f64,
            (m[1][0] * dx + m[1][1] * dy + m[1][2] * dz) as f64,
            (m[2][0] * dx + m[2][1] * dy + m[2][2] * dz) as f64,
        ]
    }
}

impl std::ops::Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, rhs: Mat4) -> Mat4 {
        Mat4::mul(&self, &rhs)
    }
}

/// Shortest-path slerp between two xyzw quats, normalized inputs assumed.
fn lerp_quat(a: [f64; 4], b: [f64; 4], u: f64) -> [f64; 4] {
    let mut dot: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    let b = if dot < 0.0 {
        dot = -dot;
        [-b[0], -b[1], -b[2], -b[3]]
    } else {
        b
    };
    let (wa, wb) = if dot > 0.9995 {
        // Near-identical rotations: nlerp is indistinguishable and stable.
        (1.0 - u, u)
    } else {
        let theta = dot.clamp(-1.0, 1.0).acos();
        let sin_theta = theta.sin();
        // True slerp coefficients — `1 - sin(uθ)/sinθ` is NOT the a-side
        // weight; both sides carry their own sine ratio.
        (
            ((1.0 - u) * theta).sin() / sin_theta,
            (u * theta).sin() / sin_theta,
        )
    };
    let out: [f64; 4] = a
        .iter()
        .zip(&b)
        .map(|(x, y)| x * wa + y * wb)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let len = out.iter().map(|v| v * v).sum::<f64>().sqrt();
    if len > 1e-9 {
        [out[0] / len, out[1] / len, out[2] / len, out[3] / len]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

// ─── baking ─────────────────────────────────────────────────────────────────

struct SkinData {
    joints: Vec<usize>,
    inverse_bind: Vec<Mat4>,
}

fn j_index(joints: &[usize], j: usize) -> usize {
    joints.iter().position(|&x| x == j).unwrap_or(0)
}

/// Compose every node's world matrix from the sampled locals, walked from the
/// scene roots (scene 0; falls back to orphan nodes).
fn world_matrices(
    root: &Value,
    nodes: &[NodeData],
    sampled: &[NodeLocal],
) -> Result<Vec<Mat4>, String> {
    let raw = root
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or("glb has no nodes")?;
    let mut world = vec![Mat4::IDENTITY; sampled.len()];
    let mut visited = vec![false; sampled.len()];

    let local = |i: usize| -> Mat4 {
        let s = &sampled[i];
        match s.matrix {
            Some(a) => Mat4::from_column_major(&a.iter().map(|v| *v as f32).collect::<Vec<_>>()),
            None => Mat4::from_trs(s.translation, s.rotation, s.scale),
        }
    };

    fn walk(
        i: usize,
        parent: &Mat4,
        raw: &[Value],
        nodes: &[NodeData],
        world: &mut [Mat4],
        visited: &mut [bool],
        local: &dyn Fn(usize) -> Mat4,
    ) {
        if i >= nodes.len() || visited[i] {
            return;
        }
        visited[i] = true;
        let w = *parent * local(i);
        world[i] = w;
        if let Some(children) = raw[i].get("children").and_then(Value::as_array) {
            for c in children {
                if let Some(ci) = c.as_u64() {
                    walk(ci as usize, &w, raw, nodes, world, visited, local);
                }
            }
        }
    }

    let roots: Vec<usize> = root
        .get("scenes")
        .and_then(Value::as_array)
        .and_then(|s| s.first())
        .and_then(|s| s.get("nodes"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_u64().map(|i| i as usize)).collect())
        .unwrap_or_default();
    if roots.is_empty() {
        for i in 0..sampled.len() {
            walk(i, &Mat4::IDENTITY, raw, nodes, &mut world, &mut visited, &local);
        }
    } else {
        for r in roots {
            walk(r, &Mat4::IDENTITY, raw, nodes, &mut world, &mut visited, &local);
        }
    }
    Ok(world)
}

struct OutPrim {
    positions: Vec<[f64; 3]>,
    normals: Vec<[f64; 3]>,
    indices: Vec<u32>,
    material: usize,
}

#[allow(clippy::too_many_arguments)]
fn bake_primitive(
    root: &Value,
    bin: &[u8],
    mesh: &Value,
    node_world: &Mat4,
    skin: Option<(&SkinData, &[Mat4])>,
    weights: &[f64],
    morph_count: &mut usize,
) -> Result<Vec<OutPrim>, String> {
    let prims = mesh
        .get("primitives")
        .and_then(Value::as_array)
        .ok_or("mesh has no primitives")?;
    let mut out = Vec::with_capacity(prims.len());
    for prim in prims {
        let attrs = prim.get("attributes").ok_or("primitive has no attributes")?;
        let Some(pos_idx) = attrs.get("POSITION").and_then(Value::as_u64) else {
            continue;
        };
        let positions = read_accessor_vec3s(root, bin, pos_idx as usize)?;
        if positions.is_empty() {
            continue;
        }
        let normals = attrs
            .get("NORMAL")
            .and_then(Value::as_u64)
            .map(|i| read_accessor_vec3s(root, bin, i as usize))
            .transpose()?
            .unwrap_or_default();

        // Morph target deltas (mesh space): the weights ride the node's
        // sampled `weights` channel; undeclared weights stay 0.
        let targets = prim.get("targets").and_then(Value::as_array).cloned().unwrap_or_default();
        *morph_count = (*morph_count).max(targets.len());
        let mut used_weights: Vec<f64> = Vec::with_capacity(targets.len());
        for k in 0..targets.len() {
            used_weights.push(weights.get(k).copied().unwrap_or(0.0));
        }
        let morph_active = used_weights.iter().any(|w| *w > 1e-6);
        let mut pos_deltas: Vec<Vec<[f64; 3]>> = Vec::new();
        let mut nrm_deltas: Vec<Vec<[f64; 3]>> = Vec::new();
        if morph_active {
            for target in &targets {
                pos_deltas.push(
                    target
                        .get("POSITION")
                        .and_then(Value::as_u64)
                        .map(|i| read_accessor_vec3s(root, bin, i as usize))
                        .transpose()?
                        .unwrap_or_default(),
                );
                nrm_deltas.push(
                    target
                        .get("NORMAL")
                        .and_then(Value::as_u64)
                        .map(|i| read_accessor_vec3s(root, bin, i as usize))
                        .transpose()?
                        .unwrap_or_default(),
                );
            }
        }

        let indices = prim
            .get("indices")
            .and_then(Value::as_u64)
            .map(|i| read_indices(root, bin, i as usize))
            .transpose()?
            .unwrap_or_else(|| (0..positions.len() as u32).collect());

        let material = prim.get("material").and_then(Value::as_u64).unwrap_or(0) as usize;

        // Skinned path: JOINTS_0/WEIGHTS_0, up to the standard 4 influences.
        let joints_acc = attrs.get("JOINTS_0").and_then(Value::as_u64);
        let weights_acc = attrs.get("WEIGHTS_0").and_then(Value::as_u64);
        let skinned = match (skin, joints_acc, weights_acc) {
            (Some((skin_data, joint_mats)), Some(j), Some(w)) => {
                let joint_ids = read_accessor_rows(root, bin, j as usize)?;
                let joint_w = read_accessor_rows(root, bin, w as usize)?;
                Some((skin_data, joint_mats, joint_ids, joint_w))
            }
            _ => None,
        };

        let mut out_positions = Vec::with_capacity(positions.len());
        let mut out_normals = Vec::with_capacity(positions.len());
        for (vi, p) in positions.iter().enumerate() {
            let mut pm = *p;
            let mut nm = normals.get(vi).copied().unwrap_or([0.0, 1.0, 0.0]);
            if morph_active {
                for (k, w) in used_weights.iter().enumerate() {
                    if *w <= 1e-6 {
                        continue;
                    }
                    if let Some(d) = pos_deltas.get(k).and_then(|d| d.get(vi)) {
                        pm = [pm[0] + d[0] * w, pm[1] + d[1] * w, pm[2] + d[2] * w];
                    }
                    if let Some(d) = nrm_deltas.get(k).and_then(|d| d.get(vi)) {
                        nm = [nm[0] + d[0] * w, nm[1] + d[1] * w, nm[2] + d[2] * w];
                    }
                }
            }

            let (pp, nn) = if let Some((skin_data, joint_mats, joint_ids, joint_w)) = &skinned {
                let mut sum = [0.0_f64; 3];
                let mut nsum = [0.0_f64; 3];
                let mut total = 0.0_f64;
                for k in 0..4 {
                    let w = joint_w.get(vi * 4 + k).copied().unwrap_or(0.0);
                    if w <= 1e-6 {
                        continue;
                    }
                    let j = joint_ids.get(vi * 4 + k).copied().unwrap_or(0.0) as usize;
                    if j >= skin_data.joints.len() {
                        continue;
                    }
                    let mat = &joint_mats[j];
                    let sp = mat.point(pm);
                    sum = [sum[0] + sp[0] * w, sum[1] + sp[1] * w, sum[2] + sp[2] * w];
                    let sn = mat.dir(nm);
                    nsum = [nsum[0] + sn[0] * w, nsum[1] + sn[1] * w, nsum[2] + sn[2] * w];
                    total += w;
                }
                if total > 1e-6 {
                    (
                        [sum[0] / total, sum[1] / total, sum[2] / total],
                        [nsum[0] / total, nsum[1] / total, nsum[2] / total],
                    )
                } else {
                    // Degenerate weights: fall back to the node transform
                    // rather than dropping the vertex at the origin.
                    (node_world.point(pm), node_world.dir(nm))
                }
            } else {
                (node_world.point(pm), node_world.dir(nm))
            };
            let len = (nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).sqrt();
            let nn = if len > 1e-9 { [nn[0] / len, nn[1] / len, nn[2] / len] } else { [0.0, 1.0, 0.0] };
            out_positions.push(pp);
            out_normals.push(nn);
        }

        out.push(OutPrim {
            positions: out_positions,
            normals: out_normals,
            indices,
            material,
        });
    }
    Ok(out)
}

fn read_indices(root: &Value, bin: &[u8], idx: usize) -> Result<Vec<u32>, String> {
    let (bytes, stride, comp, _, rows, _) = accessor_span(root, bin, idx)?;
    let comp_bytes = component_bytes(comp)?;
    let row = stride.max(comp_bytes);
    let mut out = Vec::with_capacity(rows);
    for r in 0..rows {
        let o = r * row;
        if o + comp_bytes > bytes.len() {
            break;
        }
        out.push(component_f64(&bytes, o, comp, false)? as u32);
    }
    Ok(out)
}

// ─── glb writing ────────────────────────────────────────────────────────────

/// Emit a minimal glb: one root node, one mesh (all baked primitives), the
/// source materials' scalar factors, u32 indices, f32 LE accessors in one
/// buffer. World-space baked → the node's transform is identity.
fn write_glb(root: &Value, prims: &[OutPrim]) -> Result<Vec<u8>, String> {
    let mut bin: Vec<u8> = Vec::new();
    let mut accessors: Vec<Value> = Vec::new();
    let mut views: Vec<Value> = Vec::new();
    let mut mesh_prims: Vec<Value> = Vec::with_capacity(prims.len());

    // Materials: copy the scalar factors the renderer reads. Textures are
    // dropped (the rigged inputs this lane bakes are procedural exports);
    // the list is never empty, because a primitive's `material` must resolve.
    let mut materials: Vec<Value> = root
        .get("materials")
        .and_then(Value::as_array)
        .map(|src| {
            src.iter()
                .map(|m| {
                    let mut out = json!({ "name": m.get("name").and_then(Value::as_str).unwrap_or("material") });
                    if let Some(pbr) = m.get("pbrMetallicRoughness") {
                        out["pbrMetallicRoughness"] = json!({
                            "baseColorFactor": pbr.get("baseColorFactor").cloned().unwrap_or(json!([1.0, 1.0, 1.0, 1.0])),
                            "metallicFactor": pbr.get("metallicFactor").cloned().unwrap_or(json!(1.0)),
                            "roughnessFactor": pbr.get("roughnessFactor").cloned().unwrap_or(json!(1.0)),
                        });
                    } else {
                        out["pbrMetallicRoughness"] =
                            json!({ "baseColorFactor": [0.75, 0.75, 0.75, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.7 });
                    }
                    if let Some(e) = m.get("emissiveFactor") {
                        out["emissiveFactor"] = e.clone();
                    }
                    if let Some(ds) = m.get("doubleSided") {
                        out["doubleSided"] = ds.clone();
                    }
                    out
                })
                .collect()
        })
        .unwrap_or_default();
    if materials.is_empty() {
        materials.push(json!({ "pbrMetallicRoughness": { "baseColorFactor": [0.75, 0.75, 0.75, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.7 } }));
    }

    let material_count = materials.len();
    for prim in prims {
        let v = prim.positions.len();
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut pos_bytes = Vec::with_capacity(v * 12);
        for p in &prim.positions {
            for c in 0..3 {
                min[c] = min[c].min(p[c] as f32);
                max[c] = max[c].max(p[c] as f32);
            }
            pos_bytes.extend_from_slice(&(p[0] as f32).to_le_bytes());
            pos_bytes.extend_from_slice(&(p[1] as f32).to_le_bytes());
            pos_bytes.extend_from_slice(&(p[2] as f32).to_le_bytes());
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let pos_view = views.len();
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": pos_bytes.len() }));
        bin.extend_from_slice(&pos_bytes);

        let mut nrm_bytes = Vec::with_capacity(v * 12);
        for n in &prim.normals {
            nrm_bytes.extend_from_slice(&(n[0] as f32).to_le_bytes());
            nrm_bytes.extend_from_slice(&(n[1] as f32).to_le_bytes());
            nrm_bytes.extend_from_slice(&(n[2] as f32).to_le_bytes());
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let nrm_view = views.len();
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": nrm_bytes.len() }));
        bin.extend_from_slice(&nrm_bytes);

        let mut idx_bytes = Vec::with_capacity(prim.indices.len() * 4);
        for i in &prim.indices {
            idx_bytes.extend_from_slice(&i.to_le_bytes());
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let idx_view = views.len();
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": idx_bytes.len() }));
        bin.extend_from_slice(&idx_bytes);

        let pos_acc = accessors.len();
        accessors.push(json!({ "bufferView": pos_view, "componentType": 5126, "count": v, "type": "VEC3", "min": min, "max": max }));
        let nrm_acc = accessors.len();
        accessors.push(json!({ "bufferView": nrm_view, "componentType": 5126, "count": v, "type": "VEC3" }));
        let idx_acc = accessors.len();
        accessors.push(json!({ "bufferView": idx_view, "componentType": 5125, "count": prim.indices.len(), "type": "SCALAR" }));

        mesh_prims.push(json!({
            "attributes": { "POSITION": pos_acc, "NORMAL": nrm_acc },
            "indices": idx_acc,
            "material": prim.material.min(material_count - 1),
        }));
    }

    let doc = json!({
        "asset": { "version": "2.0", "generator": "kawai glb_pose" },
        "scene": 0,
        "scenes": [ { "nodes": [0] } ],
        "nodes": [ { "mesh": 0, "name": "posed" } ],
        "meshes": [ { "name": "posed", "primitives": mesh_prims } ],
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [ { "byteLength": bin.len() } ],
    });
    let mut json_bytes =
        serde_json::to_vec(&doc).map_err(|e| format!("posed glb JSON failed: {e}"))?;
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let mut out = Vec::with_capacity(12 + json_bytes.len() + bin.len() + 16);
    let total = (12 + 8 + json_bytes.len() + 8 + bin.len()) as u32;
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
    out.extend_from_slice(&bin);
    Ok(out)
}

// ─── tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A tiny binary-buffer builder: appends data, returns accessor indices.
    #[derive(Default)]
    struct Bin {
        bytes: Vec<u8>,
        views: Vec<Value>,
        accessors: Vec<Value>,
    }

    impl Bin {
        fn push_data(&mut self, data: &[u8]) -> usize {
            while self.bytes.len() % 4 != 0 {
                self.bytes.push(0);
            }
            let view = self.views.len();
            self.views.push(json!({
                "buffer": 0,
                "byteOffset": self.bytes.len(),
                "byteLength": data.len(),
            }));
            self.bytes.extend_from_slice(data);
            view
        }

        /// One f32 accessor (`comps` components per element).
        fn f32_acc(&mut self, data: &[f32], comps: usize) -> usize {
            let mut le = Vec::with_capacity(data.len() * 4);
            for v in data {
                le.extend_from_slice(&(*v as f32).to_le_bytes());
            }
            let view = self.push_data(&le);
            let acc = self.accessors.len();
            let ctype = match comps {
                1 => "SCALAR",
                3 => "VEC3",
                4 => "VEC4",
                16 => "MAT4",
                _ => panic!("untested component count {comps}"),
            };
            self.accessors.push(json!({
                "bufferView": view, "componentType": 5126,
                "count": data.len() / comps, "type": ctype,
            }));
            acc
        }

        /// A VEC4 u16 JOINTS_0 accessor (non-normalized).
        fn joints_acc(&mut self, data: &[u16]) -> usize {
            let mut le = Vec::with_capacity(data.len() * 2);
            for v in data {
                le.extend_from_slice(&v.to_le_bytes());
            }
            let view = self.push_data(&le);
            let acc = self.accessors.len();
            self.accessors.push(json!({
                "bufferView": view, "componentType": 5123,
                "count": data.len() / 4, "type": "VEC4",
            }));
            acc
        }

        fn indices_acc(&mut self, data: &[u32]) -> usize {
            let mut le = Vec::with_capacity(data.len() * 4);
            for v in data {
                le.extend_from_slice(&v.to_le_bytes());
            }
            let view = self.push_data(&le);
            let acc = self.accessors.len();
            self.accessors.push(json!({
                "bufferView": view, "componentType": 5125,
                "count": data.len(), "type": "SCALAR",
            }));
            acc
        }

        fn finish(self, mut doc: Value) -> Vec<u8> {
            doc["bufferViews"] = json!(self.views);
            doc["accessors"] = json!(self.accessors);
            doc["buffers"] = json!([{ "byteLength": self.bytes.len() }]);
            let mut json_bytes =
                serde_json::to_vec(&doc).expect("fixture json serializes");
            while json_bytes.len() % 4 != 0 {
                json_bytes.push(b' ');
            }
            let mut bin = self.bytes;
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            let total = (12 + 8 + json_bytes.len() + 8 + bin.len()) as u32;
            let mut out = Vec::with_capacity(total as usize);
            out.extend_from_slice(b"glTF");
            out.extend_from_slice(&2_u32.to_le_bytes());
            out.extend_from_slice(&total.to_le_bytes());
            out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
            out.extend_from_slice(&json_bytes);
            out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            out.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
            out.extend_from_slice(&bin);
            out
        }
    }

    /// Read the POSITION accessor of the posed output's first primitive.
    fn posed_positions(bake: &PoseBake) -> Vec<[f64; 3]> {
        let (doc, bin) = parse_glb(&bake.glb).expect("posed glb parses");
        let pos = doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
            .as_u64()
            .expect("posed primitive carries POSITION");
        read_accessor_vec3s(&doc, &bin, pos as usize).expect("posed positions read")
    }

    /// Two joints on a chain (root → joint0 → joint1), a 3-vertex triangle:
    /// v0 rides skin slot 1 (= node `joint1`, the animated one), v1/v2 ride
    /// slot 0 (= node `joint0`, never animated). JOINTS_0 values index the
    /// skin's `joints` array, not the node list. The rotation is 90° about Z
    /// between t=0 and t=2 (LINEAR); inverse bind matrices are identity, so
    /// the math stays in world coordinates: v0 = (1,0,0) at rest and
    /// (0,1,0) once the rotation reaches 90°.
    fn skinned_fixture() -> Vec<u8> {
        let mut bin = Bin::default();
        let pos = bin.f32_acc(&[1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.0], 3);
        let nrm = bin.f32_acc(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0], 3);
        let idx = bin.indices_acc(&[0, 1, 2]);
        let joints = bin.joints_acc(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let weights = bin.f32_acc(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 4);
        let times = bin.f32_acc(&[0.0, 2.0], 1);
        let rots = bin.f32_acc(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.707_106_8, 0.707_106_8], 4);
        let identity = [1.0_f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let mut ibm_data = vec![0.0_f32; 32];
        ibm_data[..16].copy_from_slice(&identity);
        ibm_data[16..].copy_from_slice(&identity);
        let ibm = bin.f32_acc(&ibm_data, 16);

        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [ { "nodes": [0] } ],
            "nodes": [
                { "name": "root", "children": [1, 3] },
                { "name": "joint0", "children": [2] },
                { "name": "joint1" },
                { "name": "mesh", "mesh": 0, "skin": 0 },
            ],
            "skins": [ { "joints": [1, 2], "inverseBindMatrices": ibm } ],
            "meshes": [ {
                "name": "tri",
                "primitives": [ {
                    "attributes": {
                        "POSITION": pos, "NORMAL": nrm,
                        "JOINTS_0": joints, "WEIGHTS_0": weights,
                    },
                    "indices": idx,
                    "material": 0,
                } ],
            } ],
            "animations": [ {
                "name": "rot",
                "samplers": [ { "input": times, "output": rots, "interpolation": "LINEAR" } ],
                "channels": [ {
                    "sampler": 0,
                    "target": { "node": 2, "path": "rotation" },
                } ],
            } ],
            "materials": [ {
                "pbrMetallicRoughness": { "baseColorFactor": [0.2, 0.4, 0.6, 1.0], "metallicFactor": 0.1, "roughnessFactor": 0.8 },
            } ],
        });
        let bytes = bin.finish(doc);
        bytes
    }

    #[test]
    fn skinning_rotates_the_bound_vertex_and_leaves_the_rest() {
        let bytes = skinned_fixture();

        // Bind pose (t=0): every vertex where it started.
        let baked = bake(&bytes, 0.0, Some("rot")).expect("bind-pose bake").expect("has a clip");
        let p = posed_positions(&baked);
        assert_eq!(baked.joints, 2);
        assert_eq!(baked.clip.as_deref(), Some("rot"));
        assert_eq!(baked.seconds, 0.0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-4;
        assert!(close(p[0][0], 1.0) && close(p[0][1], 0.0), "v0 at rest, got {:?}", p[0]);

        // t=2: the 90° rotation carries v0=(1,0,0) to (0,1,0); the joint0
        // vertices stay put (their weights never touch the animated joint).
        let baked = bake(&bytes, 2.0, None).expect("end-pose bake").expect("has a clip");
        assert_eq!(baked.seconds, 2.0, "at clamped into the clip");
        let p = posed_positions(&baked);
        assert!(close(p[0][0], 0.0) && close(p[0][1], 1.0), "v0 rotated 90°, got {:?}", p[0]);
        assert!(close(p[1][0], 2.0) && close(p[1][1], 0.0), "v1 static, got {:?}", p[1]);
        assert!(close(p[2][1], 3.0), "v2 static, got {:?}", p[2]);

        // t=1: halfway (45°). x = cos45, y = sin45.
        let baked = bake(&bytes, 1.0, None).expect("mid-pose bake").expect("has a clip");
        let p = posed_positions(&baked);
        let (c, s) = (std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
        assert!(close(p[0][0], c) && close(p[0][1], s), "v0 at 45°, got {:?}", p[0]);

        // Past the clip: clamped to the last key, not extrapolated.
        let baked = bake(&bytes, 99.0, None).expect("past-end bake").expect("has a clip");
        assert_eq!(baked.seconds, 2.0);
    }

    #[test]
    fn unknown_clip_names_are_rejected_with_the_available_list() {
        let bytes = skinned_fixture();
        let err = bake(&bytes, 0.0, Some("nope")).expect_err("unknown clip");
        assert!(err.contains("nope") && err.contains("rot"), "{err}");
    }

    /// A static node translated (5,0,0) carrying a morph-target mesh: the
    /// `weights` channel raises the single target from 0 to 1 between t=0
    /// and t=1. The morph delta applies in mesh space, then the node
    /// transform — so the vertex ends at (5, 0, 1+1).
    #[test]
    fn morph_weights_apply_in_mesh_space_before_the_node_transform() {
        let mut bin = Bin::default();
        let pos = bin.f32_acc(&[0.0, 0.0, 1.0], 3);
        let delta = bin.f32_acc(&[0.0, 0.0, 1.0], 3);
        let times = bin.f32_acc(&[0.0, 1.0], 1);
        let weights = bin.f32_acc(&[0.0, 1.0], 1);
        let idx = bin.indices_acc(&[0, 0, 0]);
        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [ { "nodes": [0] } ],
            "nodes": [ { "name": "plate", "translation": [5.0, 0.0, 0.0], "mesh": 0 } ],
            "meshes": [ {
                "name": "plate",
                "primitives": [ {
                    "attributes": { "POSITION": pos },
                    "indices": idx,
                    "targets": [ { "POSITION": delta } ],
                } ],
            } ],
            "animations": [ {
                "name": "open",
                "samplers": [ { "input": times, "output": weights, "interpolation": "LINEAR" } ],
                "channels": [ { "sampler": 0, "target": { "node": 0, "path": "weights" } } ],
            } ],
        });
        let bytes = bin.finish(doc);

        let baked = bake(&bytes, 0.0, None).expect("morph at rest").expect("has a clip");
        let p = posed_positions(&baked);
        assert_eq!(baked.morph_targets, 1);
        assert!((p[0][2] - 1.0).abs() < 1e-4, "rest weight, z unchanged: {:?}", p[0]);

        let baked = bake(&bytes, 1.0, None).expect("morph at full").expect("has a clip");
        let p = posed_positions(&baked);
        assert!((p[0][0] - 5.0).abs() < 1e-4, "node translation baked: {:?}", p[0]);
        assert!((p[0][2] - 2.0).abs() < 1e-4, "morph delta applied: {:?}", p[0]);
    }

    /// STEP holds the previous key until the next one fires. (CUBICSPLINE is
    /// pinned separately — zero tangents reduce to linear.)
    #[test]
    fn step_holds_the_previous_key_until_the_next() {
        let mut bin = Bin::default();
        let pos = bin.f32_acc(&[1.0, 1.0, 0.0], 3);
        let idx = bin.indices_acc(&[0, 0, 0]);
        // STEP: translation (0,0,0) until t=1, then (4,0,0).
        let step_times = bin.f32_acc(&[0.0, 1.0], 1);
        let step_vals = bin.f32_acc(&[0.0, 0.0, 0.0, 4.0, 0.0, 0.0], 3);
        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [ { "nodes": [0] } ],
            "nodes": [ { "name": "cube", "mesh": 0 } ],
            "meshes": [ {
                "name": "cube",
                "primitives": [ { "attributes": { "POSITION": pos }, "indices": idx } ],
            } ],
            "animations": [ {
                "name": "hop",
                "samplers": [ { "input": step_times, "output": step_vals, "interpolation": "STEP" } ],
                "channels": [ { "sampler": 0, "target": { "node": 0, "path": "translation" } } ],
            } ],
        });
        let bytes = bin.finish(doc);

        let baked = bake(&bytes, 0.5, Some("hop")).expect("mid bake").expect("has a clip");
        let p = posed_positions(&baked);
        assert!((p[0][0] - 1.0).abs() < 1e-4, "step holds key 0, got {:?}", p[0]);

        let baked = bake(&bytes, 1.0, Some("hop")).expect("flipped bake").expect("has a clip");
        let p = posed_positions(&baked);
        assert!((p[0][0] - 5.0).abs() < 1e-4, "step advanced at its key, got {:?}", p[0]);
    }

    /// CUBICSPLINE with zero tangents on a VEC3 value path: half-way is the
    /// linear midpoint (hermite ≡ lerp when tangents vanish).
    #[test]
    fn cubicspline_zero_tangents_reduce_to_linear() {
        let mut bin = Bin::default();
        let pos = bin.f32_acc(&[1.0, 1.0, 0.0], 3);
        let idx = bin.indices_acc(&[0, 0, 0]);
        let times = bin.f32_acc(&[0.0, 2.0], 1);
        let vals = bin.f32_acc(&[
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0,
        ], 3);
        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [ { "nodes": [0] } ],
            "nodes": [ { "name": "cube", "mesh": 0 } ],
            "meshes": [ {
                "name": "cube",
                "primitives": [ { "attributes": { "POSITION": pos }, "indices": idx } ],
            } ],
            "animations": [ {
                "name": "lift",
                "samplers": [ { "input": times, "output": vals, "interpolation": "CUBICSPLINE" } ],
                "channels": [ { "sampler": 0, "target": { "node": 0, "path": "translation" } } ],
            } ],
        });
        let bytes = bin.finish(doc);

        let baked = bake(&bytes, 1.0, Some("lift")).expect("mid bake").expect("has a clip");
        let p = posed_positions(&baked);
        assert!((p[0][2] - 2.0).abs() < 1e-4, "hermite midpoint, got {:?}", p[0]);
    }

    /// A static glb — no skin, no animation — has nothing to pose.
    #[test]
    fn a_static_glb_is_reported_as_not_poseable() {
        let mut bin = Bin::default();
        let pos = bin.f32_acc(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], 3);
        let idx = bin.indices_acc(&[0, 1, 2]);
        let doc = json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [ { "nodes": [0] } ],
            "nodes": [ { "name": "solid", "mesh": 0 } ],
            "meshes": [ {
                "name": "solid",
                "primitives": [ { "attributes": { "POSITION": pos }, "indices": idx } ],
            } ],
        });
        let bytes = bin.finish(doc);
        let baked = bake(&bytes, 1.0, None).expect("static glb is not an error");
        assert!(baked.is_none(), "no skin and no animation → None");
    }

    /// The emitted glb carries the copied material factors — the renderer's
    /// spec defaults would otherwise turn everything metallic.
    #[test]
    fn the_posed_glb_keeps_the_material_factors() {
        let bytes = skinned_fixture();
        let baked = bake(&bytes, 0.0, None).expect("bake").expect("has a clip");
        let (doc, _) = parse_glb(&baked.glb).expect("posed glb parses");
        let pbr = &doc["materials"][0]["pbrMetallicRoughness"];
        assert_eq!(pbr["baseColorFactor"], json!([0.2, 0.4, 0.6, 1.0]));
        assert_eq!(pbr["metallicFactor"], json!(0.1));
        assert_eq!(pbr["roughnessFactor"], json!(0.8));
        assert_eq!(doc["nodes"][0]["translation"], json!(null), "world-space bake: identity node");
    }

    /// Corrupt input surfaces as an Err, never a panic.
    #[test]
    fn truncated_and_foreign_bytes_error() {
        assert!(bake(b"not a glb at all", 0.0, None).is_err());
        let bytes = skinned_fixture();
        assert!(bake(&bytes[..20], 0.0, None).is_err(), "truncated chunk table");
    }
}
