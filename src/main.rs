//! mapa — mapa de código para agentes de IA (CLI + servidor MCP).
//! Código próprio, só biblioteca padrão do Rust.

mod github;
mod indexer;
mod json;
mod model;
mod parser;
mod server;

use indexer::{
    build_from_dir, callees_text, callers_text, explore_text, export_markdown, files_text,
    impact_text, search_text, status_text,
};
use model::Index;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

const HELP: &str = "\
mapa — mapa de código para agentes de IA

USO:
  mapa index-github <owner/repo> [--branch main] [--out indice.json] [--token-env GITHUB_TOKEN]
  mapa index-local <pasta> [--repo rotulo] [--out indice.json]
  mapa update [--index indice.json] [--check] [--token-env GITHUB_TOKEN]
  mapa status|files [filtro] [--index indice.json] [--limit N]
  mapa search|explore <consulta...> [--index indice.json] [--limit N]
  mapa callers|callees <nome> [--index indice.json] [--limit N]
  mapa impact <nome> [--index indice.json] [--depth N]
  mapa export [--index indice.json] [--format md|json] [--out arquivo]
  mapa serve-stdio [--index indice.json]
  mapa serve-http [--index indice.json] [--bind 127.0.0.1:8765] [--poll-seconds N] [--token-env GITHUB_TOKEN]
  mapa version

AMBIENTE:
  MAPA_INDEX   caminho padrão do índice (senão ./mapa-index.json)
  MAPA_TOKEN   token do servidor HTTP (obrigatório fora de loopback)
  GITHUB_TOKEN token do GitHub para repositório privado (nome configurável)

O índice guarda repo, branch e commit. `update` confere o GitHub e só
reindexa se o commit mudou. No serve-http, --poll-seconds faz isso sozinho.
";

struct Args {
    pos: Vec<String>,
    flags: std::collections::HashMap<String, String>,
    switches: std::collections::HashSet<String>,
}

fn parse_args(raw: &[String]) -> Result<Args, String> {
    let mut pos = Vec::new();
    let mut flags = std::collections::HashMap::new();
    let mut switches = std::collections::HashSet::new();
    let mut i = 0;
    while i < raw.len() {
        let a = &raw[i];
        if let Some(flag) = a.strip_prefix("--") {
            const KNOWN: &[&str] = &[
                "branch", "out", "index", "limit", "depth", "format", "bind",
                "poll-seconds", "token-env", "repo", "check", "help",
            ];
            if !KNOWN.contains(&flag) {
                return Err(format!("flag desconhecida: --{flag}"));
            }
            if matches!(flag, "check" | "help") {
                switches.insert(flag.to_string());
            } else {
                let v = raw
                    .get(i + 1)
                    .ok_or_else(|| format!("flag --{flag} precisa de valor"))?;
                flags.insert(flag.to_string(), v.clone());
                i += 1;
            }
        } else {
            pos.push(a.clone());
        }
        i += 1;
    }
    Ok(Args {
        pos,
        flags,
        switches,
    })
}

impl Args {
    fn flag(&self, name: &str, default: &str) -> String {
        self.flags
            .get(name)
            .cloned()
            .unwrap_or_else(|| default.to_string())
    }
    fn num(&self, name: &str, default: usize) -> usize {
        self.flags
            .get(name)
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }
    fn index_path(&self) -> PathBuf {
        if let Some(p) = self.flags.get("index") {
            return PathBuf::from(p);
        }
        if let Ok(p) = std::env::var("MAPA_INDEX") {
            if !p.is_empty() {
                return PathBuf::from(p);
            }
        }
        PathBuf::from("mapa-index.json")
    }
    fn token(&self) -> Result<Option<String>, String> {
        let name = self.flag("token-env", "GITHUB_TOKEN");
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(format!("nome de variável de ambiente inválido: {name}"));
        }
        Ok(std::env::var(&name).ok().filter(|t| !t.is_empty()))
    }
}

fn load(args: &Args) -> Result<Index, String> {
    Index::load(&args.index_path())
}

fn print_index_summary(idx: &Index, out: &PathBuf, started: std::time::Instant) {
    eprintln!(
        "indexado: {} @ {} — {} arquivos, {} símbolos, {} chamadas em {:.2}s → {}",
        idx.repo,
        indexer::short_sha(&idx.sha),
        idx.files.len(),
        idx.symbols.len(),
        idx.calls.len(),
        started.elapsed().as_secs_f64(),
        out.display()
    );
}

fn cmd_update(args: &Args) -> Result<(), String> {
    let path = args.index_path();
    let idx = Index::load(&path)?;
    if idx.source != "github" {
        return Err("update só vale para índice vindo do GitHub (use index-local de novo)".into());
    }
    let (owner, repo) = github::parse_owner_repo(&idx.repo)?;
    let branch = if idx.branch.is_empty() { "main" } else { &idx.branch };
    let token = args.token()?;
    let latest = github::latest_sha(&owner, &repo, branch, token.as_deref())?;
    if latest == idx.sha {
        println!("atualizado: {} continua em {}", idx.repo, indexer::short_sha(&latest));
        return Ok(());
    }
    println!(
        "commit novo: {} → {}",
        indexer::short_sha(&idx.sha),
        indexer::short_sha(&latest)
    );
    if args.switches.contains("check") {
        println!("(--check: não reindexei)");
        return Ok(());
    }
    let started = std::time::Instant::now();
    let novo = github::index_github_at(&owner, &repo, branch, &latest, token.as_deref())?;
    novo.save(&path)?;
    print_index_summary(&novo, &path, started);
    Ok(())
}

fn spawn_poller(shared: server::Shared, index_path: PathBuf, poll_seconds: u64, token_env: String) {
    if poll_seconds == 0 {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(poll_seconds.max(30)));
        let (repo, branch, sha) = {
            let idx = match shared.read() {
                Ok(i) => i,
                Err(_) => continue,
            };
            if idx.source != "github" {
                return;
            }
            (idx.repo.clone(), idx.branch.clone(), idx.sha.clone())
        };
        let (owner, repo_name) = match github::parse_owner_repo(&repo) {
            Ok(v) => v,
            Err(_) => return,
        };
        let branch = if branch.is_empty() { "main".to_string() } else { branch };
        let token = std::env::var(&token_env).ok().filter(|t| !t.is_empty());
        match github::latest_sha(&owner, &repo_name, &branch, token.as_deref()) {
            Ok(latest) if latest != sha => {
                eprintln!(
                    "mapa: commit novo em {repo} ({} → {}), reindexando…",
                    indexer::short_sha(&sha),
                    indexer::short_sha(&latest)
                );
                match github::index_github_at(&owner, &repo_name, &branch, &latest, token.as_deref()) {
                    Ok(novo) => {
                        if let Err(e) = novo.save(&index_path) {
                            eprintln!("mapa: salvar índice atualizado: {e}");
                        }
                        if let Ok(mut slot) = shared.write() {
                            *slot = novo;
                        }
                        eprintln!("mapa: índice atualizado para {}", indexer::short_sha(&latest));
                    }
                    Err(e) => eprintln!("mapa: reindexar falhou: {e}"),
                }
            }
            Ok(_) => {}
            Err(e) => eprintln!("mapa: conferir GitHub falhou: {e}"),
        }
    });
}

fn run() -> Result<(), String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let cmd = raw.first().map(|s| s.as_str()).unwrap_or("help");
    let args = parse_args(&raw[1.min(raw.len())..])?;
    match cmd {
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(())
        }
        "version" | "--version" => {
            println!("mapa {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "index-github" => {
            let spec = args.pos.first().ok_or("uso: mapa index-github <owner/repo>")?;
            let (owner, repo) = github::parse_owner_repo(spec)?;
            let branch = args.flag("branch", "main");
            if !github::valid_branch(&branch) {
                return Err(format!("branch inválida: {branch}"));
            }
            let out = PathBuf::from(args.flag("out", "mapa-index.json"));
            let token = args.token()?;
            let started = std::time::Instant::now();
            let idx = github::index_github(&owner, &repo, &branch, token.as_deref())?;
            idx.save(&out)?;
            print_index_summary(&idx, &out, started);
            Ok(())
        }
        "index-local" => {
            let dir = args.pos.first().ok_or("uso: mapa index-local <pasta>")?;
            let out = PathBuf::from(args.flag("out", "mapa-index.json"));
            let label = args.flag("repo", dir);
            let started = std::time::Instant::now();
            let idx = build_from_dir(std::path::Path::new(dir), &label, "", "", "local")?;
            idx.save(&out)?;
            print_index_summary(&idx, &out, started);
            Ok(())
        }
        "update" => cmd_update(&args),
        "status" => {
            print!("{}", status_text(&load(&args)?));
            Ok(())
        }
        "search" => {
            let q = args.pos.join(" ");
            if q.is_empty() {
                return Err("uso: mapa search <consulta>".into());
            }
            print!("{}", search_text(&load(&args)?, &q, args.num("limit", 50)));
            Ok(())
        }
        "explore" => {
            let q = args.pos.join(" ");
            if q.is_empty() {
                return Err("uso: mapa explore <consulta...>".into());
            }
            print!("{}", explore_text(&load(&args)?, &q, args.num("limit", 8)));
            Ok(())
        }
        "callers" => {
            let name = args.pos.first().ok_or("uso: mapa callers <nome>")?;
            print!("{}", callers_text(&load(&args)?, name, args.num("limit", 50)));
            Ok(())
        }
        "callees" => {
            let name = args.pos.first().ok_or("uso: mapa callees <nome>")?;
            print!("{}", callees_text(&load(&args)?, name, args.num("limit", 50)));
            Ok(())
        }
        "impact" => {
            let name = args.pos.first().ok_or("uso: mapa impact <nome>")?;
            print!("{}", impact_text(&load(&args)?, name, args.num("depth", 3)));
            Ok(())
        }
        "files" => {
            let filter = args.pos.join(" ");
            print!("{}", files_text(&load(&args)?, &filter, args.num("limit", 100)));
            Ok(())
        }
        "export" => {
            let idx = load(&args)?;
            let format = args.flag("format", "md");
            let text = match format.as_str() {
                "md" | "markdown" => export_markdown(&idx),
                "json" => idx.to_json().to_string_compact(),
                other => return Err(format!("formato desconhecido: {other} (use md ou json)")),
            };
            if let Some(out) = args.flags.get("out") {
                std::fs::write(out, &text).map_err(|e| format!("escrever export: {e}"))?;
                eprintln!("exportado para {out} ({} bytes)", text.len());
            } else {
                println!("{text}");
            }
            Ok(())
        }
        "serve-stdio" => {
            let shared: server::Shared = Arc::new(RwLock::new(load(&args)?));
            server::serve_stdio(shared)
        }
        "serve-http" => {
            let bind: std::net::SocketAddr = args
                .flag("bind", "127.0.0.1:8765")
                .parse()
                .map_err(|_| "bind inválido (esperado IP:porta, ex.: 127.0.0.1:8765)".to_string())?;
            let token = std::env::var("MAPA_TOKEN").ok().filter(|t| !t.is_empty());
            let shared: server::Shared = Arc::new(RwLock::new(load(&args)?));
            spawn_poller(
                Arc::clone(&shared),
                args.index_path(),
                args.num("poll-seconds", 0) as u64,
                args.flag("token-env", "GITHUB_TOKEN"),
            );
            server::serve_http(shared, server::HttpConfig { bind, token, index_path: Some(args.index_path()) })
        }
        other => Err(format!("comando desconhecido: {other}\n\n{HELP}")),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("erro: {e}");
        std::process::exit(1);
    }
}
