//! `spark api search <words> | show <name> | list` - look the Luau API up from the terminal.

use serde_json::json;

use crate::util::*;

const USAGE: &str = "usage: spark api search <words...> [--limit N] [--json]\n       spark api show <name> [--json]     (name: spawn, Mesh.cube, Object.rotate_x, ...)\n       spark api list [--json]            (every global function, table and class)";

pub fn run(mut args: Vec<String>) -> i32 {
    let json = take_flag(&mut args, "--json");
    let limit = match take_value(&mut args, "--limit") {
        Ok(v) => v.and_then(|n| n.parse::<usize>().ok()).unwrap_or(8).clamp(1, 100),
        Err(e) => return usage(json, &e),
    };
    let api = spark_api::api();
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => return usage(json, "missing subcommand"),
    };
    match cmd {
        "search" => {
            if rest.is_empty() {
                return usage(json, "search needs a word");
            }
            let query = rest.join(" ");
            let hits = spark_api::search(&api, &query, limit);
            if hits.is_empty() {
                if json {
                    print_json(
                        &json!({ "command": "api search", "ok": false, "exit_code": EXIT_FAILED, "code": CLI_USAGE_CODE, "error": format!("no match for '{query}'"), "query": query, "hits": [] }),
                    );
                } else {
                    println!("no match for '{query}' (try one word, e.g. `spark api search gravity`)");
                }
                return EXIT_FAILED;
            }
            if json {
                print_json(&json!({ "command": "api search", "ok": true, "query": query, "hits": hits }));
            } else {
                for h in hits {
                    println!("{}\n    {}", h.signature, if h.doc.is_empty() { "-" } else { &h.doc });
                }
            }
            EXIT_OK
        }
        "show" => {
            let Some(name) = rest.first() else { return usage(json, "show needs a name") };
            let hits: Vec<_> = spark_api::search(&api, name, 50)
                .into_iter()
                .filter(|h| h.name.eq_ignore_ascii_case(name) || h.name.ends_with(&format!(".{name}")))
                .collect();
            if hits.is_empty() {
                let closest = suggestions(&api, name, 5);
                if json {
                    print_json(
                        &json!({ "command": "api show", "ok": false, "exit_code": EXIT_FAILED, "code": crate::util::CLI_USAGE_CODE, "error": format!("'{name}' is not in the API"), "suggestions": closest }),
                    );
                } else if closest.is_empty() {
                    eprintln!("spark api: '{name}' is not in the API (try `spark api search <word>`)");
                } else {
                    eprintln!("spark api: '{name}' is not in the API; closest: {}", closest.join(", "));
                }
                return EXIT_FAILED;
            }
            if json {
                print_json(&json!({ "command": "api show", "ok": true, "items": hits }));
            } else {
                for h in hits {
                    println!("{}\n    {}", h.signature, h.doc);
                }
            }
            EXIT_OK
        }
        "list" => {
            if json {
                print_json(&json!({ "command": "api list", "ok": true, "api": api }));
            } else {
                println!("functions: {}", api.functions.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "));
                println!("tables:    {}", api.namespaces.iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join(", "));
                println!("classes:   {}", api.classes.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "));
            }
            EXIT_OK
        }
        other => usage(json, &format!("unknown subcommand '{other}'")),
    }
}

fn usage(json: bool, msg: &str) -> i32 {
    if json {
        print_json(&json_error("api", msg));
    } else {
        eprintln!("spark api: {msg}\n{USAGE}");
    }
    EXIT_USAGE
}

/// Every full name `spark api show` resolves: globals, `Table.member`, `Class.member` and member of a type alias.
fn api_names(api: &spark_api::Api) -> Vec<String> {
    let mut names: Vec<String> = api.functions.iter().map(|f| f.name.clone()).collect();
    for ns in &api.namespaces {
        names.push(ns.name.clone());
        names.extend(ns.members.iter().map(|m| format!("{}.{}", ns.name, m.name())));
    }
    for class in &api.classes {
        names.push(class.name.clone());
        names.extend(class.fields.iter().map(|f| format!("{}.{}", class.name, f.name)));
        names.extend(class.methods.iter().map(|m| format!("{}.{}", class.name, m.name)));
    }
    for alias in &api.aliases {
        names.push(alias.name.clone());
        names.extend(alias.fields.iter().flatten().map(|f| format!("{}.{}", alias.name, f.name)));
    }
    names.extend(api.values.iter().map(|v| v.name.clone()));
    names
}

/// Did-you-mean for an API name: the closest full name first (`Mesh.cubee` -> `Mesh.cube`), then search hits. The
/// substring search alone misses a typo whose words match nothing, so it cannot be the only suggestion.
fn suggestions(api: &spark_api::Api, name: &str, limit: usize) -> Vec<String> {
    let names = api_names(api);
    let mut out: Vec<String> = Vec::new();
    if let Some(closest) = engine::names::closest(name, names.iter().map(String::as_str)) {
        out.push(closest.to_string());
    }
    for hit in spark_api::search(api, name, limit) {
        if !out.contains(&hit.name) {
            out.push(hit.name);
        }
    }
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typo_gets_the_closest_full_api_name() {
        let api = spark_api::api();
        assert!(api_names(&api).iter().any(|n| n == "Mesh.cube"));
        assert_eq!(suggestions(&api, "Mesh.cubee", 5).first().map(String::as_str), Some("Mesh.cube"));
        assert!(suggestions(&api, "decals.ad", 5).iter().any(|n| n == "decals.add"), "the search hits still count");
        assert_eq!(suggestions(&api, "qqqqqqqq", 5), Vec::<String>::new());
    }

    #[test]
    fn a_search_with_no_hit_is_a_failure() {
        assert_eq!(run(vec!["search".into(), "qqqqqqqq".into(), "--json".into()]), EXIT_FAILED);
        assert_eq!(run(vec!["search".into(), "gravity".into(), "--json".into()]), EXIT_OK);
    }
}
