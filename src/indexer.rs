//! Construção do índice a partir de uma pasta e consultas sobre o grafo.

use crate::model::{FileInfo, Index};
use crate::parser::{lang_of, parse_file};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_FILES: usize = 20_000;
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 128 * 1024 * 1024;

const SKIP_DIRS: &[&str] = &[
    ".git", "target", "node_modules", "build", ".gradle", "DerivedData", "Pods", "vendor",
    "dist", "out", ".idea", "__pycache__", ".codegraph", ".venv", "venv", ".next", ".cache",
    "coverage", ".terraform",
];

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<PathBuf>, depth: usize) -> Result<(), String> {
    if depth > 64 {
        return Err("pastas fundas demais (>64 níveis)".into());
    }
    if out.len() > MAX_FILES {
        return Err(format!("arquivos demais (>{MAX_FILES})"));
    }
    let entries = std::fs::read_dir(dir).map_err(|e| format!("ler {}: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = Vec::new();
    for e in entries {
        let e = e.map_err(|e| format!("ler diretório: {e}"))?;
        paths.push(e.path());
    }
    paths.sort();
    for path in paths {
        let ft = match std::fs::symlink_metadata(&path) {
            Ok(m) => m.file_type(),
            Err(_) => continue,
        };
        if ft.is_symlink() {
            continue; // nunca segue symlink: evita sair da árvore
        }
        if ft.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if SKIP_DIRS.contains(&name) {
                continue;
            }
            collect(root, &path, out, depth + 1)?;
        } else if ft.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let rel_s = rel.to_string_lossy().replace('\\', "/");
            if lang_of(&rel_s).is_some() {
                out.push(path);
            }
        }
    }
    Ok(())
}

pub fn build_from_dir(
    root: &Path,
    repo: &str,
    branch: &str,
    sha: &str,
    source: &str,
) -> Result<Index, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("pasta {}: {e}", root.display()))?;
    let mut files = Vec::new();
    collect(&root, &root, &mut files, 0)?;
    let mut idx = Index {
        repo: repo.to_string(),
        branch: branch.to_string(),
        sha: sha.to_string(),
        source: source.to_string(),
        indexed_at_unix: now_unix(),
        ..Default::default()
    };
    let mut total: u64 = 0;
    for path in files {
        let meta = match std::fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        total += meta.len();
        if total > MAX_TOTAL_BYTES {
            return Err("código-fonte grande demais para indexar (>128 MiB)".into());
        }
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let lang = match lang_of(&rel) {
            Some(l) => l,
            None => continue,
        };
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        if bytes.contains(&0) {
            continue; // binário disfarçado
        }
        let content = String::from_utf8_lossy(&bytes);
        let parsed = parse_file(&rel, lang, &content);
        idx.files.push(FileInfo {
            path: rel,
            lang: lang.to_string(),
            lines: parsed.lines,
            bytes: bytes.len(),
        });
        idx.symbols.extend(parsed.symbols);
        idx.calls.extend(parsed.calls);
        idx.imports.extend(parsed.imports);
    }
    idx.files.sort_by(|a, b| a.path.cmp(&b.path));
    idx.symbols
        .sort_by(|a, b| (a.file.as_str(), a.line).cmp(&(b.file.as_str(), b.line)));
    resolve_imports(&mut idx);
    Ok(idx)
}

fn stem(path: &str) -> &str {
    let base = path.rsplit('/').next().unwrap_or(path);
    match base.rfind('.') {
        Some(i) if i > 0 => &base[..i],
        _ => base,
    }
}

fn resolve_imports(idx: &mut Index) {
    let paths: Vec<String> = idx.files.iter().map(|f| f.path.clone()).collect();
    let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
    for p in &paths {
        by_stem
            .entry(stem(p).to_lowercase())
            .or_default()
            .push(p.clone());
    }
    for imp in idx.imports.iter_mut() {
        let target = imp.target.trim();
        // relativo JS/TS/C: ./util, ../lib/x, "arquivo.h"
        let mut resolved: Option<String> = None;
        if target.starts_with('.') || target.contains('/') && !target.contains("://") {
            let dir = imp.file.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let joined = normalize(&format!("{dir}/{target}"));
            for p in &paths {
                let p_stem = p.rsplit_once('.').map(|(s, _)| s).unwrap_or(p);
                if *p == joined || p_stem == joined {
                    resolved = Some(p.clone());
                    break;
                }
            }
        }
        if resolved.is_none() {
            // módulo com pontos/dois-pontos: com.exemplo.Coisa, crate::mod::Coisa, pkg.mod
            let norm = target.replace("::", "/").replace('.', "/");
            let last = norm.rsplit('/').next().unwrap_or("").to_lowercase();
            if let Some(cands) = by_stem.get(&last) {
                if cands.len() == 1 {
                    resolved = Some(cands[0].clone());
                } else {
                    // desempata por sufixo de caminho
                    let suffix = norm.to_lowercase();
                    resolved = cands
                        .iter()
                        .find(|p| {
                            let ps = p.rsplit_once('.').map(|(s, _)| s).unwrap_or(p);
                            ps.to_lowercase().ends_with(&suffix)
                        })
                        .cloned();
                }
            }
        }
        imp.resolved = resolved;
    }
}

fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

// ---------- consultas (texto compacto, pensado para agente) ----------

fn clamp_limit(limit: usize) -> usize {
    limit.clamp(1, 200)
}

pub fn status_text(idx: &Index) -> String {
    let mut langs: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &idx.files {
        *langs.entry(f.lang.as_str()).or_default() += 1;
    }
    let lang_txt: Vec<String> = langs.iter().map(|(l, n)| format!("{l}={n}")).collect();
    let resolved = idx.imports.iter().filter(|i| i.resolved.is_some()).count();
    format!(
        "repo: {} (fonte: {})\nbranch: {}\ncommit: {}\nindexado em: {}\narquivos: {} [{}]\nsímbolos: {}\nchamadas: {}\nimports: {} ({} resolvidos para arquivos do projeto)\n",
        idx.repo,
        idx.source,
        if idx.branch.is_empty() { "-" } else { &idx.branch },
        if idx.sha.is_empty() { "-" } else { &idx.sha },
        crate::model::iso_utc(idx.indexed_at_unix),
        idx.files.len(),
        lang_txt.join(", "),
        idx.symbols.len(),
        idx.calls.len(),
        idx.imports.len(),
        resolved
    )
}

pub fn search_text(idx: &Index, query: &str, limit: usize) -> String {
    let limit = clamp_limit(limit);
    let q = query.to_lowercase();
    let mut out = String::new();
    let mut shown = 0;
    for s in &idx.symbols {
        if s.name.to_lowercase().contains(&q) {
            out.push_str(&format!("{} {} — {}:{}\n", s.kind, s.name, s.file, s.line));
            shown += 1;
            if shown >= limit {
                break;
            }
        }
    }
    let mut fshown = 0;
    for f in &idx.files {
        if f.path.to_lowercase().contains(&q) && fshown < 20 {
            out.push_str(&format!("arquivo {} ({} linhas)\n", f.path, f.lines));
            fshown += 1;
        }
    }
    if out.is_empty() {
        out.push_str(&format!("nada encontrado para '{query}'\n"));
    }
    out
}

pub fn callers_text(idx: &Index, name: &str, limit: usize) -> String {
    let limit = clamp_limit(limit);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = String::new();
    for c in &idx.calls {
        if c.callee == name {
            let who = if c.caller.is_empty() {
                "(fora de função)".to_string()
            } else {
                c.caller.clone()
            };
            let line = format!("{who} — {}:{}\n", c.file, c.line);
            if seen.insert(line.clone()) {
                out.push_str(&line);
                if seen.len() >= limit {
                    break;
                }
            }
        }
    }
    if out.is_empty() {
        format!("nenhum chamador encontrado para '{name}' (pode ser chamado dinamicamente ou de fora do repo)\n")
    } else {
        format!("quem chama {name}:\n{out}")
    }
}

pub fn callees_text(idx: &Index, name: &str, limit: usize) -> String {
    let limit = clamp_limit(limit);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for c in &idx.calls {
        if c.caller == name {
            seen.insert(c.callee.clone());
        }
    }
    if seen.is_empty() {
        return format!("'{name}' não chama nada que o mapa tenha visto\n");
    }
    let list: Vec<String> = seen.into_iter().take(limit).collect();
    format!("{name} chama: {}\n", list.join(", "))
}

pub fn impact_text(idx: &Index, name: &str, depth: usize) -> String {
    let depth = depth.clamp(1, 6);
    // grafo reverso: callee -> callers
    let mut reverse: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for c in &idx.calls {
        if !c.caller.is_empty() {
            reverse.entry(c.callee.as_str()).or_default().insert(c.caller.as_str());
        }
    }
    let mut visited: HashSet<String> = HashSet::new();
    visited.insert(name.to_string());
    let mut frontier: VecDeque<(String, usize)> = VecDeque::new();
    frontier.push_back((name.to_string(), 0));
    let mut by_level: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    while let Some((cur, d)) = frontier.pop_front() {
        if d >= depth {
            continue;
        }
        if let Some(callers) = reverse.get(cur.as_str()) {
            for caller in callers {
                if visited.insert(caller.to_string()) {
                    by_level.entry(d + 1).or_default().insert(caller.to_string());
                    frontier.push_back((caller.to_string(), d + 1));
                }
            }
        }
    }
    if by_level.is_empty() {
        return format!("impacto de {name}: nenhum chamador no mapa\n");
    }
    let mut out = format!("impacto de mudar {name} (quem depende, por distância):\n");
    for (level, names) in by_level {
        let list: Vec<String> = names.into_iter().take(60).collect();
        out.push_str(&format!("  nível {level}: {}\n", list.join(", ")));
    }
    out
}

pub fn files_text(idx: &Index, filter: &str, limit: usize) -> String {
    let limit = clamp_limit(limit);
    let q = filter.to_lowercase();
    let mut out = String::new();
    let mut shown = 0;
    let mut sym_count: HashMap<&str, usize> = HashMap::new();
    for s in &idx.symbols {
        *sym_count.entry(s.file.as_str()).or_default() += 1;
    }
    for f in &idx.files {
        if q.is_empty() || f.path.to_lowercase().contains(&q) {
            let syms = sym_count.get(f.path.as_str()).copied().unwrap_or(0);
            out.push_str(&format!("{} [{}] {} linhas, {} símbolos\n", f.path, f.lang, f.lines, syms));
            shown += 1;
            if shown >= limit {
                break;
            }
        }
    }
    if out.is_empty() {
        out.push_str("nenhum arquivo casa com o filtro\n");
    }
    out
}

pub fn explore_text(idx: &Index, query: &str, limit: usize) -> String {
    let limit = clamp_limit(limit).min(12);
    let mut terms: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() >= 3)
        .map(|t| t.to_lowercase())
        .collect();
    // sinônimos PT→EN dos termos mais comuns: a pergunta vem em português,
    // os identificadores costumam estar em inglês.
    const SINONIMOS: &[(&str, &str)] = &[
        ("revogar", "revoke"), ("dispositivo", "device"), ("pareamento", "pair"),
        ("parear", "pair"), ("histórico", "history"), ("historico", "history"),
        ("arquivo", "file"), ("usuário", "user"), ("usuario", "user"),
        ("senha", "password"), ("tela", "screen"), ("busca", "search"),
        ("buscar", "search"), ("salvar", "save"), ("apagar", "delete"),
        ("excluir", "delete"), ("criar", "create"), ("atualizar", "update"),
        ("enviar", "send"), ("receber", "receive"), ("conexão", "connect"),
        ("conexao", "connect"), ("configuração", "config"), ("configuracao", "config"),
        ("erro", "error"), ("notificação", "notification"), ("notificacao", "notification"),
        ("área", "clipboard"), ("transferência", "clipboard"), ("transferencia", "clipboard"),
        ("autenticação", "auth"), ("autenticacao", "auth"), ("permissão", "permission"),
        ("permissao", "permission"), ("banco", "store"), ("dados", "data"),
        ("rede", "network"), ("imagem", "image"), ("foto", "photo"),
        ("mensagem", "message"), ("lista", "list"), ("início", "start"),
        ("inicio", "start"), ("parar", "stop"), ("abrir", "open"),
        ("fechar", "close"), ("carregar", "load"), ("baixar", "download"),
    ];
    let extras: Vec<String> = terms
        .iter()
        .filter_map(|t| {
            SINONIMOS
                .iter()
                .find(|(pt, _)| pt == t)
                .map(|(_, en)| en.to_string())
        })
        .collect();
    terms.extend(extras);
    if terms.is_empty() {
        return "consulta curta demais; use termos com 3+ letras\n".into();
    }
    let mut scored: Vec<(i64, usize)> = Vec::new(); // (score, índice do símbolo)
    for (i, s) in idx.symbols.iter().enumerate() {
        let name = s.name.to_lowercase();
        let sig = s.signature.to_lowercase();
        let file = s.file.to_lowercase();
        let mut score: i64 = 0;
        for t in &terms {
            if name == *t {
                score += 10;
            } else if name.contains(t.as_str()) {
                score += 5;
            }
            if sig.contains(t.as_str()) {
                score += 1;
            }
            if file.contains(t.as_str()) {
                score += 1;
            }
        }
        if score > 0 {
            scored.push((score, i));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    if scored.is_empty() {
        return format!("nada no mapa casa com '{query}'. Tente search com outro termo.\n");
    }
    let mut out = format!("mapa de {} @ {} — consulta: {query}\n", idx.repo, short_sha(&idx.sha));
    for (_, i) in scored.iter().take(limit) {
        let s = &idx.symbols[*i];
        out.push_str(&format!("\n{} {} — {}:{}\n  {}\n", s.kind, s.name, s.file, s.line, s.signature));
        // quem chama (até 8)
        let mut callers: BTreeSet<String> = BTreeSet::new();
        for c in &idx.calls {
            if c.callee == s.name && !c.caller.is_empty() {
                callers.insert(format!("{} ({}:{})", c.caller, c.file, c.line));
            }
        }
        if !callers.is_empty() {
            let list: Vec<String> = callers.into_iter().take(8).collect();
            out.push_str(&format!("  chamado por: {}\n", list.join("; ")));
        }
        // o que chama (se for função/método neste arquivo)
        let mut callees: BTreeSet<String> = BTreeSet::new();
        for c in &idx.calls {
            if c.caller == s.name && c.caller_file == s.file {
                callees.insert(c.callee.clone());
            }
        }
        if !callees.is_empty() {
            let list: Vec<String> = callees.into_iter().take(20).collect();
            out.push_str(&format!("  chama: {}\n", list.join(", ")));
        }
    }
    out
}

pub fn short_sha(sha: &str) -> String {
    if sha.len() > 10 {
        sha[..10].to_string()
    } else if sha.is_empty() {
        "-".into()
    } else {
        sha.to_string()
    }
}

pub fn export_markdown(idx: &Index) -> String {
    let mut out = format!(
        "# Mapa de código — {}\n\n- branch: {}\n- commit: {}\n- indexado em: {}\n- arquivos: {} · símbolos: {} · chamadas: {}\n\n",
        idx.repo,
        idx.branch,
        idx.sha,
        crate::model::iso_utc(idx.indexed_at_unix),
        idx.files.len(),
        idx.symbols.len(),
        idx.calls.len()
    );
    let mut by_file: BTreeMap<&str, Vec<&crate::model::Symbol>> = BTreeMap::new();
    for s in &idx.symbols {
        by_file.entry(s.file.as_str()).or_default().push(s);
    }
    out.push_str("## Símbolos por arquivo\n\n");
    for (file, syms) in &by_file {
        out.push_str(&format!("### {file}\n\n"));
        for s in syms {
            out.push_str(&format!("- `{}` {} (linha {})\n", s.kind, s.name, s.line));
        }
        out.push('\n');
    }
    out.push_str("## Dependências entre arquivos (imports resolvidos)\n\n");
    let mut edges: BTreeSet<String> = BTreeSet::new();
    for i in &idx.imports {
        if let Some(r) = &i.resolved {
            edges.insert(format!("- {} → {}", i.file, r));
        }
    }
    if edges.is_empty() {
        out.push_str("(nenhuma resolvida)\n");
    } else {
        for e in edges {
            out.push_str(&e);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Index {
        let dir = std::env::temp_dir().join(format!("mapa-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/util.py"),
            "def ajuda(x):\n    return x + 1\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/main.py"),
            "from src.util import ajuda\n\ndef roda():\n    return ajuda(1)\n\ndef topo():\n    return roda()\n\ndef revoke_device():\n    return True\n",
        )
        .unwrap();
        let idx = build_from_dir(&dir, "teste", "", "", "local").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        idx
    }

    #[test]
    fn indice_e_consultas() {
        let idx = fixture();
        assert_eq!(idx.files.len(), 2);
        assert!(idx.symbols.iter().any(|s| s.name == "ajuda"));
        assert!(callers_text(&idx, "ajuda", 10).contains("roda"));
        assert!(callees_text(&idx, "roda", 10).contains("ajuda"));
        let imp = impact_text(&idx, "ajuda", 3);
        assert!(imp.contains("roda") && imp.contains("topo"));
        assert!(explore_text(&idx, "ajuda", 5).contains("util.py"));
        // pergunta em português casa com identificador em inglês via sinônimo
        assert!(explore_text(&idx, "revogar dispositivo", 5).contains("revoke_device"));
        assert!(search_text(&idx, "rod", 5).contains("roda"));
        assert!(export_markdown(&idx).contains("ajuda"));
    }
}
