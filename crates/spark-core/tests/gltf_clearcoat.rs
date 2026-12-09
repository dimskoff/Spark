//! glTF materials with KHR_materials_clearcoat keep their clear coat on import.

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
