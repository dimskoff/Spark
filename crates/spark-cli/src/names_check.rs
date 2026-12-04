//! Static check of API names in every script, reachable or not (`SPK-1102`).
//!
//! Running a game only finds a wrong name on the path that executes. This reads the tokens of each `.luau` file and
//! compares them with the API registry:
//! - `Namespace.member` where `Namespace` is an engine namespace (`physics`, `Mesh`, ...) and not a local of that file:
//!   an unknown member is an error, with the closest real name when there is one;
//! - `obj:method(` where the method exists in no class, no builtin string method and is defined nowhere in the game,
//!   but is one typo away from a real method.
//!
//! It is deliberately conservative (no type inference): a name it cannot judge is left to `--types` and to the run.

use std::collections::HashSet;

use spark_api::{Api, Member};

use crate::check::Problem;

const STRING_METHODS: &[&str] = &[
    "byte", "char", "find", "format", "gmatch", "gsub", "len", "lower", "match", "rep", "reverse", "split", "sub", "upper", "pack",
    "packsize", "unpack",
];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Punct(char),
    /// `==`, `~=`, `<=`, `>=` and other tokens that must not read as an assignment.
    Other,
}

struct Token {
    tok: Tok,
    line: u32,
}

fn lex(src: &str) -> Vec<Token> {
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut line) = (0usize, 1u32);
    let mut out = Vec::new();
    // `[[`, `[=[` ...: the number of `=` of a long bracket opening at `i`, if there is one.
    let long_open = |i: usize| -> Option<usize> {
        if c.get(i) != Some(&'[') {
            return None;
        }
        let n = c[i + 1..].iter().take_while(|&&x| x == '=').count();
        (c.get(i + 1 + n) == Some(&'[')).then_some(n)
    };
    let skip_long = |mut i: usize, n: usize, line: &mut u32| -> usize {
        i += n + 2;
        while i < c.len() {
            if c[i] == '\n' {
                *line += 1;
            }
            if c[i] == ']' && c[i + 1..].iter().take_while(|&&x| x == '=').count() == n && c.get(i + 1 + n) == Some(&']') {
                return i + n + 2;
            }
            i += 1;
        }
        i
    };
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\n' => {
                line += 1;
                i += 1;
            }
            ch if ch.is_whitespace() => i += 1,
            '-' if c.get(i + 1) == Some(&'-') => {
                i += 2;
                if let Some(n) = long_open(i) {
                    i = skip_long(i, n, &mut line);
                } else {
                    while i < c.len() && c[i] != '\n' {
                        i += 1;
                    }
                }
            }
            '"' | '\'' | '`' => {
                i += 1;
                while i < c.len() && c[i] != ch && c[i] != '\n' {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
                out.push(Token { tok: Tok::Other, line });
            }
            '[' if long_open(i).is_some() => {
                let start = line;
                i = skip_long(i, long_open(i).unwrap_or(0), &mut line);
                out.push(Token { tok: Tok::Other, line: start });
            }
            ch if ch.is_alphabetic() || ch == '_' => {
                let start = i;
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                out.push(Token { tok: Tok::Ident(c[start..i].iter().collect()), line });
            }
            ch if ch.is_ascii_digit() => {
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.' && c.get(i + 1) != Some(&'.')) {
                    i += 1;
                }
                out.push(Token { tok: Tok::Other, line });
            }
            '=' | '~' | '<' | '>' if c.get(i + 1) == Some(&'=') => {
                i += 2;
                out.push(Token { tok: Tok::Other, line });
            }
            '.' if c.get(i + 1) == Some(&'.') => {
                i += if c.get(i + 2) == Some(&'.') || c.get(i + 2) == Some(&'=') { 3 } else { 2 };
                out.push(Token { tok: Tok::Other, line });
            }
            ':' if c.get(i + 1) == Some(&':') => {
                i += 2;
                out.push(Token { tok: Tok::Other, line });
            }
            _ => {
                out.push(Token { tok: Tok::Punct(ch), line });
                i += 1;
            }
        }
    }
    out
}

fn ident(t: &Token) -> Option<&str> {
    match &t.tok {
        Tok::Ident(s) => Some(s),
        _ => None,
    }
}

fn is(t: Option<&Token>, ch: char) -> bool {
    t.is_some_and(|t| t.tok == Tok::Punct(ch))
}

/// Names a file declares itself (locals, parameters, loop variables): they hide an engine namespace of the same name.
fn declared(tokens: &[Token]) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut i = 0;
    while i < tokens.len() {
        match ident(&tokens[i]) {
            Some("local") => {
                let mut j = i + 1;
                if ident(&tokens[j.min(tokens.len() - 1)]) == Some("function") {
                    j += 1;
                }
                // `local a, b: T, c = ...`: names separated by commas (type annotations are skipped).
                while let Some(name) = tokens.get(j).and_then(ident) {
                    set.insert(name.to_string());
                    j += 1;
                    if is(tokens.get(j), ':') {
                        while tokens.get(j).is_some_and(|t| !matches!(t.tok, Tok::Punct(',')) && !matches!(t.tok, Tok::Punct('='))) {
                            if ident(&tokens[j]).is_some() && tokens.get(j + 1).is_some_and(|t| t.line != tokens[j].line) {
                                break;
                            }
                            j += 1;
                        }
                    }
                    if is(tokens.get(j), ',') {
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
            Some("function") => {
                // Parameters: every identifier up to the closing parenthesis of the first `( ... )`.
                let mut j = i + 1;
                while tokens.get(j).is_some_and(|t| !matches!(t.tok, Tok::Punct('('))) && j < i + 8 {
                    j += 1;
                }
                if is(tokens.get(j), '(') {
                    let mut depth = 0;
                    while let Some(t) = tokens.get(j) {
                        match &t.tok {
                            Tok::Punct('(') => depth += 1,
                            Tok::Punct(')') => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            Tok::Ident(n) => {
                                set.insert(n.clone());
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                }
            }
            Some("for") => {
                let mut j = i + 1;
                while let Some(t) = tokens.get(j) {
                    match &t.tok {
                        Tok::Ident(n) if n == "in" => break,
                        Tok::Ident(n) => {
                            set.insert(n.clone());
                        }
                        Tok::Punct('=') => break,
                        _ => {}
                    }
                    j += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    set
}

/// Identifiers a game uses outside of `:method(` calls: the names it defines or reads itself.
fn own_names(tokens: &[Token]) -> HashSet<String> {
    let mut set = HashSet::new();
    for (i, t) in tokens.iter().enumerate() {
        let Some(name) = ident(t) else { continue };
        // `function W:name(` defines the method; only a call elsewhere does not.
        let defining = i >= 3 && ident(&tokens[i - 3]) == Some("function");
        let called = i > 0 && is(tokens.get(i - 1), ':') && is(tokens.get(i + 1), '(') && !defining;
        if !called {
            set.insert(name.to_string());
        }
    }
    set
}

fn problem(file: &str, line: u32, message: String) -> Problem {
    Problem { file: file.to_string(), line: Some(line), code: "SPK-1102", message, node: None }
}

/// Checks the scripts `(name, source)` of one game.
pub fn check(api: &Api, files: &[(String, String)]) -> Vec<Problem> {
    let lexed: Vec<(&String, Vec<Token>)> = files.iter().map(|(n, s)| (n, lex(s))).collect();
    let mut defined: HashSet<String> = HashSet::new();
    for (_, t) in &lexed {
        defined.extend(own_names(t));
    }
    let mut methods: Vec<&str> = api.classes.iter().flat_map(|c| c.methods.iter().map(|m| m.name.as_str())).collect();
    methods.extend(STRING_METHODS);
    let known_methods: HashSet<&str> = methods.iter().copied().collect();

    let mut out = Vec::new();
    for (file, tokens) in &lexed {
        let hidden = declared(tokens);
        for (i, t) in tokens.iter().enumerate() {
            let Some(name) = ident(t) else { continue };
            let after_dot = i > 0 && (is(tokens.get(i - 1), '.') || is(tokens.get(i - 1), ':'));
            // `Namespace.member`
            if !after_dot
                && !hidden.contains(name)
                && is(tokens.get(i + 1), '.')
                && let Some(ns) = api.namespace(name)
                && let Some(member) = tokens.get(i + 2).and_then(ident)
            {
                if ns.members.iter().any(|m| m.name() == member) {
                    continue;
                }
                let assigned = is(tokens.get(i + 3), '=');
                let near = engine::names::closest(member, ns.members.iter().map(Member::name));
                // Setting a new key on a namespace is only reported when it looks like a typo of a real one.
                if assigned && near.is_none() {
                    continue;
                }
                let hint = near.map(|n| format!(" (did you mean '{n}'?)")).unwrap_or_default();
                out.push(problem(file, tokens[i + 2].line, format!("'{name}.{member}' is not part of the Spark API{hint}")));
            }
            // `value:method(`
            if i > 0
                && is(tokens.get(i - 1), ':')
                && is(tokens.get(i + 1), '(')
                && !known_methods.contains(name)
                && !defined.contains(name)
                && let Some(near) = engine::names::closest(name, methods.iter().copied())
            {
                out.push(problem(file, t.line, format!("unknown method ':{name}()' (did you mean ':{near}()'?)")));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Vec<String> {
        check(&spark_api::api(), &[("main.luau".into(), src.into())])
            .into_iter()
            .map(|p| format!("{}:{}", p.line.unwrap(), p.message))
            .collect()
    }

    #[test]
    fn unknown_members_are_found_in_unreachable_code() {
        let found = run("if false then\n  physics.raycast_al(a, b)\nend\nlocal ok = physics.raycast_all\n");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("2:") && found[0].contains("did you mean 'raycast_all'"), "{found:?}");
    }

    #[test]
    fn typos_of_methods_are_found_but_own_methods_are_not() {
        let found = run("local o = spawn(Mesh.cube(), 'red')\no:rotate_yy(1)\n");
        assert!(found.len() == 1 && found[0].contains("did you mean ':rotate_y()'"), "{found:?}");
        // Defined by the game itself, even far away in the file: not an API typo.
        assert!(run("local W = {}\nfunction W:rotate_yy() end\nlocal o = W\no:rotate_yy()\n").is_empty());
        assert!(run("local s = 'a'\nlocal _ = s:upper()\n").is_empty());
    }

    #[test]
    fn locals_strings_and_comments_hide_names() {
        assert!(run("local physics = { raycast_al = 1 }\nlocal _ = physics.raycast_al\n").is_empty());
        assert!(run("function f(physics) return physics.nothing end\n").is_empty());
        assert!(
            run("-- physics.raycats\nlocal s = \"physics.raycats\"\nlocal l = [[ physics.raycats ]]\n--[[ physics.raycats ]]\n").is_empty()
        );
        assert!(run("local t = {}\nlocal _ = t.physics.raycats\n").is_empty());
    }

    #[test]
    fn assigning_a_new_key_is_only_a_problem_when_it_is_a_typo() {
        assert!(run("Mesh.my_cache = {}\n").is_empty());
        assert_eq!(run("net.bandwith = 5\n").len(), 1);
    }
}
