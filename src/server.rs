//! Servidor MCP (JSON-RPC) em dois transportes:
//! - stdio: para agentes locais (Claude Code, Codex, Cursor, Gemini CLI…)
//! - HTTP: para o servidor do Sandro, com token obrigatório fora de loopback.

use crate::indexer::{
    callees_text, callers_text, explore_text, export_markdown, files_text, impact_text,
    search_text, status_text,
};
use crate::json::{parse, Value};
use crate::model::Index;
use std::io::{BufRead, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, RwLock};
use std::time::Duration;

pub type Shared = Arc<RwLock<Index>>;

const MAX_QUERY: usize = 500;
const MAX_RESPONSE_CHARS: usize = 60_000;
const MAX_BODY: usize = 1024 * 1024;
const MAX_HEADERS: usize = 16 * 1024;

fn truncate(mut s: String) -> String {
    if s.chars().count() > MAX_RESPONSE_CHARS {
        s = s.chars().take(MAX_RESPONSE_CHARS).collect();
        s.push_str("\n…[resposta truncada pelo limite do servidor]\n");
    }
    s
}

fn tool_defs() -> Value {
    let schema = |props: Vec<(&str, &str)>, required: Vec<&str>| {
        let mut p = Vec::new();
        for (name, ty) in props {
            p.push((name, Value::obj(vec![("type", Value::s(ty))])));
        }
        // monta objeto de propriedades
        let mut map = std::collections::BTreeMap::new();
        for (k, v) in p {
            map.insert(k.to_string(), v);
        }
        Value::obj(vec![
            ("type", Value::s("object")),
            ("properties", Value::Obj(map)),
            (
                "required",
                Value::Arr(required.iter().map(|r| Value::s(r)).collect()),
            ),
        ])
    };
    let tool = |name: &str, desc: &str, sch: Value| {
        Value::obj(vec![
            ("name", Value::s(name)),
            ("description", Value::s(desc)),
            ("inputSchema", sch),
        ])
    };
    Value::Arr(vec![
        tool(
            "explore",
            "Explora o mapa de código: definições, quem chama e o que cada símbolo chama, para uma pergunta em linguagem natural ou termos.",
            schema(vec![("query", "string"), ("limit", "number")], vec!["query"]),
        ),
        tool(
            "search",
            "Busca símbolos e arquivos por trecho do nome.",
            schema(vec![("query", "string"), ("limit", "number")], vec!["query"]),
        ),
        tool(
            "callers",
            "Quem chama um símbolo (função/método) pelo nome exato.",
            schema(vec![("name", "string"), ("limit", "number")], vec!["name"]),
        ),
        tool(
            "callees",
            "O que um símbolo chama, pelo nome exato.",
            schema(vec![("name", "string"), ("limit", "number")], vec!["name"]),
        ),
        tool(
            "impact",
            "Impacto de mudar um símbolo: quem depende dele, por distância (blast radius).",
            schema(vec![("name", "string"), ("depth", "number")], vec!["name"]),
        ),
        tool(
            "files",
            "Lista arquivos indexados, com filtro opcional por trecho do caminho.",
            schema(vec![("filter", "string"), ("limit", "number")], vec![]),
        ),
        tool("status", "Estado do índice: repo, branch, commit e contagens.", schema(vec![], vec![])),
    ])
}

fn arg_str(args: &Value, key: &str) -> Result<String, String> {
    let v = args
        .get(key)
        .and_then(|x| x.as_str())
        .ok_or_else(|| format!("argumento '{key}' obrigatório (string)"))?;
    if v.chars().count() > MAX_QUERY {
        return Err(format!("argumento '{key}' longo demais"));
    }
    Ok(v.to_string())
}

fn arg_num(args: &Value, key: &str, default: usize) -> usize {
    args.get(key)
        .and_then(|x| x.as_u64())
        .map(|n| n as usize)
        .unwrap_or(default)
}

pub fn call_tool(idx: &Index, name: &str, args: &Value) -> Result<String, String> {
    let out = match name {
        "explore" => explore_text(idx, &arg_str(args, "query")?, arg_num(args, "limit", 8)),
        "search" => search_text(idx, &arg_str(args, "query")?, arg_num(args, "limit", 50)),
        "callers" => callers_text(idx, &arg_str(args, "name")?, arg_num(args, "limit", 50)),
        "callees" => callees_text(idx, &arg_str(args, "name")?, arg_num(args, "limit", 50)),
        "impact" => impact_text(idx, &arg_str(args, "name")?, arg_num(args, "depth", 3)),
        "files" => {
            let filter = args.get("filter").and_then(|x| x.as_str()).unwrap_or("");
            if filter.chars().count() > MAX_QUERY {
                return Err("filtro longo demais".into());
            }
            files_text(idx, filter, arg_num(args, "limit", 100))
        }
        "status" => status_text(idx),
        other => return Err(format!("ferramenta desconhecida: {other}")),
    };
    Ok(truncate(out))
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    Value::obj(vec![
        ("jsonrpc", Value::s("2.0")),
        ("id", id),
        (
            "error",
            Value::obj(vec![
                ("code", Value::Num(code as f64)),
                ("message", Value::s(message)),
            ]),
        ),
    ])
}

fn rpc_result(id: Value, result: Value) -> Value {
    Value::obj(vec![
        ("jsonrpc", Value::s("2.0")),
        ("id", id),
        ("result", result),
    ])
}

/// Trata uma mensagem JSON-RPC. Retorna None para notificações.
pub fn handle_rpc(idx: &Index, msg: &Value) -> Option<Value> {
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let id = msg.get("id").cloned();
    let is_notification = id.is_none();
    let id = id.unwrap_or(Value::Null);
    match method {
        "initialize" => Some(rpc_result(
            id,
            Value::obj(vec![
                (
                    "protocolVersion",
                    Value::s(
                        msg.get("params")
                            .and_then(|p| p.get("protocolVersion"))
                            .and_then(|v| v.as_str())
                            .filter(|v| v.len() <= 32)
                            .unwrap_or("2024-11-05"),
                    ),
                ),
                (
                    "capabilities",
                    Value::obj(vec![("tools", Value::obj(vec![]))]),
                ),
                (
                    "serverInfo",
                    Value::obj(vec![
                        ("name", Value::s("mapa-de-codigo")),
                        ("version", Value::s(env!("CARGO_PKG_VERSION"))),
                    ]),
                ),
            ]),
        )),
        "notifications/initialized" | "notifications/cancelled" => None,
        "ping" => Some(rpc_result(id, Value::obj(vec![]))),
        "tools/list" => Some(rpc_result(
            id,
            Value::obj(vec![("tools", tool_defs())]),
        )),
        "tools/call" => {
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(Value::obj(vec![]));
            match call_tool(idx, name, &args) {
                Ok(text) => Some(rpc_result(
                    id,
                    Value::obj(vec![(
                        "content",
                        Value::Arr(vec![Value::obj(vec![
                            ("type", Value::s("text")),
                            ("text", Value::s(&text)),
                        ])]),
                    )]),
                )),
                Err(e) => Some(rpc_result(
                    id,
                    Value::obj(vec![
                        (
                            "content",
                            Value::Arr(vec![Value::obj(vec![
                                ("type", Value::s("text")),
                                ("text", Value::s(&format!("erro: {e}"))),
                            ])]),
                        ),
                        ("isError", Value::Bool(true)),
                    ]),
                )),
            }
        }
        _ => {
            if is_notification {
                None
            } else {
                Some(rpc_error(id, -32601, &format!("método não suportado: {method}")))
            }
        }
    }
}

pub fn serve_stdio(shared: Shared) -> Result<(), String> {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    loop {
        let mut line = String::new();
        // lê no máximo MAX_BODY+1 bytes por mensagem: linha gigante não
        // pode estourar a memória antes da checagem de tamanho.
        let n = reader
            .by_ref()
            .take((MAX_BODY + 1) as u64)
            .read_line(&mut line)
            .map_err(|e| format!("ler stdin: {e}"))?;
        if n == 0 {
            break;
        }
        if line.len() > MAX_BODY {
            // descarta o resto da linha gigante em pedaços
            if !line.ends_with('\n') {
                let mut resto = String::new();
                loop {
                    resto.clear();
                    let m = reader
                        .by_ref()
                        .take(64 * 1024)
                        .read_line(&mut resto)
                        .map_err(|e| format!("ler stdin: {e}"))?;
                    if m == 0 || resto.ends_with('\n') {
                        break;
                    }
                }
            }
            let resp = rpc_error(Value::Null, -32600, "mensagem grande demais");
            writeln!(out, "{}", resp.to_string_compact()).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
            continue;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let resp = match parse(line) {
            Ok(msg) => {
                let idx = shared.read().map_err(|_| "índice travado".to_string())?;
                handle_rpc(&idx, &msg)
            }
            Err(e) => Some(rpc_error(Value::Null, -32700, &format!("JSON inválido: {e}"))),
        };
        if let Some(resp) = resp {
            writeln!(out, "{}", resp.to_string_compact()).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

// ---------- HTTP ----------

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub struct HttpConfig {
    pub bind: SocketAddr,
    pub token: Option<String>,
    pub index_path: Option<std::path::PathBuf>,
}

const MAX_CONN: usize = 64;

pub fn serve_http(shared: Shared, cfg: HttpConfig) -> Result<(), String> {
    if !cfg.bind.ip().is_loopback() && cfg.token.as_deref().unwrap_or("").is_empty() {
        return Err(
            "recusando bind fora de loopback sem token (defina MAPA_TOKEN)".into(),
        );
    }
    let listener = TcpListener::bind(cfg.bind).map_err(|e| format!("bind {}: {e}", cfg.bind))?;
    eprintln!("mapa: servidor HTTP em http://{} (MCP em POST /mcp)", cfg.bind);
    let token = Arc::new(cfg.token);
    let index_path = Arc::new(cfg.index_path);
    let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for stream in listener.incoming() {
        match stream {
            Ok(mut s) => {
                use std::sync::atomic::Ordering;
                if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONN {
                    active.fetch_sub(1, Ordering::SeqCst);
                    respond(&mut s, "503 Service Unavailable", "text/plain", "conexões demais");
                    continue;
                }
                let shared = Arc::clone(&shared);
                let token = Arc::clone(&token);
                let index_path = Arc::clone(&index_path);
                let active = Arc::clone(&active);
                std::thread::spawn(move || {
                    let _ = handle_conn(s, shared, token, index_path);
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) => eprintln!("mapa: erro aceitando conexão: {e}"),
        }
    }
    Ok(())
}

fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

fn handle_conn(
    mut stream: TcpStream,
    shared: Shared,
    token: Arc<Option<String>>,
    index_path: Arc<Option<std::path::PathBuf>>,
) -> Result<(), String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(|e| e.to_string())?;
    // lê cabeçalhos até \r\n\r\n com teto
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HEADERS {
            respond(&mut stream, "431 Request Header Fields Too Large", "text/plain", "cabeçalhos grandes demais");
            return Ok(());
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");
    let query = raw_path.split_once('?').map(|(_, q)| q).unwrap_or("");

    let mut content_length: usize = 0;
    let mut auth: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim();
            match k.as_str() {
                "content-length" => content_length = v.parse().unwrap_or(usize::MAX),
                "authorization" => {
                    auth = v.strip_prefix("Bearer ").map(|t| t.to_string());
                }
                "x-mapa-token" => auth = Some(v.to_string()),
                _ => {}
            }
        }
    }
    let max_body = if path == "/index" { 64 * 1024 * 1024 } else { MAX_BODY };
    if content_length > max_body {
        respond(&mut stream, "413 Payload Too Large", "text/plain", "corpo grande demais");
        return Ok(());
    }
    let mut body: Vec<u8> = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    // /health é o único sem autenticação e não expõe dados do repo
    if method == "GET" && path == "/health" {
        respond(&mut stream, "200 OK", "application/json", "{\"ok\":true}");
        return Ok(());
    }
    if let Some(expected) = token.as_ref() {
        let ok = auth
            .as_deref()
            .map(|a| constant_time_eq(a.as_bytes(), expected.as_bytes()))
            .unwrap_or(false);
        if !ok {
            respond(
                &mut stream,
                "401 Unauthorized",
                "application/json",
                "{\"error\":\"token ausente ou inválido\"}",
            );
            return Ok(());
        }
    }

    match (method, path) {
        ("POST", "/mcp") => {
            let txt = String::from_utf8_lossy(&body);
            let resp = match parse(&txt) {
                Ok(msg) => {
                    let idx = shared.read().map_err(|_| "índice travado".to_string())?;
                    handle_rpc(&idx, &msg)
                }
                Err(e) => Some(rpc_error(Value::Null, -32700, &format!("JSON inválido: {e}"))),
            };
            match resp {
                Some(r) => respond(
                    &mut stream,
                    "200 OK",
                    "application/json",
                    &r.to_string_compact(),
                ),
                None => respond(&mut stream, "202 Accepted", "application/json", ""),
            }
        }
        ("GET", "/status") => {
            let idx = shared.read().map_err(|_| "índice travado".to_string())?;
            respond(&mut stream, "200 OK", "text/plain; charset=utf-8", &status_text(&idx));
        }
        ("GET", "/export") => {
            let idx = shared.read().map_err(|_| "índice travado".to_string())?;
            if query.contains("format=json") {
                respond(
                    &mut stream,
                    "200 OK",
                    "application/json",
                    &idx.to_json().to_string_compact(),
                );
            } else {
                respond(
                    &mut stream,
                    "200 OK",
                    "text/markdown; charset=utf-8",
                    &truncate(export_markdown(&idx)),
                );
            }
        }
        ("POST", "/index") => {
            // substitui o índice (ex.: GitHub Actions enviando o mapa novo).
            // Já passou pela autenticação acima; valida tamanho e contagens.
            let txt = String::from_utf8_lossy(&body);
            match Index::from_json(&txt) {
                Ok(novo)
                    if novo.files.len() <= 20_000
                        && novo.symbols.len() <= 500_000
                        && novo.calls.len() <= 2_000_000
                        && novo.repo.len() <= 200 =>
                {
                    if let Some(path) = index_path.as_ref() {
                        if let Err(e) = novo.save(path) {
                            respond(
                                &mut stream,
                                "500 Internal Server Error",
                                "application/json",
                                &Value::obj(vec![("error", Value::s(&format!("salvar índice: {e}")))]).to_string_compact(),
                            );
                            return Ok(());
                        }
                    }
                    let resumo = format!(
                        "{{\"ok\":true,\"repo\":{:?},\"sha\":{:?},\"symbols\":{}}}",
                        novo.repo,
                        novo.sha,
                        novo.symbols.len()
                    );
                    if let Ok(mut slot) = shared.write() {
                        *slot = novo;
                    }
                    respond(&mut stream, "200 OK", "application/json", &resumo);
                }
                Ok(_) => respond(
                    &mut stream,
                    "413 Payload Too Large",
                    "application/json",
                    "{\"error\":\"índice grande demais\"}",
                ),
                Err(e) => respond(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    &Value::obj(vec![("error", Value::s(&format!("índice inválido: {e}")))]).to_string_compact(),
                ),
            }
        }
        ("GET", "/mcp") => respond(
            &mut stream,
            "405 Method Not Allowed",
            "application/json",
            "{\"error\":\"use POST /mcp (servidor sem estado, sem stream SSE)\"}",
        ),
        _ => respond(
            &mut stream,
            "404 Not Found",
            "application/json",
            "{\"error\":\"rota não encontrada\"}",
        ),
    }
    Ok(())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Symbol;

    fn idx() -> Index {
        let mut i = Index {
            repo: "a/b".into(),
            ..Default::default()
        };
        i.symbols.push(Symbol {
            name: "roda".into(),
            kind: "function".into(),
            file: "m.py".into(),
            line: 1,
            signature: "def roda()".into(),
        });
        i
    }

    #[test]
    fn rpc_basico() {
        let init = parse(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).unwrap();
        let r = handle_rpc(&idx(), &init).unwrap();
        assert!(r.to_string_compact().contains("mapa-de-codigo"));

        let list = parse(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).unwrap();
        assert!(handle_rpc(&idx(), &list)
            .unwrap()
            .to_string_compact()
            .contains("explore"));

        let call = parse(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search","arguments":{"query":"rod"}}}"#,
        )
        .unwrap();
        assert!(handle_rpc(&idx(), &call)
            .unwrap()
            .to_string_compact()
            .contains("roda"));

        let notif = parse(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).unwrap();
        assert!(handle_rpc(&idx(), &notif).is_none());

        let bad = parse(r#"{"jsonrpc":"2.0","id":9,"method":"nada"}"#).unwrap();
        assert!(handle_rpc(&idx(), &bad)
            .unwrap()
            .to_string_compact()
            .contains("-32601"));
    }

    #[test]
    fn http_auth_e_rotas() {
        use std::io::{Read as _, Write as _};
        let shared: Shared = Arc::new(RwLock::new(idx()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let token = Arc::new(Some("token-de-teste".to_string()));
        std::thread::spawn(move || {
            for s in listener.incoming() {
                if let Ok(s) = s {
                    let shared = Arc::clone(&shared);
                    let token = Arc::clone(&token);
                    std::thread::spawn(move || {
                        let _ = handle_conn(s, shared, token, Arc::new(None));
                    });
                }
            }
        });
        let req = |raw: &str| -> String {
            let mut c = TcpStream::connect(addr).unwrap();
            c.write_all(raw.as_bytes()).unwrap();
            let mut s = String::new();
            c.read_to_string(&mut s).unwrap();
            s
        };
        assert!(req("GET /health HTTP/1.1\r\nHost: x\r\n\r\n").contains("200"));
        assert!(req("GET /status HTTP/1.1\r\nHost: x\r\n\r\n").contains("401"));
        assert!(req("GET /status HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer errado\r\n\r\n")
            .contains("401"));
        assert!(req("GET /status HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer token-de-teste\r\n\r\n")
            .contains("a/b"));
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"status","arguments":{}}}"#;
        let r = req(&format!(
            "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer token-de-teste\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        ));
        assert!(r.contains("200") && r.contains("símbolos"));
        assert!(req("GET /../etc/passwd HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer token-de-teste\r\n\r\n")
            .contains("404"));
        // POST /index sem token é recusado; com token, substitui o índice
        let novo = idx().to_json().to_string_compact();
        assert!(req(&format!(
            "POST /index HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{}",
            novo.len(),
            novo
        ))
        .contains("401"));
        assert!(req(&format!(
            "POST /index HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer token-de-teste\r\nContent-Length: {}\r\n\r\n{}",
            novo.len(),
            novo
        ))
        .contains("\"ok\":true"));
        assert!(req("GET /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer token-de-teste\r\n\r\n")
            .contains("405"));
    }
}
