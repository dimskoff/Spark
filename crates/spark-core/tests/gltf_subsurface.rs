//! glTF translucent materials (KHR_materials_diffuse_transmission + KHR_materials_volume) import as subsurface
//! scattering: the transmission factor drives the amount, the volume the thickness and the mean free path.

use spark_core::Assets;

#[test]
fn a_translucent_gltf_material_imports_as_subsurface_scattering() {
    let dir = std::env::temp_dir().join(format!("spark-gltf-subsurface-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // One triangle: three f32 positions.
    let positions: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let bytes: Vec<u8> = positions.iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(dir.join("tri.bin"), &bytes).unwrap();
    let gltf = r#"{
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_materials_diffuse_transmission", "KHR_materials_volume"],
        "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 0 }] }],
        "materials": [{
            "pbrMetallicRoughness": { "baseColorFactor": [0.2, 0.5, 0.1, 1.0], "roughnessFactor": 0.6 },
            "extensions": {
                "KHR_materials_diffuse_transmission": {
                    "diffuseTransmissionFactor": 0.7,
                    "diffuseTransmissionColorFactor": [1.0, 0.0, 0.0]
                },
                "KHR_materials_volume": { "thicknessFactor": 0.02, "attenuationDistance": 0.3 }
            }
        }],
        "buffers": [{ "uri": "tri.bin", "byteLength": 36 }],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                        "min": [0, 0, 0], "max": [1, 1, 0] }]
    }"#;
    std::fs::write(dir.join("leaf.gltf"), gltf).unwrap();
    let mut assets = Assets::default();
    assets.root = dir.clone();
    let id = assets.load_model("leaf.gltf").unwrap();
    let material = assets.model(id).unwrap().meshes[0][0].material;
    assert!(material.pbr, "scattering is shaded on the PBR path");
    assert!((material.subsurface - 0.7).abs() < 1e-6, "{}", material.subsurface);
    let tint = material.subsurface_color;
    assert!((tint.r - 1.0).abs() < 1e-5 && tint.g == 0.0 && tint.b == 0.0, "red scatter tint: {tint:?}");
    assert!((material.subsurface_thickness - 0.02).abs() < 1e-6);
    assert!((material.subsurface_radius - 0.3).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_plain_gltf_material_stays_without_subsurface_scattering() {
    let dir = std::env::temp_dir().join(format!("spark-gltf-opaque-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let positions: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let bytes: Vec<u8> = positions.iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(dir.join("tri.bin"), &bytes).unwrap();
    let gltf = r#"{
        "asset": { "version": "2.0" },
        "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 0 }] }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorFactor": [0.8, 0.8, 0.8, 1.0] } }],
        "buffers": [{ "uri": "tri.bin", "byteLength": 36 }],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                        "min": [0, 0, 0], "max": [1, 1, 0] }]
    }"#;
    std::fs::write(dir.join("rock.gltf"), gltf).unwrap();
    let mut assets = Assets::default();
    assets.root = dir.clone();
    let id = assets.load_model("rock.gltf").unwrap();
    assert_eq!(assets.model(id).unwrap().meshes[0][0].material.subsurface, 0.0);
    let _ = std::fs::remove_dir_all(&dir);
}
