//! Project-local, data-only texture import rules. Paths are keys in the asset scan, never instructions to open files.
//! The editor, importer and exporters share this parser and the engine's existing cache format.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use spark_core::ImageData;
use spark_core::texture_import::Format;

use crate::assets::Entry;

pub const FILE: &str = "spark.import.toml";
pub const FORMAT_VERSION: i64 = 1;
pub const MAX_PROFILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureRole {
    Color,
    Normal,
}

impl TextureRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Normal => "normal",
        }
    }

    /// The pre-profile convention: rock_Normal and rock.n qualify, normal alone does not.
    pub fn infer(path: &Path) -> Self {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if let Some((base, suffix)) = stem.rsplit_once(['_', '-', '.'])
            && !base.is_empty()
            && ["normal", "nrm", "norm", "n"].iter().any(|word| suffix.eq_ignore_ascii_case(word))
        {
            Self::Normal
        } else {
            Self::Color
        }
    }

    fn allows(self, codec: Format) -> bool {
        codec == Format::None || codec.two_channel() == (self == Self::Normal)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureRule {
    pub role: TextureRole,
    /// Missing = inherit the role's command-line setting. Some(Format::None) pins uncompressed data.
    pub codec: Option<Format>,
}

impl TextureRule {
    /// Compare a decoded artifact, including the importer's documented fallback for partial 4x4 blocks.
    pub fn accepts(self, actual: Format, width: u32, height: u32) -> bool {
        self.role.allows(actual) && actual == self.codec.unwrap_or(actual).effective(width, height)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportProfile {
    textures: BTreeMap<String, TextureRule>,
    require_on_export: bool,
}

impl ImportProfile {
    /// A missing file keeps old projects on suffix discovery. A malformed file never silently falls back.
    pub fn load(root: &Path) -> Result<Self, String> {
        let path = root.join(FILE);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{FILE}: {e}")),
            Ok(m) if !m.is_file() || m.len() > MAX_PROFILE_BYTES => {
                return Err(format!("{FILE}: expected a regular file of at most 1 MiB"));
            }
            Ok(_) => {}
        }
        let text = fs::read_to_string(path).map_err(|e| format!("{FILE}: {e}"))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_PROFILE_BYTES as usize {
            return Err(format!("{FILE}: expected at most 1 MiB"));
        }
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| format!("{FILE}: {e}"))?;
        if table.get("format_version").and_then(toml::Value::as_integer) != Some(FORMAT_VERSION) {
            return Err(format!("{FILE}: expected format_version = {FORMAT_VERSION}"));
        }
        known(&table, FILE, &["format_version", "require_on_export", "textures"])?;
        let require_on_export = match table.get("require_on_export") {
            Some(v) => v.as_bool().ok_or_else(|| format!("{FILE}: require_on_export must be true or false"))?,
            None => false,
        };
        let mut textures = BTreeMap::new();
        if let Some(value) = table.get("textures") {
            let entries = value.as_table().ok_or_else(|| format!("{FILE}: expected a [textures] table"))?;
            for (path, entry) in entries {
                let rule = parse_rule(path, entry).map_err(|e| format!("{FILE}: textures[{path:?}]: {e}"))?;
                textures.insert(path.clone(), rule);
            }
        }
        Ok(Self { textures, require_on_export })
    }

    /// Enforce explicitly pinned codecs on export only when the author opted in.
    pub fn require_on_export(&self) -> bool {
        self.require_on_export
    }

    pub fn textures(&self) -> impl Iterator<Item = (&str, TextureRule)> {
        self.textures.iter().map(|(path, rule)| (path.as_str(), *rule))
    }

    pub fn get(&self, path: &str) -> Option<TextureRule> {
        self.textures.get(path).copied()
    }

    /// Resolve a project-relative path as spelled by the asset scan, including case and '/' separators.
    pub fn resolve(&self, path: &str) -> TextureRule {
        self.get(path).unwrap_or_else(|| TextureRule { role: TextureRole::infer(Path::new(path)), codec: None })
    }

    /// Reject stale paths and case mismatches before the importer writes even its first cache file.
    pub fn validate_paths(&self, entries: &[Entry]) -> Result<(), String> {
        if self.textures.is_empty() {
            return Ok(());
        }
        let mut missing: BTreeSet<_> = self.textures.keys().map(String::as_str).collect();
        for entry in entries.iter().filter(|e| e.kind == "texture") {
            missing.remove(entry.path.as_str());
        }
        check_missing(&missing)
    }

    /// Validate every profile key before any write, even for one selected asset.
    /// A selector is a lookup in the scan, never a path for the importer to open.
    pub fn import_entries(&self, root: &Path, selected: Option<&str>) -> Result<Vec<Entry>, String> {
        let mut missing: BTreeSet<_> = self.textures.keys().map(String::as_str).collect();
        let mut case_match = None;
        let entries = crate::assets::scan_matching(root, |name, kind| {
            if kind == "texture" {
                missing.remove(name);
            }
            let path = Path::new(name);
            if !ImageData::is_source(path) && !spark_core::model_import::supported(path) {
                return false;
            }
            if let Some(key) = selected
                && name != key
            {
                if key.eq_ignore_ascii_case(name) {
                    case_match = Some(name.to_string());
                }
                return false;
            }
            true
        })?;
        check_missing(&missing)?;
        if let Some(key) = selected
            && entries.is_empty()
        {
            if let Some(name) = case_match {
                return Err(format!("asset paths are case-sensitive; use --asset {name:?} instead of {key:?}"));
            }
            return Err(format!(
                "no importable asset {key:?}; pass a game-relative PNG, JPEG, BMP, WebP, glTF or GLB path from spark assets"
            ));
        }
        Ok(entries)
    }
}

fn check_missing(missing: &BTreeSet<&str>) -> Result<(), String> {
    if let Some(path) = missing.first() {
        return Err(format!("{FILE}: no scanned texture {path:?}; check the spelling and case, or remove its rule"));
    }
    Ok(())
}

/// Stage an edit against the author's actual document, not a serialization of the
/// parsed rules. The editor owns save/conflict handling; these helpers never do I/O.
pub fn with_texture_rule(text: &str, path: &str, rule: TextureRule) -> Result<String, String> {
    edit_texture_rule(text, path, Some(rule))
}

/// Removing the override restores suffix inference, including after future renames.
pub fn without_texture_rule(text: &str, path: &str) -> Result<String, String> {
    edit_texture_rule(text, path, None)
}

fn edit_texture_rule(text: &str, path: &str, rule: Option<TextureRule>) -> Result<String, String> {
    use toml_edit::{DocumentMut, InlineTable, Item, TableLike, Value};
    fn set(table: &mut dyn TableLike, key: &str, value: &str) {
        if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
            // Preserve spacing and trailing comments even inside a normal table.
            if old.as_str() != Some(value) {
                let mut new = Value::from(value);
                *new.decor_mut() = old.decor().clone();
                *old = new;
            }
        } else {
            table.insert(key, toml_edit::value(value));
        }
    }

    let profile = if text.trim().is_empty() { ImportProfile::default() } else { ImportProfile::parse(text)? };
    if profile.get(path) == rule {
        return Ok(text.to_owned());
    }
    let mut doc = text.parse::<DocumentMut>().map_err(|e| format!("{FILE}: {e}"))?;
    let root = doc.as_table_mut();
    root.entry("format_version").or_insert(toml_edit::value(FORMAT_VERSION));
    let textures = root
        .entry("textures")
        .or_insert(toml_edit::table())
        .as_table_like_mut()
        .ok_or_else(|| format!("{FILE}: expected a [textures] table"))?;
    if let Some(rule) = rule {
        if !textures.contains_key(path) {
            textures.insert(path, toml_edit::value(InlineTable::new()));
        }
        let entry =
            textures.get_mut(path).and_then(Item::as_table_like_mut).ok_or_else(|| format!("{FILE}: expected a rule for {path:?}"))?;
        set(entry, "role", rule.role.label());
        match rule.codec {
            Some(codec) => set(entry, "codec", codec.label()),
            None => {
                entry.remove("codec");
            }
        }
    } else {
        textures.remove(path);
    }
    let edited = doc.to_string();
    let parsed = ImportProfile::parse(&edited)?;
    if parsed.get(path) != rule {
        return Err(format!("{FILE}: could not apply the rule to {path:?}"));
    }
    Ok(edited)
}

fn known(table: &toml::Table, section: &str, allowed: &[&str]) -> Result<(), String> {
    if let Some(key) = table.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(format!("{section}: unknown key {key:?}; expected {}", allowed.join(", ")));
    }
    Ok(())
}

fn parse_rule(path: &str, entry: &toml::Value) -> Result<TextureRule, String> {
    if path.contains(['\\', ':', '*', '?'])
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        || !ImageData::is_source(Path::new(path))
    {
        return Err("use a quoted project-relative image path with '/' separators (no wildcards)".into());
    }
    let table = entry.as_table().ok_or("expected a table with role and optional codec")?;
    known(table, "rule", &["role", "codec"])?;
    let role = match table.get("role").and_then(toml::Value::as_str) {
        Some("color") => TextureRole::Color,
        Some("normal") => TextureRole::Normal,
        _ => return Err("role must be color or normal".into()),
    };
    let codec = match table.get("codec") {
        None => None,
        Some(v) => Some(match v.as_str() {
            Some("none") => Format::None,
            Some("bc3") => Format::Bc3,
            Some("bc5") => Format::Bc5,
            Some("bc7") => Format::Bc7,
            _ => return Err("codec must be none, bc3, bc5 or bc7".into()),
        }),
    };
    if let Some(format) = codec
        && !role.allows(format)
    {
        return Err(format!("{} cannot use {}; color allows none/bc3/bc7, normal allows none/bc5", role.label(), format.label()));
    }
    Ok(TextureRule { role, codec })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_edits_preserve_comments_dotted_paths_and_unrelated_overrides() {
        let text = "# team policy\nformat_version = 1\nrequire_on_export = true\n[textures]\n'icon.png' = { role = 'color' } # keep\n[textures.'art/road.v2.png']\nrole = 'color' # texture\ncodec = 'bc3'\n";
        let path = "art/road.v2.png";
        let rule = TextureRule { role: TextureRole::Normal, codec: Some(Format::Bc5) };
        let edited = with_texture_rule(text, path, rule).unwrap();
        assert!(
            edited.contains("# team policy") && edited.contains("# texture") && edited.contains("'icon.png' = { role = 'color' } # keep")
        );
        let added = with_texture_rule(&edited, "art/b.png", rule).unwrap();
        let removed = without_texture_rule(&added, path).unwrap();
        let parsed = ImportProfile::parse(&removed).unwrap();
        assert_eq!(parsed.get(path), None);
        assert_eq!(parsed.get("art/b.png"), Some(rule));
        assert!(parsed.require_on_export() && parsed.get("icon.png").is_some());
        assert!(with_texture_rule("format_version = 2", path, rule).is_err());
        assert!(with_texture_rule("", "../art.png", rule).is_err());
        assert!(with_texture_rule("", path, TextureRule { role: TextureRole::Color, ..rule }).is_err());
    }

    #[test]
    fn project_rules_match_exact_paths_and_effective_cache_format() {
        let profile = ImportProfile::parse(
            "format_version = 1\nrequire_on_export = true\n[textures]\n\
             'art/Map_N.PNG' = { role = 'color', codec = 'bc7' }\n\
             'normal.png' = { role = 'normal' }\n\
             'ui.png' = { role = 'color', codec = 'none' }",
        )
        .unwrap();
        let color = profile.resolve("art/Map_N.PNG");
        assert!(profile.require_on_export() && color.accepts(Format::Bc7, 8, 8));
        assert!(!color.accepts(Format::Bc3, 8, 8) && !color.accepts(Format::None, 8, 8));
        assert!(color.accepts(Format::None, 7, 8), "partial tile fallback");
        assert_eq!(profile.resolve("normal.png"), TextureRule { role: TextureRole::Normal, codec: None });
        assert_eq!(profile.resolve("ui.png").codec, Some(Format::None));
        assert_eq!(profile.resolve("art/map_n.png").role, TextureRole::Normal, "a different path still uses suffixes");
        assert!(profile.validate_paths(&[]).unwrap_err().contains("art/Map_N.PNG"));
        assert!(!ImportProfile::default().require_on_export());
    }

    #[test]
    fn project_rules_reject_typos_unsafe_paths_and_cross_role_codecs() {
        for invalid in [
            "format_version = 2",
            "format_version = 1\nrequire_on_export = 'true'",
            "format_version = 1\ntexturs = {}",
            "format_version = 1\ntextures = []",
        ] {
            assert!(ImportProfile::parse(invalid).is_err(), "{invalid}");
        }
        for path in ["../map.png", "/map.png", "art//map.png", "art/./map.png", r"C:\art\map.png", "art/*.png", "map.glb"] {
            let text = format!("format_version = 1\n[textures]\n'{path}' = {{ role = 'color' }}");
            assert!(ImportProfile::parse(&text).is_err(), "{path}");
        }
        for fields in [
            "role = 'normal', codec = 'bc7'",
            "role = 'color', codec = 'bc5'",
            "role = 'color', codek = 'bc7'",
            "role = 'color', codec = 'bc4'",
            "codec = 'bc3'",
        ] {
            let text = format!("format_version = 1\n[textures]\n'map.png' = {{ {fields} }}");
            assert!(ImportProfile::parse(&text).unwrap_err().contains("map.png"), "{fields}");
        }
    }
}
