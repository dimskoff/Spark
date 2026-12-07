//! Generated outputs: the API index, llms.txt, search.

use std::fmt::Write as _;

use serde::Serialize;

use crate::{Api, Function, Member};

pub(crate) fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `docs/API_REFERENCE.md`: every global, table, class, type and value by name, with the page that describes it.
pub fn markdown(api: &Api, version: &str) -> String {
    crate::guide::reference_index(api, version)
}

/// `llms.txt`: the index an LLM reads first (https://llmstxt.org).
pub fn llms_txt(version: &str) -> String {
    crate::guide::llms_txt(version)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Function,
    Method,
    Field,
    Table,
    Class,
    Type,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub kind: Kind,
    pub name: String,
    pub signature: String,
    pub doc: String,
    pub score: u32,
}

fn score(query: &[String], name: &str, owner: &str, doc: &str) -> u32 {
    let name_l = name.to_lowercase();
    let owner_l = owner.to_lowercase();
    let doc_l = doc.to_lowercase();
    let mut total = 0;
    for q in query {
        let s = if name_l == *q {
            100
        } else if name_l.starts_with(q.as_str()) {
            60
        } else if name_l.contains(q.as_str()) {
            40
        } else if owner_l == *q {
            30
        } else if doc_l.contains(q.as_str()) {
            10
        } else {
            return 0; // every word must match somewhere
        };
        total += s;
    }
    total
}

/// Words of `query` (any case) against names, owners and doc comments. Best hits first.
pub fn search(api: &Api, query: &str, limit: usize) -> Vec<Hit> {
    let words: Vec<String> =
        query.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let aliases: &[&str] = match words.join(" ").as_str() {
        "pathfinding" | "path finding" | "find path" => &["nav.path", "nav.bake"],
        "jump" | "jumping" => &["Object.impulse", "Object.velocity"],
        "capsule" | "capsule collider" => &["BodySpec", "physics.sweep", "physics.overlap"],
        "rotate towards" | "rotate toward" => &["Object.look_at", "Camera.look_at"],
        "health bar" | "progress bar" => &["ui.progress"],
        _ => &[],
    };
    let mut hits = Vec::new();
    let mut push = |kind, name: &str, owner: &str, sig: String, doc: &str| {
        let full = if owner.is_empty() { name.to_string() } else { format!("{owner}.{name}") };
        let s = score(&words, name, owner, doc);
        let s =
            aliases.iter().position(|alias| *alias == full).map_or(s, |index| 100 * words.len() as u32 + (aliases.len() - index) as u32);
        if s > 0 {
            hits.push(Hit { kind, name: full, signature: sig, doc: doc.to_string(), score: s });
        }
    };
    let fsig = |f: &Function, p: &str| f.signature(p);
    for f in &api.functions {
        push(Kind::Function, &f.name, "", fsig(f, ""), &f.doc);
    }
    for ns in &api.namespaces {
        push(Kind::Table, &ns.name, "", format!("{} (table)", ns.name), &ns.doc);
        for m in &ns.members {
            match m {
                Member::Function(f) => push(Kind::Function, &f.name, &ns.name, fsig(f, &format!("{}.", ns.name)), &f.doc),
                Member::Field(f) => push(Kind::Field, &f.name, &ns.name, format!("{}.{}: {}", ns.name, f.name, f.ty), &f.doc),
            }
        }
    }
    for c in &api.classes {
        push(Kind::Class, &c.name, "", format!("{} (class)", c.name), &c.doc);
        let var = lower_first(&c.name);
        for f in &c.fields {
            push(Kind::Field, &f.name, &c.name, format!("{var}.{}: {}", f.name, f.ty), &f.doc);
        }
        for m in &c.methods {
            push(Kind::Method, &m.name, &c.name, fsig(m, &format!("{var}:")), &m.doc);
        }
    }
    for t in &api.aliases {
        let mut doc = t.doc.clone();
        if let Some(fields) = &t.fields {
            for f in fields {
                if !doc.is_empty() {
                    doc.push('\n');
                }
                let _ = write!(doc, "- `{}`: `{}`", f.name, f.ty);
                if !f.doc.is_empty() {
                    doc.push_str(" - ");
                    doc.push_str(&f.doc.replace('\n', " "));
                }
            }
        }
        push(Kind::Type, &t.name, "", format!("type {} = {}", t.name, t.def), &doc);
    }
    for v in &api.values {
        push(Kind::Field, &v.name, "", format!("{}: {}", v.name, v.ty), &v.doc);
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    hits.truncate(limit);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_gameplay_terms() {
        let api = crate::api();
        for (query, expected) in [
            ("Path Finding", "nav.path"),
            ("jump", "Object.impulse"),
            ("capsule", "BodySpec"),
            ("rotate towards", "Object.look_at"),
            ("health bar", "ui.progress"),
            ("Object rotate_y", "Object.rotate_y"),
        ] {
            assert_eq!(search(&api, query, 1).first().map(|hit| hit.name.as_str()), Some(expected), "{query}");
        }
    }

    #[test]
    fn search_finds_by_name_owner_and_doc() {
        let api = crate::api();
        let h = search(&api, "spawn", 5);
        assert_eq!(h[0].name, "spawn");
        let h = search(&api, "rotate_y", 3);
        assert!(h[0].name.ends_with("rotate_y"), "{h:?}");
        let h = search(&api, "gravity", 10);
        assert!(!h.is_empty());
        assert!(search(&api, "zzzzqqqq", 5).is_empty());
        assert!(search(&api, "   ", 5).is_empty());
    }

    #[test]
    fn reference_index_lists_everything() {
        let api = crate::api();
        let md = markdown(&api, "0.0.0");
        assert!(md.starts_with("# Spark Luau API reference"));
        for f in &api.functions {
            assert!(md.contains(&format!("`{}", f.name)), "{}", f.name);
        }
        for n in &api.namespaces {
            assert!(md.contains(&format!("`{}` (table)", n.name)), "{}", n.name);
        }
        for c in &api.classes {
            assert!(md.contains(&format!("`{}` (class)", c.name)), "{}", c.name);
        }
        for a in &api.aliases {
            assert!(md.contains(&format!("`{}` (type)", a.name)), "{}", a.name);
        }
        assert!(md.contains("`camera: Camera` (value)"));
    }
}
