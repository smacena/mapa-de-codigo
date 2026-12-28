# Auditoria integral, ampla e profunda — mapa-de-codigo v0.1.0

Data: 2026-12-28. Escopo: código Rust inteiro (`src/`, ~3.200 linhas com
testes), workflows do GitHub Actions, README e GUIA-USO. Método: leitura de
cada módulo, testes automatizados (`cargo test --release`: 14 unitários + 1
de integração CLI/MCP, todos verdes), prova real indexando
`smacena/painel-mac` direto do GitHub, consultas reais e varredura de
segredos/panics. Sem crates externos: a superfície de supply-chain é o
compilador Rust + `curl`/`tar` do sistema.

## Achados corrigidos nesta rodada

1. **Parser JSON quadrático** — a leitura de strings validava o resto do
   arquivo a cada caractere; consultar um índice de 2,4 MB levava minutos.
   Corrigido com caminho rápido ASCII e decodificação UTF-8 por comprimento.
   Consulta real depois: ~56 ms.
2. **Chamadas falsas de docstring** — palavras seguidas de `(` dentro de
   docstrings Python/raw strings Kotlin viravam chamadas (93 falsas só no
   Painel Mac). Parser agora pula esses blocos; teste cobre.
3. **Apóstrofo em Rust/Swift** — lifetime `'a` era tratado como início de
   string e engolia o resto da linha. Corrigido por linguagem.
4. **Token vazando em redirect** — baixar o tarball pela API do GitHub gera
   redirect para outro host, e o curl repassa header `Authorization`
   customizado. Download agora é direto do `codeload.github.com`, sem
   redirect. Token vai ao curl pela entrada padrão, nunca em argv/log, com
   charset restrito validado.
5. **Bomba de descompressão** — a validação do tar recusava caminho absoluto,
   `..`, symlink/hardlink e teto de entradas, mas não somava o tamanho
   extraído. Agora soma (formatos GNU e BSD do `tar -tv`) e recusa >1 GiB.
   Testes com os dois formatos.
6. **`POST /index` inviável** — o limite de corpo HTTP de 1 MiB recusaria um
   índice real (o do Painel Mac tem 2,4 MB), quebrando o envio pelo Actions.
   Limite de 64 MiB só nessa rota (autenticada, com teto de contagens);
   MCP continua 1 MiB.
7. **Servidor HTTP sem teto de conexões** — thread por conexão sem limite
   permitia esgotar a máquina. Teto de 64 conexões simultâneas (503 acima),
   somado aos limites que já existiam: cabeçalhos 16 KiB, corpo limitado,
   timeout de leitura 15 s, token em comparação de tempo constante, bind
   fora de loopback recusado sem token, rotas fixas (sem servir arquivo,
   sem path traversal — testado com `/../etc/passwd` → 404).
8. **MCP stdio lia linha sem teto** — a checagem de tamanho vinha depois de
   alocar a linha inteira. Leitura agora é limitada e o resto da linha
   gigante é descartado em pedaços.
9. **Flag com erro de digitação caía no padrão em silêncio** — `--indxe`
   usaria o índice padrão sem avisar. Flags desconhecidas são recusadas.
10. **Varredura de pastas sem teto de profundidade** — árvore hostil funda
    demais poderia estourar a pilha. Teto de 64 níveis; symlink nunca é
    seguido; pastas de build/dependência são puladas; tetos de 20 mil
    arquivos, 2 MiB/arquivo, 128 MiB de fonte.
11. **Busca sem acento** — comparações eram ASCII; pergunta em português com
    acento não casava. Agora Unicode, e o `explore` tem sinônimos PT→EN
    (revogar→revoke, dispositivo→device, pareamento→pair etc.), porque a
    pergunta vem em português e o código está em inglês.
12. **`files` quadrático** — contava símbolos por arquivo varrendo todos os
    símbolos; agora pré-computa o mapa.
13. **protocolVersion do MCP** — era fixo; agora ecoa a versão pedida pelo
    cliente (com teto de tamanho). `GET /mcp` responde 405 explicando que o
    servidor é sem estado, em vez de 404 confuso.

## Verificações que passaram sem achado

- Nenhum `unwrap`/`expect`/`panic!` fora de testes; entrada hostil no parser
  e no JSON tem teste (profundidade, lixo, binário, string sem fechar).
- Nenhum segredo no repositório: varredura por padrões de token; os únicos
  “Bearer” são placeholders (`SEU_TOKEN`) e um token de teste fictício.
- Subprocessos (`curl`, `tar`) sempre com argumentos separados, sem shell;
  owner/repo/branch validados por charset (branch `../etc` e
  `-upload-pack=...` recusados, com teste).
- JSON-RPC: método desconhecido → -32601, JSON inválido → -32700,
  notificação sem resposta, ferramenta desconhecida → erro `isError`,
  argumentos com teto de tamanho, resposta truncada em 60 mil caracteres.
- Workflows: permissões mínimas (`contents: read` no CI, `write` só na
  release), nenhum segredo embutido, tag de release passada por variável de
  ambiente citada. Actions de terceiros são as oficiais (`actions/*`) por
  tag maior (`@v4`), não fixadas por SHA — risco residual aceito e
  registrado abaixo.
- Índice salvo com escrita atômica (temporário + rename); `update` só
  reindexa se o SHA mudou (provado contra o GitHub real).

## Limites honestos que ficam

- **Parser heurístico, não SCIP.** Chamadas são por nome: símbolos homônimos
  em arquivos diferentes se misturam em `callers`/`impact` (nível 3 do
  impacto no Painel Mac já mostra ruído de nomes comuns como `add`/`by`).
  Macros, overloads, chamadas dinâmicas e código gerado podem escapar ou
  gerar falso positivo. Serve para navegar; conferir antes de refatorar.
- **Sem paridade de linguagens** com SpannerCG/CodeGraph: v1 cobre Kotlin,
  Python, Swift, Java, JS/TS, Rust, Go e C/C++ nos padrões comuns.
- **Reindexação completa** quando o commit muda (sem incremental).
- **HTTP sem TLS embutido**: fora de localhost, exige proxy/túnel HTTPS.
  Token único compartilhado, sem usuários nem rotação automática.
- **MCP sem estado**: sem sessão, sem stream SSE, sem batch JSON-RPC.
  Clientes que exigirem OAuth (ex.: conectores web de algumas IAs) não
  conectam direto — para esses, o caminho é o export Markdown/JSON.
- **Rate limit do GitHub** sem token é baixo (60 req/h por IP); polling de
  5 min usa ~12/h, ok, mas vários repos pedem token.
- **Actions por tag, não por SHA**: um comprometimento de `actions/*`
  afetaria CI/release. Fixar por SHA é melhoria futura registrada.
- **Binário macOS não assinado/notarizado**: Gatekeeper pode pedir
  “Abrir Mesmo Assim” (documentado no guia). Assinatura exige certificado
  pago da Apple.
- `cargo fmt`/`clippy` não estavam disponíveis na toolchain do ambiente de
  construção; a revisão foi manual + testes. Rodar os dois quando possível.
- Economia de tokens medida é por pergunta/repo (ver relatório de entrega);
  não é percentual garantido para uso real de agente.
