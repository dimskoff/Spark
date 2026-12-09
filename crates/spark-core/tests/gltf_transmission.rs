//! glTF glass (KHR_materials_transmission / ior / volume) imports as a transmissive material.

use spark_core::Assets;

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
