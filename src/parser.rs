//! Parser heurístico próprio, linha a linha.
//!
//! NÃO é um parser de verdade nem verificação por compilador (SCIP): ele
//! reconhece os padrões de definição/chamada/import mais comuns de Kotlin,
//! Python, Swift, Java, JavaScript/TypeScript, Rust, Go e C/C++. Serve para
//! navegação de agente (quem chama quem, onde define, impacto aproximado);
//! pode errar em macros, código gerado, overloads e chamadas dinâmicas.

use crate::model::{Call, Import, Symbol};

pub fn lang_of(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "kt" | "kts" => "kotlin",
        "py" => "python",
        "swift" => "swift",
        "java" => "java",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "rs" => "rust",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        _ => return None,
    })
}

const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "sizeof", "when", "match", "else", "do",
    "synchronized", "typeof", "instanceof", "new", "throw", "throws", "assert", "print", "println",
    "super", "this", "self", "init", "deinit", "guard", "repeat", "in", "is", "as", "and", "or",
    "not", "with", "lambda", "yield", "await", "async", "function", "func", "fun", "fn", "def",
    "class", "struct", "enum", "interface", "trait", "impl", "object", "protocol", "extension",
    "type", "val", "var", "let", "const", "static", "public", "private", "protected", "internal",
    "open", "final", "abstract", "override", "suspend", "inline", "pub", "mut", "ref", "move",
];

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}
fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Identificadores da linha com posição (byte) de início.
fn idents(line: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut cur: Option<(usize, String)> = None;
    for (i, c) in line.char_indices() {
        if is_ident(c) && (cur.is_some() || is_ident_start(c)) {
            match &mut cur {
                Some((_, s)) => s.push(c),
                None => cur = Some((i, c.to_string())),
            }
        } else if let Some(done) = cur.take() {
            out.push(done);
        }
    }
    if let Some(done) = cur.take() {
        out.push(done);
    }
    out
}

/// Remove strings e comentários de linha/bloco (aproximado) para não
/// inventar chamadas a partir de texto literal.
fn clean_line(line: &str, lang: &str, in_block: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if *in_block {
            if c == '*' && next == Some('/') {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            '"' | '`' => {
                quote = Some(c);
                out.push(' ');
                i += 1;
            }
            '\'' if lang != "rust" && lang != "swift" => {
                // em Rust/Swift apóstrofo costuma ser lifetime, não string
                quote = Some(c);
                out.push(' ');
                i += 1;
            }
            '/' if next == Some('/') => break,
            '/' if next == Some('*') => {
                *in_block = true;
                i += 2;
            }
            '#' if lang == "python" => break,
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn after_keyword<'a>(tokens: &'a [(usize, String)], kw: &str) -> Option<&'a str> {
    tokens
        .windows(2)
        .find(|w| w[0].1 == kw)
        .map(|w| w[1].1.as_str())
        .filter(|n| !KEYWORDS.contains(n))
}

fn signature(line: &str) -> String {
    let t = line.trim();
    if t.chars().count() > 200 {
        let cut: String = t.chars().take(200).collect();
        format!("{cut}…")
    } else {
        t.to_string()
    }
}

/// Detecta definição na linha limpa. Retorna (nome, kind).
fn definition(lang: &str, clean: &str, tokens: &[(usize, String)]) -> Option<(String, &'static str)> {
    let t = clean.trim();
    if t.is_empty() {
        return None;
    }
    let first = tokens.first().map(|x| x.1.as_str()).unwrap_or("");
    match lang {
        "python" => {
            if first == "def" || (first == "async" && tokens.get(1).map(|x| x.1.as_str()) == Some("def")) {
                let kw = if first == "def" { "def" } else { "def" };
                return after_keyword(tokens, kw).map(|n| (n.to_string(), "function"));
            }
            if first == "class" {
                return after_keyword(tokens, "class").map(|n| (n.to_string(), "class"));
            }
            None
        }
        "rust" => {
            for (kw, kind) in [
                ("fn", "function"),
                ("struct", "struct"),
                ("enum", "enum"),
                ("trait", "trait"),
                ("mod", "module"),
                ("type", "type"),
            ] {
                if tokens.iter().any(|x| x.1 == kw) {
                    if let Some(n) = after_keyword(tokens, kw) {
                        return Some((n.to_string(), kind));
                    }
                }
            }
            if first == "impl" {
                // impl Foo / impl Trait for Foo
                let name = if tokens.iter().any(|x| x.1 == "for") {
                    after_keyword(tokens, "for")
                } else {
                    tokens.get(1).map(|x| x.1.as_str())
                };
                if let Some(n) = name.filter(|n| !KEYWORDS.contains(n)) {
                    return Some((n.to_string(), "impl"));
                }
            }
            None
        }
        "kotlin" => {
            if tokens.iter().any(|x| x.1 == "fun") {
                // fun nome( ou fun Tipo.nome(
                if let Some(pos) = clean.find("fun ") {
                    let rest = &clean[pos + 4..];
                    let rest = rest.trim_start();
                    // pula parâmetros de tipo <T>
                    let rest = if rest.starts_with('<') {
                        match rest.find('>') {
                            Some(end) => rest[end + 1..].trim_start(),
                            None => rest,
                        }
                    } else {
                        rest
                    };
                    let name_part = rest.split('(').next().unwrap_or("");
                    let name = name_part.rsplit('.').next().unwrap_or("").trim();
                    let name: String = name.chars().take_while(|c| is_ident(*c)).collect();
                    if !name.is_empty() && !KEYWORDS.contains(&name.as_str()) {
                        return Some((name, "function"));
                    }
                }
            }
            for (kw, kind) in [
                ("class", "class"),
                ("interface", "interface"),
                ("object", "object"),
            ] {
                if tokens.iter().any(|x| x.1 == kw) {
                    if let Some(n) = after_keyword(tokens, kw) {
                        return Some((n.to_string(), kind));
                    }
                }
            }
            None
        }
        "swift" => {
            if tokens.iter().any(|x| x.1 == "func") {
                return after_keyword(tokens, "func").map(|n| (n.to_string(), "function"));
            }
            for (kw, kind) in [
                ("class", "class"),
                ("struct", "struct"),
                ("enum", "enum"),
                ("protocol", "protocol"),
                ("extension", "extension"),
                ("actor", "class"),
            ] {
                if tokens.iter().any(|x| x.1 == kw) {
                    if let Some(n) = after_keyword(tokens, kw) {
                        return Some((n.to_string(), kind));
                    }
                }
            }
            None
        }
        "go" => {
            if first == "func" {
                // func Nome( ou func (r T) Nome(
                if let Some(paren) = clean.find('(') {
                    let before = &clean[..paren];
                    let bt = idents(before);
                    if let Some((_, name)) = bt.last() {
                        if name != "func" {
                            return Some((name.clone(), "function"));
                        }
                    }
                    // receptor: procura o próximo identificador depois do ')'
                    if let Some(close) = clean.find(')') {
                        let after = idents(&clean[close + 1..]);
                        if let Some((_, name)) = after.first() {
                            return Some((name.clone(), "method"));
                        }
                    }
                }
                return None;
            }
            if first == "type" {
                if let Some(n) = tokens.get(1).map(|x| x.1.as_str()) {
                    let kind = if tokens.iter().any(|x| x.1 == "interface") {
                        "interface"
                    } else {
                        "struct"
                    };
                    return Some((n.to_string(), kind));
                }
            }
            None
        }
        "javascript" | "typescript" => {
            if tokens.iter().any(|x| x.1 == "function") {
                if let Some(n) = after_keyword(tokens, "function") {
                    return Some((n.to_string(), "function"));
                }
            }
            for (kw, kind) in [
                ("class", "class"),
                ("interface", "interface"),
                ("enum", "enum"),
                ("type", "type"),
            ] {
                if tokens.iter().any(|x| x.1 == kw) {
                    if let Some(n) = after_keyword(tokens, kw) {
                        // "type" só conta em TS e com '=' depois
                        if kw == "type" && !(lang == "typescript" && clean.contains('=')) {
                            continue;
                        }
                        return Some((n.to_string(), kind));
                    }
                }
            }
            // const nome = (...) => / const nome = function
            if matches!(first, "const" | "let" | "var")
                && clean.contains('=')
                && (clean.contains("=>") || clean.contains("function"))
            {
                if let Some(n) = tokens.get(1).map(|x| x.1.as_str()) {
                    if !KEYWORDS.contains(&n) {
                        return Some((n.to_string(), "function"));
                    }
                }
            }
            // método: nome(args) { no início (com indentação), sem '=' antes
            method_shorthand(clean, tokens)
        }
        "java" => {
            for (kw, kind) in [
                ("class", "class"),
                ("interface", "interface"),
                ("enum", "enum"),
                ("record", "class"),
            ] {
                if tokens.iter().any(|x| x.1 == kw) {
                    if let Some(n) = after_keyword(tokens, kw) {
                        return Some((n.to_string(), kind));
                    }
                }
            }
            java_method(clean, tokens)
        }
        "c" | "cpp" => {
            for (kw, kind) in [("class", "class"), ("struct", "struct"), ("enum", "enum"), ("namespace", "module")] {
                if tokens.iter().any(|x| x.1 == kw) {
                    if let Some(n) = after_keyword(tokens, kw) {
                        return Some((n.to_string(), kind));
                    }
                }
            }
            c_function(clean, tokens)
        }
        _ => None,
    }
}

/// `nome(args) {` ou `async nome(args) {` — método JS/TS.
fn method_shorthand(clean: &str, _tokens: &[(usize, String)]) -> Option<(String, &'static str)> {
    let t = clean.trim();
    if !t.ends_with('{') || t.contains('=') || t.contains(';') {
        return None;
    }
    let paren = t.find('(')?;
    let before = idents(&t[..paren]);
    let (name, prev_ok) = match before.len() {
        1 => (before[0].1.clone(), true),
        2 => (
            before[1].1.clone(),
            matches!(before[0].1.as_str(), "async" | "static" | "get" | "set" | "public" | "private" | "protected" | "override" | "readonly"),
        ),
        _ => return None,
    };
    if prev_ok && !KEYWORDS.contains(&name.as_str()) && name != "constructor" {
        Some((name, "method"))
    } else if name == "constructor" {
        Some((name, "constructor"))
    } else {
        None
    }
}

/// Método Java: `modificadores Tipo nome(args) {` (ou `;` em interface/abstrato).
fn java_method(clean: &str, tokens: &[(usize, String)]) -> Option<(String, &'static str)> {
    let t = clean.trim();
    if !(t.ends_with('{') || t.ends_with(';')) || t.contains('=') {
        return None;
    }
    let paren = t.find('(')?;
    let before = idents(&t[..paren]);
    if before.len() < 2 {
        return None;
    }
    let name = before.last()?.1.clone();
    if KEYWORDS.contains(&name.as_str()) {
        return None;
    }
    // linha de chamada comum tem '.' antes do nome ou começa com return/new
    let first = tokens.first().map(|x| x.1.as_str()).unwrap_or("");
    if matches!(first, "return" | "new" | "throw" | "case") {
        return None;
    }
    let name_pos = before.last()?.0;
    if t[..name_pos].trim_end().ends_with('.') {
        return None;
    }
    Some((name, "method"))
}

/// Função C/C++: `tipo nome(args) {` na coluna 0 ou com indentação leve.
fn c_function(clean: &str, _tokens: &[(usize, String)]) -> Option<(String, &'static str)> {
    let t = clean.trim();
    if !t.ends_with('{') || t.contains('=') || t.contains(';') {
        return None;
    }
    let paren = t.find('(')?;
    let before = idents(&t[..paren]);
    if before.len() < 2 {
        return None;
    }
    let name = before.last()?.1.clone();
    if KEYWORDS.contains(&name.as_str()) {
        return None;
    }
    let first = before.first()?.1.as_str();
    if matches!(first, "if" | "for" | "while" | "switch" | "return") {
        return None;
    }
    Some((name, "function"))
}

fn import_target(lang: &str, raw: &str) -> Option<String> {
    let t = raw.trim();
    match lang {
        "python" => {
            if let Some(rest) = t.strip_prefix("from ") {
                let m = rest.split_whitespace().next()?;
                return Some(m.to_string());
            }
            if let Some(rest) = t.strip_prefix("import ") {
                let m = rest.split(|c: char| c == ' ' || c == ',').next()?;
                return Some(m.to_string());
            }
            None
        }
        "javascript" | "typescript" => {
            // from 'x' / import 'x' / require('x')
            for marker in ["from ", "import ", "require("] {
                if let Some(pos) = t.find(marker) {
                    let rest = &t[pos + marker.len()..];
                    if let Some(q) = rest.find(['\'', '"']) {
                        let after = &rest[q + 1..];
                        if let Some(end) = after.find(['\'', '"']) {
                            return Some(after[..end].to_string());
                        }
                    }
                }
            }
            None
        }
        "rust" => {
            if let Some(rest) = t.strip_prefix("use ") {
                let m = rest.trim_end_matches(';').trim();
                let m = m.split('{').next().unwrap_or(m).trim().trim_end_matches("::");
                if !m.is_empty() {
                    return Some(m.to_string());
                }
            }
            if let Some(rest) = t.strip_prefix("mod ") {
                let m = rest.trim_end_matches(';').trim();
                if !m.is_empty() && !m.contains('{') {
                    return Some(m.to_string());
                }
            }
            None
        }
        "kotlin" | "java" | "swift" | "go" => {
            if let Some(rest) = t.strip_prefix("import ") {
                let rest = rest.trim().trim_matches('"').trim_end_matches(';');
                // go: import alias "path"
                let m = rest.split_whitespace().last().unwrap_or(rest).trim_matches('"');
                if !m.is_empty() {
                    return Some(m.to_string());
                }
            }
            None
        }
        "c" | "cpp" => {
            if let Some(rest) = t.strip_prefix("#include") {
                let rest = rest.trim();
                let rest = rest.trim_start_matches(['<', '"']);
                let end = rest.find(['>', '"']).unwrap_or(rest.len());
                return Some(rest[..end].to_string());
            }
            None
        }
        _ => None,
    }
}

pub struct Parsed {
    pub symbols: Vec<Symbol>,
    pub calls: Vec<Call>,
    pub imports: Vec<Import>,
    pub lines: usize,
}

struct Frame {
    name: String,
    start_depth: i64, // profundidade de chaves antes da linha da definição
    indent: usize,
    line: usize,
}

pub fn parse_file(path: &str, lang: &str, content: &str) -> Parsed {
    let mut symbols = Vec::new();
    let mut calls = Vec::new();
    let mut imports = Vec::new();
    let mut in_block = false;
    let mut in_docstring: Option<&str> = None;
    let mut depth: i64 = 0;
    let mut stack: Vec<Frame> = Vec::new();
    let mut line_no = 0usize;

    for raw in content.lines() {
        line_no += 1;
        // docstring Python / raw string Kotlin: texto, não código —
        // sem isto, palavras seguidas de "(" viram chamadas falsas.
        if matches!(lang, "python" | "kotlin") {
            if let Some(delim) = in_docstring {
                if raw.contains(delim) {
                    in_docstring = None;
                }
                continue;
            }
            let t = raw.trim_start();
            for delim in ["\"\"\"", "'''"] {
                if t.starts_with(delim) {
                    if t[delim.len()..].contains(delim) {
                        // abre e fecha na mesma linha: ignora a linha
                        in_docstring = Some("");
                    } else {
                        in_docstring = Some(delim);
                    }
                    break;
                }
            }
            if in_docstring == Some("") {
                in_docstring = None;
                continue;
            }
            if in_docstring.is_some() {
                continue;
            }
        }
        if let Some(target) = import_target(lang, raw) {
            imports.push(Import {
                file: path.to_string(),
                target,
                resolved: None,
                line: line_no,
            });
        }
        let clean = clean_line(raw, lang, &mut in_block);
        let indent = raw.len() - raw.trim_start().len();
        // fecha frames que já saíram de escopo
        while let Some(top) = stack.last() {
            let closed = if lang == "python" {
                !clean.trim().is_empty() && indent <= top.indent && line_no > top.line
            } else {
                depth <= top.start_depth && line_no > top.line && !clean.trim().is_empty()
            };
            if closed {
                stack.pop();
            } else {
                break;
            }
        }
        let tokens = idents(&clean);
        let def = definition(lang, &clean, &tokens);
        let caller = stack.last().map(|f| f.name.clone()).unwrap_or_default();

        // chamadas: identificador seguido de '('
        let bytes = clean.as_bytes();
        for (pos, name) in &tokens {
            if KEYWORDS.contains(&name.as_str()) {
                continue;
            }
            let after = pos + name.len();
            let mut j = after;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'(' {
                continue;
            }
            // a própria definição não é chamada
            if let Some((dname, _)) = &def {
                if dname == name {
                    continue;
                }
            }
            // macro Rust nome!(...) conta como chamada também
            calls.push(Call {
                caller: caller.clone(),
                caller_file: path.to_string(),
                callee: name.clone(),
                file: path.to_string(),
                line: line_no,
            });
        }

        if let Some((name, kind)) = def {
            symbols.push(Symbol {
                name: name.clone(),
                kind: kind.to_string(),
                file: path.to_string(),
                line: line_no,
                signature: signature(raw),
            });
            if matches!(kind, "function" | "method" | "constructor") {
                stack.push(Frame {
                    name,
                    start_depth: depth,
                    indent,
                    line: line_no,
                });
            }
        }
        depth += clean.matches('{').count() as i64;
        depth -= clean.matches('}').count() as i64;
        if depth < 0 {
            depth = 0;
        }
    }

    Parsed {
        symbols,
        calls,
        imports,
        lines: line_no,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python() {
        let p = parse_file(
            "a.py",
            "python",
            "import os\nfrom pkg.mod import coisa\n\ndef soma(a, b):\n    \"\"\"Doc com falsa( chamada.\n    outra_falsa( aqui.\n    \"\"\"\n    return ajuda(a) + b  # soma( nao conta\n\nclass Foo:\n    def metodo(self):\n        soma(1, 2)\n",
        );
        let names: Vec<&str> = p.symbols.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["soma", "Foo", "metodo"]);
        assert_eq!(p.imports.len(), 2);
        assert!(p.calls.iter().any(|c| c.caller == "soma" && c.callee == "ajuda"));
        assert!(p.calls.iter().any(|c| c.caller == "metodo" && c.callee == "soma"));
        assert!(!p.calls.iter().any(|c| c.callee == "soma" && c.line == 5));
        assert!(!p.calls.iter().any(|c| c.callee.contains("falsa")));
    }

    #[test]
    fn kotlin_e_java() {
        let p = parse_file(
            "A.kt",
            "kotlin",
            "import com.exemplo.Coisa\nclass Tela {\n    fun abrir(id: Int) {\n        carregar(id)\n    }\n    private fun carregar(id: Int) {}\n}\n",
        );
        let names: Vec<&str> = p.symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Tela") && names.contains(&"abrir") && names.contains(&"carregar"));
        assert!(p.calls.iter().any(|c| c.caller == "abrir" && c.callee == "carregar"));

        let j = parse_file(
            "A.java",
            "java",
            "import java.util.List;\npublic class A {\n    public int soma(int a) {\n        return ajuda(a);\n    }\n}\n",
        );
        assert!(j.symbols.iter().any(|s| s.name == "soma" && s.kind == "method"));
        assert!(j.calls.iter().any(|c| c.caller == "soma" && c.callee == "ajuda"));
    }

    #[test]
    fn rust_ts_swift_go() {
        let r = parse_file("m.rs", "rust", "use std::fmt;\npub fn roda() { ajuda(); }\nstruct Coisa;\n");
        assert!(r.symbols.iter().any(|s| s.name == "roda"));
        assert!(r.calls.iter().any(|c| c.callee == "ajuda"));

        let t = parse_file(
            "a.ts",
            "typescript",
            "import { x } from './util';\nexport function busca(q: string) { return filtra(q); }\nconst dobra = (n: number) => n * 2;\ninterface Item { id: number }\n",
        );
        let names: Vec<&str> = t.symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"busca") && names.contains(&"dobra") && names.contains(&"Item"));
        assert_eq!(t.imports[0].target, "./util");

        let s = parse_file("A.swift", "swift", "import Foundation\nstruct Tela {\n    func abrir() { carregar() }\n}\n");
        assert!(s.symbols.iter().any(|x| x.name == "abrir"));

        let g = parse_file("a.go", "go", "package a\nfunc Roda() { Ajuda() }\ntype Coisa struct{}\n");
        assert!(g.symbols.iter().any(|x| x.name == "Roda"));
        assert!(g.symbols.iter().any(|x| x.name == "Coisa"));
    }

    #[test]
    fn entrada_hostil_nao_panica() {
        let lixo = "(((\n\"string sem fechar\n/* bloco\nfun (((\n".repeat(200);
        let p = parse_file("x.kt", "kotlin", &lixo);
        assert!(p.lines > 0);
        let bin = "\u{0}\u{1}\u{2} def foo(:\n";
        let _ = parse_file("x.py", "python", bin);
    }
}
