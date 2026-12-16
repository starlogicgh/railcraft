//! Writing the model for other programs.
//!
//! - glTF 2.0 binary (`.glb`): metres, Y up, as the format requires. Opens
//!   in Blender, most viewers and many CAD programs.
//! - Wavefront OBJ (`.obj` + `.mtl`): millimetres, Y up (the usual OBJ
//!   convention). Opens in nearly every 3D and CAD program.
//!
//! Every object keeps its name ("M1 Joist 2", "Piece 12 24188 rails") and a
//! material per colour.

use crate::Scene;
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelFormat {
    /// glTF 2.0 binary.
    Glb,
    /// Wavefront OBJ with an MTL material file next to it.
    Obj,
}

impl ModelFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Glb => "glb",
            Self::Obj => "obj",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "glb" => Some(Self::Glb),
            "obj" => Some(Self::Obj),
            _ => None,
        }
    }
}

/// Z-up millimetres to Y-up, scaled.
fn y_up(p: [f32; 3], scale: f32) -> [f32; 3] {
    [p[0] * scale, p[2] * scale, -p[1] * scale]
}

fn material_key(color: [u8; 3], metallic: bool) -> String {
    format!(
        "{}{:02x}{:02x}{:02x}",
        if metallic { "metal_" } else { "mat_" },
        color[0],
        color[1],
        color[2]
    )
}

fn linear(c: u8) -> f64 {
    let c = c as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The scene as a glTF 2.0 binary file.
pub fn to_glb(scene: &Scene) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut materials: BTreeMap<String, usize> = BTreeMap::new();
    let mut material_list = Vec::new();
    let (mut nodes, mut meshes, mut accessors, mut views) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());

    for o in scene.objects.iter().filter(|o| !o.mesh.is_empty()) {
        let key = material_key(o.color, o.metallic);
        let material = *materials.entry(key.clone()).or_insert_with(|| {
            material_list.push(json!({
                "name": key,
                "pbrMetallicRoughness": {
                    "baseColorFactor": [linear(o.color[0]), linear(o.color[1]), linear(o.color[2]), 1.0],
                    "metallicFactor": if o.metallic { 0.8 } else { 0.0 },
                    "roughnessFactor": if o.metallic { 0.35 } else { 0.85 },
                },
            }));
            material_list.len() - 1
        });

        let positions: Vec<[f32; 3]> = o.mesh.positions.iter().map(|&p| y_up(p, 0.001)).collect();
        let normals: Vec<[f32; 3]> = o.mesh.normals.iter().map(|&n| y_up(n, 1.0)).collect();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let count = positions.len();
        let mut add_view = |data: &[[f32; 3]]| {
            let offset = bin.len();
            for v in data {
                for x in v {
                    bin.extend_from_slice(&x.to_le_bytes());
                }
            }
            views.push(
                json!({"buffer": 0, "byteOffset": offset, "byteLength": data.len() * 12, "target": 34962}),
            );
            views.len() - 1
        };
        let pv = add_view(&positions);
        let nv = add_view(&normals);
        accessors.push(json!({"bufferView": pv, "componentType": 5126, "count": count, "type": "VEC3", "min": lo, "max": hi}));
        accessors.push(json!({"bufferView": nv, "componentType": 5126, "count": count, "type": "VEC3"}));
        meshes.push(json!({
            "name": o.name,
            "primitives": [{
                "attributes": {"POSITION": accessors.len() - 2, "NORMAL": accessors.len() - 1},
                "material": material,
            }],
        }));
        nodes.push(json!({"name": o.name, "mesh": meshes.len() - 1}));
    }

    let node_ids: Vec<usize> = (0..nodes.len()).collect();
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "RailCraft"},
        "scene": 0,
        "scenes": [{"name": "Layout", "nodes": node_ids}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": material_list,
        "accessors": accessors,
        "bufferViews": views,
    });
    if !bin.is_empty() {
        doc["buffers"] = json!([{"byteLength": bin.len()}]);
    }
    let mut json = serde_json::to_vec(&doc).expect("valid JSON");
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }

    let total = 12 + 8 + json.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    if !bin.is_empty() {
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
    }
    out
}

/// The scene as OBJ text and its MTL material file; the OBJ refers to the
/// MTL by `mtl_name`.
pub fn to_obj(scene: &Scene, mtl_name: &str) -> (String, String) {
    use std::fmt::Write;
    let mut obj = format!("# RailCraft layout model, millimetres, Y up\nmtllib {mtl_name}\n");
    let mut mtl = String::from("# RailCraft materials\n");
    let mut written: Vec<String> = Vec::new();
    let mut base = 1usize;
    for o in scene.objects.iter().filter(|o| !o.mesh.is_empty()) {
        let key = material_key(o.color, o.metallic);
        if !written.contains(&key) {
            let [r, g, b] = o.color.map(|c| c as f64 / 255.0);
            let _ = writeln!(mtl, "\nnewmtl {key}\nKd {r:.4} {g:.4} {b:.4}\nKa 0 0 0\nd 1");
            if o.metallic {
                let _ = writeln!(mtl, "Ks 0.8 0.8 0.8\nNs 200");
            }
            written.push(key.clone());
        }
        let name: String = o
            .name
            .chars()
            .map(|c| if c.is_whitespace() { '_' } else { c })
            .collect();
        let _ = writeln!(obj, "o {name}\nusemtl {key}");
        for p in &o.mesh.positions {
            let [x, y, z] = y_up(*p, 1.0);
            let _ = writeln!(obj, "v {x:.3} {y:.3} {z:.3}");
        }
        for n in &o.mesh.normals {
            let [x, y, z] = y_up(*n, 1.0);
            let _ = writeln!(obj, "vn {x:.4} {y:.4} {z:.4}");
        }
        for t in 0..o.mesh.triangle_count() {
            let i = base + t * 3;
            let _ = writeln!(obj, "f {i}//{i} {}//{} {}//{}", i + 1, i + 1, i + 2, i + 2);
        }
        base += o.mesh.positions.len();
    }
    (obj, mtl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{look, sample};
    use crate::{ModelInput, build};

    fn scene() -> Scene {
        let (layout, report, bench) = sample();
        build(
            &ModelInput {
                layout: &layout,
                heights: &report,
                benchwork: &bench,
                track: &look,
            },
            &[],
            true,
        )
    }

    #[test]
    fn glb_is_well_formed() {
        let scene = scene();
        let glb = to_glb(&scene);
        assert_eq!(&glb[0..4], b"glTF");
        assert_eq!(
            u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize,
            glb.len()
        );
        let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        assert_eq!(&glb[16..20], b"JSON");
        let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();
        assert_eq!(doc["nodes"].as_array().unwrap().len(), scene.objects.len());
        let bin_len = u32::from_le_bytes(glb[20 + json_len..24 + json_len].try_into().unwrap()) as usize;
        assert_eq!(
            doc["buffers"][0]["byteLength"].as_u64().unwrap() as usize,
            bin_len
        );
        // Y up in metres: the rails are about 1.05 m above the floor.
        let top = doc["accessors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["max"][1].as_f64())
            .fold(0.0, f64::max);
        assert!((1.0..1.1).contains(&top), "{top}");
    }

    #[test]
    fn obj_counts_match() {
        let scene = scene();
        let (obj, mtl) = to_obj(&scene, "layout.mtl");
        let count = |p: &str| obj.lines().filter(|l| l.starts_with(p)).count();
        assert_eq!(count("v "), scene.triangle_count() * 3);
        assert_eq!(count("f "), scene.triangle_count());
        assert_eq!(count("o "), scene.objects.len());
        assert!(mtl.contains("newmtl metal_"));
    }
}
