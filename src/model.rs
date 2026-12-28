//! Modelo do índice e (de)serialização em JSON próprio.

use crate::json::{parse, Value};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileInfo {
    pub path: String,
    pub lang: String,
    pub lines: usize,
    pub bytes: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: String, // function|method|class|struct|enum|interface|trait|type|object|protocol|module|constructor
    pub file: String,
    pub line: usize,
    pub signature: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Call {
    pub caller: String, // nome do símbolo que contém a chamada (heurística) ou "" se fora de função
    pub caller_file: String,
    pub callee: String,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Import {
    pub file: String,
    pub target: String,          // como escrito no código
    pub resolved: Option<String>, // arquivo do projeto, quando resolvido
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    pub repo: String,   // "owner/repo" ou rótulo local
    pub branch: String,
    pub sha: String,    // commit indexado ("" se local sem git)
    pub source: String, // "github" | "local"
    pub indexed_at_unix: u64,
    pub files: Vec<FileInfo>,
    pub symbols: Vec<Symbol>,
    pub calls: Vec<Call>,
    pub imports: Vec<Import>,
}

impl Index {
    pub fn to_json(&self) -> Value {
        Value::obj(vec![
            ("format", Value::n(1)),
            ("repo", Value::s(&self.repo)),
            ("branch", Value::s(&self.branch)),
            ("sha", Value::s(&self.sha)),
            ("source", Value::s(&self.source)),
            ("indexed_at_unix", Value::Num(self.indexed_at_unix as f64)),
            (
                "files",
                Value::Arr(
                    self.files
                        .iter()
                        .map(|f| {
                            Value::obj(vec![
                                ("path", Value::s(&f.path)),
                                ("lang", Value::s(&f.lang)),
                                ("lines", Value::n(f.lines)),
                                ("bytes", Value::n(f.bytes)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "symbols",
                Value::Arr(
                    self.symbols
                        .iter()
                        .map(|s| {
                            Value::obj(vec![
                                ("name", Value::s(&s.name)),
                                ("kind", Value::s(&s.kind)),
                                ("file", Value::s(&s.file)),
                                ("line", Value::n(s.line)),
                                ("signature", Value::s(&s.signature)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "calls",
                Value::Arr(
                    self.calls
                        .iter()
                        .map(|c| {
                            Value::obj(vec![
                                ("caller", Value::s(&c.caller)),
                                ("caller_file", Value::s(&c.caller_file)),
                                ("callee", Value::s(&c.callee)),
                                ("file", Value::s(&c.file)),
                                ("line", Value::n(c.line)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "imports",
                Value::Arr(
                    self.imports
                        .iter()
                        .map(|i| {
                            let mut pairs = vec![
                                ("file", Value::s(&i.file)),
                                ("target", Value::s(&i.target)),
                                ("line", Value::n(i.line)),
                            ];
                            if let Some(r) = &i.resolved {
                                pairs.push(("resolved", Value::s(r)));
                            }
                            Value::obj(pairs)
                        })
                        .collect(),
                ),
            ),
        ])
    }

    pub fn from_json(txt: &str) -> Result<Index, String> {
        let v = parse(txt)?;
        let get_s = |o: &Value, k: &str| -> String {
            o.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
        };
        let get_n = |o: &Value, k: &str| -> usize {
            o.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as usize
        };
        let mut idx = Index {
            repo: get_s(&v, "repo"),
            branch: get_s(&v, "branch"),
            sha: get_s(&v, "sha"),
            source: get_s(&v, "source"),
            indexed_at_unix: v.get("indexed_at_unix").and_then(|x| x.as_u64()).unwrap_or(0),
            ..Default::default()
        };
        if let Some(arr) = v.get("files").and_then(|x| x.as_arr()) {
            for f in arr {
                idx.files.push(FileInfo {
                    path: get_s(f, "path"),
                    lang: get_s(f, "lang"),
                    lines: get_n(f, "lines"),
                    bytes: get_n(f, "bytes"),
                });
            }
        }
        if let Some(arr) = v.get("symbols").and_then(|x| x.as_arr()) {
            for s in arr {
                idx.symbols.push(Symbol {
                    name: get_s(s, "name"),
                    kind: get_s(s, "kind"),
                    file: get_s(s, "file"),
                    line: get_n(s, "line"),
                    signature: get_s(s, "signature"),
                });
            }
        }
        if let Some(arr) = v.get("calls").and_then(|x| x.as_arr()) {
            for c in arr {
                idx.calls.push(Call {
                    caller: get_s(c, "caller"),
                    caller_file: get_s(c, "caller_file"),
                    callee: get_s(c, "callee"),
                    file: get_s(c, "file"),
                    line: get_n(c, "line"),
                });
            }
        }
        if let Some(arr) = v.get("imports").and_then(|x| x.as_arr()) {
            for i in arr {
                idx.imports.push(Import {
                    file: get_s(i, "file"),
                    target: get_s(i, "target"),
                    resolved: i.get("resolved").and_then(|x| x.as_str()).map(|s| s.to_string()),
                    line: get_n(i, "line"),
                });
            }
        }
        Ok(idx)
    }

    pub fn save(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("criar pasta do índice: {e}"))?;
            }
        }
        // escrita atômica simples: temporário + rename
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, self.to_json().to_string_compact())
            .map_err(|e| format!("escrever índice: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("mover índice: {e}"))
    }

    pub fn load(path: &std::path::Path) -> Result<Index, String> {
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("índice não encontrado em {}: {e}", path.display()))?;
        if meta.len() > 512 * 1024 * 1024 {
            return Err("índice grande demais (>512 MiB)".into());
        }
        let txt = std::fs::read_to_string(path).map_err(|e| format!("ler índice: {e}"))?;
        Index::from_json(&txt)
    }
}

/// Unix -> "2026-12-28T01:00:00Z" (algoritmo civil, sem crates).
pub fn iso_utc(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let secs = unix % 86_400;
    // Howard Hinnant, civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_767_225_600), "2026-01-01T00:00:00Z");
    }

    #[test]
    fn roundtrip_indice() {
        let mut idx = Index {
            repo: "a/b".into(),
            branch: "main".into(),
            sha: "abc".into(),
            source: "github".into(),
            indexed_at_unix: 10,
            ..Default::default()
        };
        idx.symbols.push(Symbol {
            name: "foo".into(),
            kind: "function".into(),
            file: "x.py".into(),
            line: 3,
            signature: "def foo()".into(),
        });
        let txt = idx.to_json().to_string_compact();
        assert_eq!(Index::from_json(&txt).unwrap(), idx);
    }
}
