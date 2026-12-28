use std::io::Write;
use std::process::{Command, Stdio};

fn mapa() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mapa"))
}

#[test]
fn cli_ponta_a_ponta_e_mcp_stdio() {
    let dir = std::env::temp_dir().join(format!("mapa-cli-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.py"), "def ajuda(x):\n    return x\n").unwrap();
    std::fs::write(
        dir.join("src/b.py"),
        "from src.a import ajuda\n\ndef roda():\n    return ajuda(1)\n",
    )
    .unwrap();
    let index = dir.join("indice.json");

    let out = mapa()
        .args(["index-local", dir.to_str().unwrap(), "--out", index.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let out = mapa()
        .args(["callers", "ajuda", "--index", index.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("roda"));

    let out = mapa()
        .args(["explore", "ajuda", "--index", index.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("a.py"));

    // entrada inválida é recusada sem panicar
    let out = mapa().args(["index-github", "a/b/c"]).output().unwrap();
    assert!(!out.status.success());
    let out = mapa()
        .args(["index-github", "smacena/painel-mac", "--branch", "../etc"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    // flag com erro de digitação não pode cair no índice padrão em silêncio
    let out = mapa().args(["status", "--indxe", "x.json"]).output().unwrap();
    assert!(!out.status.success());

    // MCP stdio: initialize + tools/list + tools/call
    let mut child = mapa()
        .args(["serve-stdio", "--index", index.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"callers","arguments":{{"name":"ajuda"}}}}}}"#
        )
        .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let txt = String::from_utf8_lossy(&out.stdout);
    assert!(txt.contains("mapa-de-codigo"), "{txt}");
    assert!(txt.contains("explore"), "{txt}");
    assert!(txt.contains("roda"), "{txt}");

    let _ = std::fs::remove_dir_all(&dir);
}
