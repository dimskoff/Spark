//! The generated files in the repository must match what the registry produces.
//! Regenerate with `SPARK_BLESS=1 cargo test -p spark-api`.

use std::path::{Path, PathBuf};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn check(rel: &str, expected: String) {
    let path = root().join(rel);
    let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    let expected = expected.replace("\r\n", "\n");
    if have == expected {
        return;
    }
    if std::env::var_os("SPARK_BLESS").is_some() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, expected).unwrap();
        return;
    }
    panic!("{rel} is out of date with docs/spark.d.luau: run `SPARK_BLESS=1 cargo test -p spark-api` and commit the result");
}

#[test]
fn generated_files_are_current() {
    // The component regions of spark.d.luau come from the registry; everything else is derived from the result
    // (not from the compiled-in copy, which is stale during a bless run).
    let luau = spark_api::components::splice(spark_api::D_LUAU).expect("markers in docs/spark.d.luau");
    check("docs/spark.d.luau", luau.clone());
    let api = spark_api::parse(&luau).expect("generated spark.d.luau parses");
    check("docs/API_REFERENCE.md", spark_api::markdown(&api, VERSION));
    check("docs/SPARK_API.md", spark_api::guide_markdown(&api, VERSION));
    for (rel, text) in spark_api::generated_pages(&api, VERSION) {
        check(&rel, text);
    }
    check("docs/api.json", spark_api::api_json(&api));
    check("llms.txt", spark_api::llms_txt(VERSION));
}

/// A table alias keeps the comment of each key, and every registry default reaches `api.json` and the page. The
/// registry is the source of the `Default ...` sentence; the page is checked through the same generator that blessed it.
#[test]
fn default_and_unit_comments_survive_into_json_and_pages() {
    let api = spark_api::api();
    let json: serde_json::Value = serde_json::from_str(&spark_api::api_json(&api)).expect("api.json parses");
    let pages = spark_api::generated_pages(&api, VERSION);
    for table in spark_api::spec_table_names() {
        let alias = api.aliases.iter().find(|a| a.name == table).unwrap_or_else(|| panic!("`{table}` is not an alias"));
        let fields = alias.fields().unwrap_or_else(|| panic!("`{table}` is not a table alias"));
        let registry = spark_api::spec_fields(table).expect("a generated spec table");
        assert_eq!(fields.len(), registry.len(), "`{table}` has {} keys in the file and {} in the registry", fields.len(), registry.len());
        let owner = spark_api::page_of("type", table).unwrap_or_else(|| panic!("`{table}` is not on a page"));
        let page =
            &pages.iter().find(|(rel, _)| rel == &format!("docs/api/{owner}.md")).unwrap_or_else(|| panic!("no page for `{owner}`")).1;
        let json_alias = json["aliases"]
            .as_array()
            .expect("aliases")
            .iter()
            .find(|a| a["name"].as_str() == Some(table))
            .unwrap_or_else(|| panic!("api.json misses `{table}`"));
        for (field, reg) in fields.iter().zip(&registry) {
            assert_eq!(field.name, reg.name, "`{table}` key order");
            assert_eq!(field.ty, reg.ty, "`{table}.{}`", field.name);
            if let Some(default) = &reg.default {
                let sentence = format!("Default {default}.");
                assert!(field.doc.contains(&sentence), "`{table}.{}` lost `{sentence}`: {:?}", field.name, field.doc);
                let json_field = json_alias["fields"]
                    .as_array()
                    .expect("api.json alias fields")
                    .iter()
                    .find(|f| f["name"].as_str() == Some(field.name.as_str()))
                    .unwrap_or_else(|| panic!("api.json misses `{table}.{}`", field.name));
                assert!(
                    json_field["doc"].as_str().unwrap_or_default().contains(&sentence),
                    "api.json `{table}.{}` lost `{sentence}`",
                    field.name
                );
                assert!(page.contains(&sentence), "{owner} page lost `{sentence}` (`{table}.{}`)", field.name);
            }
            if let Some(unit) = &reg.unit {
                let sentence = format!("Unit: {unit}.");
                if field.doc.contains(&sentence) {
                    assert!(page.contains(&sentence), "{owner} page lost `{sentence}` (`{table}.{}`)", field.name);
                }
            }
        }
    }
    // A hand-written table alias (not in the registry) keeps its comments too: DOC-10 asks for ParticleSpec.
    let particles = api.aliases.iter().find(|a| a.name == "ParticleSpec").expect("ParticleSpec");
    for field in particles.fields().expect("a table alias") {
        assert!(
            field.doc.contains("Default") || field.doc.contains("Required"),
            "ParticleSpec.{} has no default or required note: {:?}",
            field.name,
            field.doc
        );
    }
}

/// DOC-20: every function, table, class, type and value of `spark.d.luau` is described on exactly one generated page,
/// and every item heading on a page names one of them.
#[test]
fn every_api_item_is_on_exactly_one_page() {
    let api = spark_api::api();
    let pages = spark_api::generated_pages(&api, VERSION);
    let mut seen: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    for (rel, text) in &pages {
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("### `") else { continue };
            let Some((name, kind)) = rest.split_once("` (") else { continue };
            let Some(kind) = kind.strip_suffix(')') else { continue };
            let kind = match kind {
                "function" => "fn",
                other => other,
            };
            if !matches!(kind, "fn" | "table" | "class" | "type" | "value") {
                continue;
            }
            seen.entry(format!("{kind}:{name}")).or_default().push(rel.clone());
        }
    }
    let mut expected: std::collections::BTreeSet<String> = api.functions.iter().map(|f| format!("fn:{}", f.name)).collect();
    expected.extend(api.namespaces.iter().map(|n| format!("table:{}", n.name)));
    expected.extend(api.classes.iter().map(|c| format!("class:{}", c.name)));
    expected.extend(api.aliases.iter().map(|a| format!("type:{}", a.name)));
    expected.extend(api.values.iter().map(|v| format!("value:{}", v.name)));
    for (key, owners) in &seen {
        assert_eq!(owners.len(), 1, "`{key}` is on {owners:?}");
        assert!(expected.contains(key), "`{key}` is on a page but not in docs/spark.d.luau");
    }
    let missing: Vec<&String> = expected.iter().filter(|key| !seen.contains_key(*key)).collect();
    assert!(missing.is_empty(), "no generated page describes: {missing:?}");
}

/// The spec types and class fields come from the registry: every spawn key is a documented field, and the registry's
/// Luau names are all declared on `Object` (or on the `light` handle).
#[test]
fn registry_fields_are_declared() {
    let api = spark_api::api();
    let object = api.class("Object").unwrap();
    let light = api.class("LightRef").unwrap();
    for c in spark_api::components_json().components.iter().chain(std::iter::once(&spark_api::components_json().node)) {
        for f in c.fields.iter().filter(|f| f.lua.is_some()) {
            let name = f.lua.as_deref().unwrap();
            let class = if c.lua_scope == "object" { object } else { light };
            assert!(class.fields.iter().any(|d| d.name == name), "{}.{} (Luau '{name}') is not declared", c.name, f.name);
        }
    }
}

/// The spec types in the generated file parse back to the same keys and Luau types the registry reports. The file is
/// also byte-identical to the generated block (`generated_files_are_current`), so units, ranges and defaults in its
/// doc comments come from the registry too.
#[test]
fn spec_tables_match_the_generated_file() {
    let api = spark_api::api();
    let names = spark_api::spec_table_names();
    assert_eq!(names, ["ColliderPart", "BodySpec", "ColliderPart2d", "Body2dSpec", "LightSpec", "SpawnProps"]);
    for name in names {
        let alias = api.aliases.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("`{name}` is not declared in docs/spark.d.luau"));
        let file: Vec<(String, String)> = alias
            .fields()
            .unwrap_or_else(|| panic!("`{name}` is not a table alias"))
            .iter()
            .map(|f| (f.name.clone(), f.ty.clone()))
            .collect();
        let registry: Vec<(String, String)> = spark_api::spec_fields(name).unwrap().into_iter().map(|f| (f.name, f.ty)).collect();
        assert_eq!(file, registry, "`{name}` in docs/spark.d.luau differs from the registry");
    }
}

/// The functions that take a spec table name the generated alias in their signature, so a renamed alias cannot leave a
/// stale type in the entry points.
#[test]
fn entry_points_name_the_generated_spec_types() {
    let api = spark_api::api();
    let takes = |params: &[spark_api::Param], alias: &str| params.iter().any(|p| p.ty.contains(alias));
    let spawn = api.function("spawn").expect("spawn");
    assert!(takes(&spawn.params, "SpawnProps"), "spawn must take SpawnProps");
    let light = api.function("light").expect("light");
    assert!(takes(&light.params, "LightSpec"), "light must take LightSpec");
    let object = api.class("Object").expect("Object");
    for (method, alias) in [("add_body", "BodySpec"), ("add_body2d", "Body2dSpec")] {
        let f = object.methods.iter().find(|m| m.name == method).unwrap_or_else(|| panic!("Object:{method}"));
        assert!(takes(&f.params, alias), "Object:{method} must take {alias}");
    }
}

/// The narrative pages must mention every global function and table of the API.
#[test]
fn guide_mentions_every_global() {
    let api = spark_api::api();
    let guide: String = spark_api::generated_pages(&api, VERSION).iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>().join("\n");
    let missing: Vec<&str> = api
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .chain(api.namespaces.iter().map(|n| n.name.as_str()))
        .filter(|n| !guide.contains(&format!("{n}(")) && !guide.contains(&format!("{n}.")) && !guide.contains(&format!("`{n}`")))
        .collect();
    assert!(missing.is_empty(), "the docs/api pages do not mention: {missing:?}");
}
