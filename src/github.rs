//! Acesso ao GitHub sem crates: chama `curl` e `tar` do sistema com
//! argumentos separados (sem shell). O token vai pela entrada padrão do
//! curl (arquivo de configuração), nunca na linha de comando nem em log.

use crate::indexer::build_from_dir;
use crate::json;
use crate::model::Index;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MAX_TARBALL_BYTES: u64 = 200 * 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;

pub fn valid_owner(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 39
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

pub fn valid_repo(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s != "."
        && s != ".."
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn valid_branch(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && !s.starts_with('-')
        && !s.starts_with('/')
        && !s.ends_with('/')
        && s.split('/').all(|seg| {
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && seg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

pub fn parse_owner_repo(s: &str) -> Result<(String, String), String> {
    let mut parts = s.split('/');
    let owner = parts.next().unwrap_or("");
    let repo = parts.next().unwrap_or("");
    if parts.next().is_some() || !valid_owner(owner) || !valid_repo(repo) {
        return Err(format!("repositório inválido: '{s}' (esperado owner/repo)"));
    }
    Ok((owner.to_string(), repo.to_string()))
}

fn curl_config(token: Option<&str>) -> Result<String, String> {
    let mut cfg = String::from(
        "header = \"Accept: application/vnd.github+json\"\n\
         header = \"X-GitHub-Api-Version: 2022-11-28\"\n\
         header = \"User-Agent: mapa-de-codigo/0.1\"\n",
    );
    if let Some(t) = token {
        if t.is_empty()
            || t.len() > 512
            || !t.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '/' | '=' | '~'))
        {
            return Err("token com caracteres inválidos".into());
        }
        cfg.push_str(&format!("header = \"Authorization: Bearer {t}\"\n"));
    }
    Ok(cfg)
}

fn run_curl(url: &str, token: Option<&str>, out_file: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-fsSL",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-time",
        "120",
        "-K",
        "-",
    ]);
    if let Some(f) = out_file {
        cmd.args(["--max-filesize", &MAX_TARBALL_BYTES.to_string(), "-o"]);
        cmd.arg(f);
    }
    cmd.arg(url);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("executar curl (está instalado?): {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(curl_config(token)?.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("esperar curl: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err: String = err.chars().take(300).collect();
        return Err(format!("curl falhou para {url}: {}", err.trim()));
    }
    Ok(out.stdout)
}

pub fn latest_sha(
    owner: &str,
    repo: &str,
    branch: &str,
    token: Option<&str>,
) -> Result<String, String> {
    if !valid_owner(owner) || !valid_repo(repo) || !valid_branch(branch) {
        return Err("owner/repo/branch inválido".into());
    }
    let url = format!("https://api.github.com/repos/{owner}/{repo}/commits/{branch}");
    let body = run_curl(&url, token, None)?;
    if body.len() > 4 * 1024 * 1024 {
        return Err("resposta do GitHub grande demais".into());
    }
    let txt = String::from_utf8_lossy(&body);
    let v = json::parse(&txt).map_err(|e| format!("resposta do GitHub: {e}"))?;
    let sha = v
        .get("sha")
        .and_then(|s| s.as_str())
        .ok_or("resposta do GitHub sem campo sha")?
        .to_string();
    if sha.len() != 40 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("sha inesperado na resposta do GitHub".into());
    }
    Ok(sha)
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir() -> Result<TempDir, String> {
    let base = std::env::temp_dir();
    for attempt in 0..50 {
        let name = format!(
            "mapa-de-codigo-{}-{}-{}",
            std::process::id(),
            crate::indexer::now_unix(),
            attempt
        );
        let path = base.join(name);
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(TempDir(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("criar pasta temporária: {e}")),
        }
    }
    Err("não consegui criar pasta temporária".into())
}

fn tar_list(archive: &Path, verbose: bool) -> Result<String, String> {
    let flag = if verbose { "-tvzf" } else { "-tzf" };
    let out = Command::new("tar")
        .arg(flag)
        .arg(archive)
        .output()
        .map_err(|e| format!("executar tar (está instalado?): {e}"))?;
    if !out.status.success() {
        return Err("tar não conseguiu listar o arquivo baixado".into());
    }
    if out.stdout.len() > 32 * 1024 * 1024 {
        return Err("listagem do tar grande demais".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Valida a listagem antes de extrair: sem caminho absoluto, sem `..`,
/// sem symlink/hardlink, com teto de entradas.
fn validate_entries(names: &str, verbose: &str) -> Result<(), String> {
    let mut count = 0usize;
    for line in names.lines() {
        count += 1;
        if count > MAX_ENTRIES {
            return Err(format!("arquivo com entradas demais (>{MAX_ENTRIES})"));
        }
        let name = line.trim();
        if name.starts_with('/') || name.contains('\\') {
            return Err(format!("caminho suspeito no tar: {name}"));
        }
        if name.split('/').any(|seg| seg == "..") {
            return Err(format!("caminho com .. no tar: {name}"));
        }
    }
    let mut total_extraido: u64 = 0;
    for line in verbose.lines() {
        // tamanho é um campo numérico no início da linha do tar -tv
        // (GNU e BSD): soma para recusar bomba de descompressão.
        let campos: Vec<&str> = line.split_whitespace().collect();
        for i in 1..campos.len() {
            let eh_data = campos[i].len() == 10
                && campos[i].as_bytes().get(4) == Some(&b'-')
                && campos[i].as_bytes().get(7) == Some(&b'-');
            let eh_mes = matches!(
                campos[i],
                "Jan" | "Feb" | "Mar" | "Apr" | "May" | "Jun" | "Jul" | "Aug" | "Sep" | "Oct"
                    | "Nov" | "Dec"
            );
            if eh_data || eh_mes {
                if let Ok(n) = campos[i - 1].parse::<u64>() {
                    total_extraido = total_extraido.saturating_add(n);
                }
                break;
            }
        }
        if total_extraido > 1024 * 1024 * 1024 {
            return Err("conteúdo extraído grande demais (>1 GiB)".into());
        }
        // primeira coluna do tar -tv: tipo do arquivo
        match line.chars().next() {
            Some('-') | Some('d') => {}
            Some(other) => {
                return Err(format!(
                    "tipo de entrada não permitido no tar ('{other}'): links e dispositivos são recusados"
                ))
            }
            None => {}
        }
    }
    Ok(())
}

pub fn index_github(
    owner: &str,
    repo: &str,
    branch: &str,
    token: Option<&str>,
) -> Result<Index, String> {
    let sha = latest_sha(owner, repo, branch, token)?;
    index_github_at(owner, repo, branch, &sha, token)
}

pub fn index_github_at(
    owner: &str,
    repo: &str,
    branch: &str,
    sha: &str,
    token: Option<&str>,
) -> Result<Index, String> {
    let tmp = temp_dir()?;
    let archive = tmp.0.join("repo.tar.gz");
    // codeload direto (sem redirect): um header Authorization customizado
    // seria repassado pelo curl num redirect para outro host.
    let url = format!("https://codeload.github.com/{owner}/{repo}/tar.gz/{sha}");
    run_curl(&url, token, Some(&archive))?;
    let meta = std::fs::metadata(&archive).map_err(|e| format!("tarball baixado: {e}"))?;
    if meta.len() > MAX_TARBALL_BYTES {
        return Err("repositório grande demais (>200 MiB compactado)".into());
    }
    let names = tar_list(&archive, false)?;
    let verbose = tar_list(&archive, true)?;
    validate_entries(&names, &verbose)?;

    let extract = tmp.0.join("extraido");
    std::fs::create_dir(&extract).map_err(|e| format!("criar pasta de extração: {e}"))?;
    let out = Command::new("tar")
        .args(["-xzf"])
        .arg(&archive)
        .arg("-C")
        .arg(&extract)
        .args(["--no-same-owner", "--no-same-permissions"])
        .output()
        .map_err(|e| format!("executar tar: {e}"))?;
    if !out.status.success() {
        return Err("tar falhou ao extrair o repositório".into());
    }
    // tarball do GitHub tem uma única pasta raiz owner-repo-sha/
    let mut roots: Vec<PathBuf> = Vec::new();
    for e in std::fs::read_dir(&extract).map_err(|e| format!("ler extração: {e}"))? {
        let e = e.map_err(|e| format!("ler extração: {e}"))?;
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            roots.push(e.path());
        }
    }
    let root = if roots.len() == 1 {
        roots.remove(0)
    } else {
        extract.clone()
    };
    build_from_dir(
        &root,
        &format!("{owner}/{repo}"),
        branch,
        sha,
        "github",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validacoes() {
        assert!(valid_owner("smacena"));
        assert!(!valid_owner("-x"));
        assert!(!valid_owner("a/b"));
        assert!(valid_repo("painel-mac"));
        assert!(!valid_repo(".."));
        assert!(!valid_repo("a b"));
        assert!(valid_branch("main"));
        assert!(valid_branch("feature/x-1"));
        assert!(!valid_branch("../main"));
        assert!(!valid_branch("-upload-pack=touch"));
        assert!(!valid_branch("main?x=1"));
        assert_eq!(
            parse_owner_repo("smacena/painel-mac").unwrap(),
            ("smacena".into(), "painel-mac".into())
        );
        assert!(parse_owner_repo("a/b/c").is_err());
        assert!(parse_owner_repo("https://github.com/a/b").is_err());
    }

    #[test]
    fn tar_hostil_recusado() {
        assert!(validate_entries("ok/arquivo.py\n", "-rw-r--r-- x\n").is_ok());
        assert!(validate_entries("../fora.py\n", "-rw-r--r-- x\n").is_err());
        assert!(validate_entries("/etc/passwd\n", "-rw-r--r-- x\n").is_err());
        assert!(validate_entries("link\n", "lrwxrwxrwx x -> /etc\n").is_err());
        assert!(validate_entries("link\n", "hrw-r--r-- x link to y\n").is_err());
        // bomba de descompressão: tamanho somado passa de 1 GiB (GNU e BSD)
        assert!(validate_entries(
            "grande.bin\n",
            "-rw-r--r-- user/group 2000000000 2026-01-01 00:00 grande.bin\n"
        )
        .is_err());
        assert!(validate_entries(
            "grande.bin\n",
            "-rw-r--r-- 0 user group 2000000000 Jan  1 00:00 grande.bin\n"
        )
        .is_err());
        assert!(validate_entries(
            "ok.py\n",
            "-rw-r--r-- 0 user group 123 Jan  1 00:00 ok.py\n"
        )
        .is_ok());
    }
}
