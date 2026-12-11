//! glTF PBR extension imports: clearcoat, subsurface scattering (diffuse transmission + volume), and glass transmission.

use spark_core::Assets;

#[test]
fn a_clear_coated_gltf_material_imports_its_coat() {
    let dir = std::env::temp_dir().join(format!("spark-gltf-clearcoat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // One triangle: three f32 positions.
    let positions: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let bytes: Vec<u8> = positions.iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(dir.join("tri.bin"), &bytes).unwrap();
    let gltf = r#"{
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_materials_clearcoat"],
        "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 0 }] }],
        "materials": [{
            "pbrMetallicRoughness": { "baseColorFactor": [0.6, 0.05, 0.05, 1.0], "roughnessFactor": 0.5 },
            "extensions": { "KHR_materials_clearcoat": { "clearcoatFactor": 0.8, "clearcoatRoughnessFactor": 0.1 } }
        }],
        "buffers": [{ "uri": "tri.bin", "byteLength": 36 }],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                        "min": [0, 0, 0], "max": [1, 1, 0] }]
    }"#;
    std::fs::write(dir.join("car.gltf"), gltf).unwrap();
    let mut assets = Assets::default();
    assets.root = dir.clone();
    let id = assets.load_model("car.gltf").unwrap();
    let material = assets.model(id).unwrap().meshes[0][0].material;
    assert!((material.clearcoat - 0.8).abs() < 1e-6, "{}", material.clearcoat);
    assert!((material.clearcoat_roughness - 0.1).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(&dir);
}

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

#[test]
fn a_gltf_glass_material_imports_transmission_ior_and_volume() {
    let dir = std::env::temp_dir().join(format!("spark-gltf-transmission-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // One triangle: three f32 positions.
    let positions: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let bytes: Vec<u8> = positions.iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(dir.join("tri.bin"), &bytes).unwrap();
    let gltf = r#"{
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_materials_transmission", "KHR_materials_ior", "KHR_materials_volume"],
        "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 0 }] }],
        "materials": [{
            "pbrMetallicRoughness": { "baseColorFactor": [1.0, 1.0, 1.0, 1.0], "roughnessFactor": 0.1 },
            "extensions": {
                "KHR_materials_transmission": { "transmissionFactor": 0.75 },
                "KHR_materials_ior": { "ior": 1.33 },
                "KHR_materials_volume": {
                    "thicknessFactor": 0.4, "attenuationDistance": 0.1, "attenuationColor": [0.2, 0.8, 0.2]
                }
            }
        }],
        "buffers": [{ "uri": "tri.bin", "byteLength": 36 }],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                        "min": [0, 0, 0], "max": [1, 1, 0] }]
    }"#;
    std::fs::write(dir.join("window.gltf"), gltf).unwrap();
    let mut assets = Assets::default();
    assets.root = dir.clone();
    let id = assets.load_model("window.gltf").unwrap();
    let material = assets.model(id).unwrap().meshes[0][0].material;
    assert!((material.transmission - 0.75).abs() < 1e-6, "{}", material.transmission);
    assert!((material.ior - 1.33).abs() < 1e-6, "{}", material.ior);
    assert!((material.thickness - 0.4).abs() < 1e-6, "{}", material.thickness);
    // glTF's attenuation color is what 0.1 m keeps; the material stores the color kept after 5 cm, so a tenth of it.
    let absorption = material.transmission_absorption();
    let kept = |channel: usize, metres: f32| (-absorption[channel] * metres).exp();
    assert!((kept(0, 0.1) - 0.2).abs() < 1e-4, "red keeps {}", kept(0, 0.1));
    assert!((kept(1, 0.1) - 0.8).abs() < 1e-4, "green keeps {}", kept(1, 0.1));
    let _ = std::fs::remove_dir_all(&dir);
}
