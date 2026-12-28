# mapa-de-codigo

Mapa de código para agentes de IA, em Rust, **só com a biblioteca padrão**
(sem crates externos). Ele indexa um repositório — direto do GitHub, sem você
baixar o código no seu computador — e responde perguntas de navegação:
onde um símbolo é definido, quem chama quem, o que um símbolo chama e qual o
impacto aproximado de mudar algo. As respostas são curtas de propósito: a
ideia é o agente consultar o mapa em vez de caçar arquivos um por um.

Dois jeitos de usar, com o mesmo binário `mapa`:

1. **Servidor seu**, para as principais IAs consultarem via MCP (stdio para
   agentes locais, HTTP com token para agentes remotos).
2. **Instância no Muse**, para o Ginga consultar pela CLI/MCP aqui dentro.

## O que ele indexa

- Símbolos: funções, métodos, classes, structs, enums, interfaces, traits,
  tipos, objetos, protocolos e módulos, com arquivo, linha e assinatura.
- Chamadas entre símbolos (quem chama quem) e imports/dependências entre
  arquivos, com resolução para arquivos do próprio projeto quando possível.
- Linguagens na v1: Kotlin, Python, Swift, Java, JavaScript, TypeScript,
  Rust, Go e C/C++.

O parser é **heurístico** (padrões de linha), não verificação por compilador
como o SCIP do SpannerCG. Ele pode errar em macros, código gerado, overloads
e chamadas dinâmicas. Para navegação de agente isso costuma bastar; para
refatoração crítica, confira no código.

## Instalar

### Baixar da release (quando o repositório estiver publicado)

Baixe o pacote do seu sistema na página de releases
(`mapa-macos-arm64.tar.gz` para Mac Apple Silicon, `mapa-linux-x86_64.tar.gz`
para Linux), confira o `SHA256SUMS`, descompacte e coloque o binário `mapa`
numa pasta do seu `PATH`.

### Compilar do fonte

Requer Rust estável, `curl` e `tar` no sistema (já vêm no macOS e no Linux):

```sh
cargo build --release
./target/release/mapa version
```

## Indexar

Direto do GitHub, sem baixar o repositório na sua máquina — quem baixa é a
ferramenta, para uma pasta temporária, e apaga depois:

```sh
mapa index-github smacena/painel-mac --branch main --out painel-mac.json
```

Repositório privado: defina o token numa variável de ambiente (nunca passe
token como argumento, ele apareceria na lista de processos):

```sh
export GITHUB_TOKEN=...   # token com leitura do repositório
mapa index-github dono/repo-privado --out indice.json
# outro nome de variável: --token-env MEU_TOKEN
```

Pasta local (testes, código fora do GitHub):

```sh
mapa index-local ~/projetos/meu-app --out indice.json
```

## Atualizar

O índice guarda repo, branch e commit. Para conferir o GitHub e reindexar
**só se o commit mudou**:

```sh
mapa update --index painel-mac.json          # reindexa se houver commit novo
mapa update --index painel-mac.json --check  # só avisa, não reindexa
```

Na v1 a reindexação é completa (não incremental), mas só acontece quando o
commit muda. No servidor HTTP, `--poll-seconds` faz essa conferência sozinho.

## Consultar pela CLI

```sh
mapa status   --index painel-mac.json
mapa explore  pareamento token dispositivo --index painel-mac.json
mapa search   Clipboard --index painel-mac.json
mapa callers  nomeDaFuncao --index painel-mac.json
mapa callees  nomeDaFuncao --index painel-mac.json
mapa impact   nomeDaFuncao --index painel-mac.json --depth 3
mapa files    clipboard --index painel-mac.json
mapa export   --index painel-mac.json --format md --out mapa.md
mapa export   --index painel-mac.json --format json
```

`MAPA_INDEX` define o índice padrão e dispensa o `--index` toda vez.

## Servidor MCP para as IAs

Ferramentas expostas: `explore`, `search`, `callers`, `callees`, `impact`,
`files` e `status`.

### stdio (agentes na mesma máquina)

```sh
mapa serve-stdio --index painel-mac.json
```

Configuração típica (Claude Code, Cursor, Gemini CLI, Antigravity e outros
que usam JSON de servidores MCP; ajuste o caminho do binário e do índice):

```json
{
  "mcpServers": {
    "mapa": {
      "command": "/caminho/para/mapa",
      "args": ["serve-stdio", "--index", "/caminho/para/painel-mac.json"]
    }
  }
}
```

Codex usa TOML (`~/.codex/config.toml`):

```toml
[mcp_servers.mapa]
command = "/caminho/para/mapa"
args = ["serve-stdio", "--index", "/caminho/para/painel-mac.json"]
```

Copilot (VS Code) usa a mesma ideia no `mcp.json` do workspace/usuário, com
a chave `servers` em vez de `mcpServers` nas versões atuais. Os nomes exatos
de arquivo e chave variam por versão de cada agente — confira na
documentação do agente se ele não enxergar o servidor.

### HTTP (seu servidor, para agentes remotos)

```sh
export MAPA_TOKEN=um-token-longo-e-aleatorio
mapa serve-http --index painel-mac.json --bind 127.0.0.1:8765 --poll-seconds 300
```

- `POST /mcp` — JSON-RPC do MCP (initialize, tools/list, tools/call).
- `GET /status` — estado do índice. `GET /export?format=md|json` — exportação.
- `GET /health` — único endpoint sem token; não expõe dados do repositório.
- `POST /index` — substitui o índice (usado pelo GitHub Actions, ver abaixo).
- Autenticação: `Authorization: Bearer <MAPA_TOKEN>` ou `X-Mapa-Token`.
- O bind padrão é só loopback. **Fora de loopback, o token é obrigatório** —
  o servidor se recusa a subir sem ele. Mesmo com token, prefira expor atrás
  de HTTPS (proxy reverso ou túnel), porque HTTP puro não cifra o tráfego.

Exemplo de cliente MCP remoto (formato varia por agente):

```json
{
  "mcpServers": {
    "mapa": {
      "url": "https://seu-servidor.exemplo/mcp",
      "headers": { "Authorization": "Bearer SEU_TOKEN" }
    }
  }
}
```

Para IAs sem suporte a MCP, use `mapa export --format md` e anexe/cole o
mapa na conversa.

## GitHub Actions

A pasta `.github/workflows/` traz dois workflows prontos:

- **`ci.yml`** — a cada push: roda os testes, compila, indexa o próprio
  repositório e publica o `mapa-index.json` como artifact (30 dias). Há um
  passo opcional comentado para enviar o índice ao seu servidor
  (`POST /index` com `MAPA_TOKEN` guardado como segredo do repositório).
- **`release.yml`** — em tag `v*` ou disparo manual: compila e publica
  binários macOS arm64 e Linux x86_64 com `SHA256SUMS`.

Isso responde “como seria no Actions”: o índice nasce no CI, a cada push,
sem ninguém baixar o repositório — e o servidor (ou qualquer agente) só
consulta o resultado. O custo é minutos de Actions (grátis em repo público)
e o fato de o artifact expirar; para mapa sempre disponível, o passo
opcional de enviar ao servidor resolve.

## Limites honestos da v1

- Parser heurístico, não SCIP/verificado por compilador; sem paridade com as
  30+ linguagens do SpannerCG/CodeGraph.
- Chamadas são por nome: dois símbolos com o mesmo nome em arquivos
  diferentes se misturam em `callers`/`impact` (a resposta mostra arquivo e
  linha para você desambiguar).
- Reindexação completa quando o commit muda (sem incremental ainda).
- Tetos de segurança: tarball até 200 MiB, 20 mil arquivos, 2 MiB por
  arquivo de código, corpo HTTP até 1 MiB, respostas MCP truncadas em
  60 mil caracteres.
- Depende de `curl` e `tar` do sistema para falar com o GitHub.
- Economia de tokens: o mapa devolve respostas muito menores que ler os
  arquivos, mas o percentual real depende da pergunta, do repo e do agente.
  Não acredite em número genérico — meça no seu uso.

## Segurança

- Token do GitHub só por variável de ambiente, entregue ao `curl` pela
  entrada padrão (não aparece em `ps` nem em log).
- Tarball do GitHub é validado antes de extrair: sem caminho absoluto, sem
  `..`, sem symlink/hardlink, com teto de entradas e tamanho.
- Servidor HTTP: token em comparação de tempo constante, limites de
  cabeçalho/corpo, timeout de leitura, sem servir arquivos do disco.
- Nada de telemetria. O único tráfego de rede é GitHub (indexar/atualizar)
  e o seu servidor HTTP, se você ligar.

## Licença

MIT. Código próprio, escrito do zero.
