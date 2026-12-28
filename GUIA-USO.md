# Guia de uso — mapa-de-codigo

Guia passo a passo, sem pressa. A ideia em uma frase: o programa `mapa` lê um
repositório do GitHub, monta um **mapa do código** (onde cada função mora,
quem chama quem) e entrega esse mapa para as IAs consultarem, em vez de elas
saírem abrindo arquivo por arquivo.

Você **não precisa** baixar o repositório no seu Mac, nem pagar nuvem.
Você **continua precisando** de: manter o servidor ligado quando quiser que
outras IAs consultem pela rede, e guardar o token dele como uma senha.

Nos exemplos, troque `SEU_USUARIO` pelo seu usuário do Mac quando aparecer
caminho completo. O caminho padrão usado aqui é `~/mapa/` (uma pasta chamada
`mapa` dentro da sua pasta pessoal) — pode ser outra, só seja consistente.

---

## 1. Baixar e instalar no Mac (Apple Silicon / M1)

1. Abra a página de releases do repositório:
   `https://github.com/smacena/mapa-de-codigo/releases`
2. Baixe dois arquivos da release mais recente:
   - `mapa-macos-arm64.tar.gz` (o programa)
   - `SHA256SUMS` (a “impressão digital” para conferir o download)
3. Abra o Terminal (Cmd+Espaço, digite “Terminal”, Enter) e rode:

   ```sh
   cd ~/Downloads
   shasum -a 256 -c SHA256SUMS
   ```

   Tem que aparecer `mapa-macos-arm64.tar.gz: OK`. Se der `FAILED`, apague e
   baixe de novo — não use arquivo que não confere.

4. Descompacte e instale numa pasta sua:

   ```sh
   mkdir -p ~/mapa
   tar -xzf mapa-macos-arm64.tar.gz -C ~/mapa
   ~/mapa/mapa version
   ```

   Deve imprimir algo como `mapa 0.1.0`.

5. **Gatekeeper:** se o macOS bloquear dizendo que não pode verificar o
   desenvolvedor, vá em **Ajustes do Sistema → Privacidade e Segurança**,
   role até a mensagem sobre o `mapa` e clique em **Abrir Mesmo Assim**.
   Depois rode `~/mapa/mapa version` de novo. Isso acontece porque o binário
   não é assinado com certificado pago da Apple — é o mesmo aviso de outros
   programas abertos baixados da internet. Só faça isso com o arquivo que
   você baixou da release oficial e cuja soma SHA conferiu.

Opcional: para chamar só `mapa` em vez de `~/mapa/mapa`, adicione a pasta ao
PATH no `~/.zshrc`:

```sh
echo 'export PATH="$HOME/mapa:$PATH"' >> ~/.zshrc
```

Feche e abra o Terminal. Nos exemplos abaixo uso `mapa`; se você não fez
isso, troque por `~/mapa/mapa`.

## 2. Indexar um repositório do GitHub (sem baixar o repo)

```sh
cd ~/mapa
mapa index-github smacena/painel-mac --out painel-mac.json
mapa status --index painel-mac.json
```

O primeiro comando busca o código direto no GitHub, monta o mapa e salva em
`painel-mac.json`. Você não baixou o repositório — só o mapa ficou no Mac.
O `status` mostra repo, branch, commit indexado e quantos arquivos, símbolos
e chamadas o mapa tem.

Outro repositório, outra branch:

```sh
mapa index-github dono/repo --branch develop --out repo.json
```

**Repositório privado:** crie um token no GitHub com permissão de leitura do
repositório e entregue por variável de ambiente (nunca cole token em comando
que vai para histórico compartilhado, nem em arquivo do projeto):

```sh
export GITHUB_TOKEN=cole_o_token_aqui
mapa index-github dono/repo-privado --out repo.json
```

## 3. Atualizar quando houver commit novo

```sh
mapa update --index painel-mac.json
```

Ele confere o GitHub: se o commit é o mesmo, diz “atualizado” e não faz
nada; se mudou, reindexa. Para só conferir sem reindexar:
`mapa update --index painel-mac.json --check`.

## 4. Perguntar ao mapa pela linha de comando

```sh
mapa explore pareamento token dispositivo --index painel-mac.json
mapa search Clipboard --index painel-mac.json
mapa callers hash_token --index painel-mac.json
mapa callees authenticate --index painel-mac.json
mapa impact hash_token --index painel-mac.json
mapa files clipboard --index painel-mac.json
```

- `explore` = “me explica onde isso mora e como se conecta”.
- `callers` = quem chama; `callees` = o que ele chama.
- `impact` = quem pode quebrar se eu mudar isso.

## 5. Subir o seu servidor (para as IAs consultarem)

Escolha um token longo e aleatório — ele é a senha do servidor. Gere um:

```sh
openssl rand -hex 24
```

Guarde o resultado num lugar seguro (gerenciador de senhas). Depois:

```sh
cd ~/mapa
export MAPA_TOKEN=cole_o_token_gerado
mapa serve-http --index painel-mac.json --bind 127.0.0.1:8765 --poll-seconds 300
```

- `--bind 127.0.0.1:8765` = só o seu Mac enxerga o servidor (localhost).
  É o modo certo para IAs rodando no próprio Mac.
- `--poll-seconds 300` = a cada 5 minutos ele confere o GitHub e atualiza o
  mapa sozinho se houver commit novo.
- Para parar: **Ctrl+C** no Terminal onde ele está rodando.
- Teste rápido, em outro Terminal: `curl http://127.0.0.1:8765/health`
  deve responder `{"ok":true}`.

**Rede local / internet:** trocar o bind para `0.0.0.0:8765` expõe na sua
rede. O servidor se recusa a subir assim sem `MAPA_TOKEN` — de propósito.
Mesmo com token, HTTP puro não cifra o tráfego: para acesso de fora de casa,
coloque atrás de HTTPS (proxy reverso ou túnel) em vez de abrir a porta
direto no roteador. Se você não sabe o que isso significa, fique no
localhost — para as IAs do seu Mac, basta.

## 6. Conectar em cada IA

Regra geral: IA rodando **no seu Mac** pode usar o modo **stdio** (ela mesma
inicia o `mapa`, sem servidor ligado) ou o **HTTP localhost** da seção 5.
IA **fora do Mac** só alcança o HTTP se ele estiver exposto com HTTPS.

Nos trechos abaixo, ajuste os caminhos se sua pasta não for `~/mapa`
(algumas IAs não expandem `~`: use `/Users/SEU_USUARIO/mapa/...`).

### Claude Code

No Terminal (fora de uma sessão do Claude):

```sh
# modo local (stdio) — recomendado no Mac
claude mcp add --scope user mapa -- /Users/SEU_USUARIO/mapa/mapa serve-stdio --index /Users/SEU_USUARIO/mapa/painel-mac.json

# ou modo HTTP, com o servidor da seção 5 ligado
claude mcp add --transport http --scope user --header "Authorization: Bearer SEU_TOKEN" mapa http://127.0.0.1:8765/mcp
```

Confira com `claude mcp list` e, dentro do Claude Code, com `/mcp`.
Remover: `claude mcp remove mapa`.

### Codex

```sh
codex mcp add mapa -- /Users/SEU_USUARIO/mapa/mapa serve-stdio --index /Users/SEU_USUARIO/mapa/painel-mac.json
codex mcp list
```

Isso escreve em `~/.codex/config.toml`. Para o modo HTTP, edite esse arquivo
e use:

```toml
[mcp_servers.mapa]
url = "http://127.0.0.1:8765/mcp"
bearer_token_env_var = "MAPA_TOKEN"
```

(com `MAPA_TOKEN` definido no ambiente onde o Codex roda). Se a sua versão
reclamar de algum campo, confira `codex mcp add --help` — o formato evolui.

### Cursor

Crie/edite `~/.cursor/mcp.json` (vale para todos os projetos) ou
`.cursor/mcp.json` dentro de um projeto:

```json
{
  "mcpServers": {
    "mapa": {
      "command": "/Users/SEU_USUARIO/mapa/mapa",
      "args": ["serve-stdio", "--index", "/Users/SEU_USUARIO/mapa/painel-mac.json"]
    }
  }
}
```

Modo HTTP: troque `command`/`args` por
`"url": "http://127.0.0.1:8765/mcp"` e
`"headers": { "Authorization": "Bearer ${env:MAPA_TOKEN}" }`.
Depois reinicie o Cursor e confira em **Customize → MCPs** se o `mapa`
aparece ligado.

### Gemini CLI

Edite `~/.gemini/settings.json` e adicione (sem apagar o que já houver):

```json
{
  "mcpServers": {
    "mapa": {
      "command": "/Users/SEU_USUARIO/mapa/mapa",
      "args": ["serve-stdio", "--index", "/Users/SEU_USUARIO/mapa/painel-mac.json"]
    }
  }
}
```

Modo HTTP: `"httpUrl": "http://127.0.0.1:8765/mcp"` com
`"headers": { "Authorization": "Bearer SEU_TOKEN" }` no lugar de
`command`/`args`. Dentro do Gemini CLI, confira com `/mcp list`.

### Antigravity

O arquivo é `~/.gemini/config/mcp_config.json`. Atenção: no Antigravity o
campo do servidor remoto chama **`serverUrl`** (não `url`):

```json
{
  "mcpServers": {
    "mapa": {
      "command": "/Users/SEU_USUARIO/mapa/mapa",
      "args": ["serve-stdio", "--index", "/Users/SEU_USUARIO/mapa/painel-mac.json"]
    }
  }
}
```

Modo HTTP: `"serverUrl": "http://127.0.0.1:8765/mcp"` com
`"headers": { "Authorization": "Bearer SEU_TOKEN" }`.
Pelo terminal também dá: `agy mcp list` mostra o que está configurado e
`/mcp` dentro do Antigravity abre o gerenciador. No app, é
**Plugins → Installed → MCP Servers**.

### Copilot no VS Code

Jeito guiado: abra o chat do Copilot, rode **Chat: Open Customizations**,
entre em **MCP Servers → Add Server**, escolha **Global → Copilot Global**
e informe o comando
`/Users/SEU_USUARIO/mapa/mapa serve-stdio --index /Users/SEU_USUARIO/mapa/painel-mac.json`
(ou a URL `http://127.0.0.1:8765/mcp` no modo HTTP).

Jeito manual: edite `~/.copilot/mcp-config.json`:

```json
{
  "mcpServers": {
    "mapa": {
      "command": "/Users/SEU_USUARIO/mapa/mapa",
      "args": ["serve-stdio", "--index", "/Users/SEU_USUARIO/mapa/painel-mac.json"]
    }
  }
}
```

Nota: o formato antigo `.vscode/mcp.json` com a chave `servers` está sendo
aposentado nas versões atuais; prefira o caminho acima.

### IA sem MCP (ex.: ChatGPT web)

Exporte o mapa em Markdown e anexe na conversa:

```sh
mapa export --index painel-mac.json --format md --out mapa.md
```

Anexe o `mapa.md` e pergunte normalmente. Ele é um resumo do projeto
(símbolos por arquivo e dependências), não o código inteiro — para perguntas
de navegação funciona bem; para editar código, a IA ainda precisa do código.
Também existe `--format json` para ferramentas que leem JSON.

## 7. Perguntas boas para fazer à IA

- “Usando o mapa, onde fica o pareamento de dispositivo e quem chama isso?”
- “Se eu mudar `hash_token`, o que pode quebrar? Usa o impact do mapa.”
- “Quais arquivos mexem com clipboard? Não lê o repo inteiro, consulta o mapa.”
- “Me explica o fluxo de revogar um dispositivo usando explore e callers.”

**Como saber se ela usou o mapa:** as IAs mostram as chamadas de ferramenta
na conversa (algo como `mapa · explore` ou `mcp__mapa__explore`). Se ela
começar a abrir dezenas de arquivos sem nenhuma chamada ao `mapa`, ela não
usou — peça explicitamente: “consulta o servidor mapa antes de ler arquivo”.
Algumas IAs pedem aprovação na primeira chamada de ferramenta; aprove só o
servidor que você mesmo configurou.

## 8. Problemas comuns

- **“token ausente ou inválido” / erro 401:** o token da IA não bate com o
  `MAPA_TOKEN` do servidor. Confira se os dois são o mesmo valor, sem espaço
  sobrando. No modo stdio não há token — se deu 401, você está no HTTP.
- **IA não enxerga o servidor:** caminho errado do binário/índice (use caminho
  completo, sem `~`, onde a IA não expande), JSON com vírgula sobrando, ou a
  IA não foi reiniciada depois de editar a configuração.
- **Servidor fora do ar:** no modo HTTP, o Terminal do `serve-http` precisa
  continuar aberto. Teste com `curl http://127.0.0.1:8765/health`.
- **Índice velho:** rode `mapa update --index painel-mac.json` ou deixe o
  `--poll-seconds` ligado. Confira o commit com `mapa status`.
- **Repo privado não indexa:** falta `GITHUB_TOKEN` no ambiente, ou o token
  não tem leitura naquele repositório.
- **Gatekeeper bloqueou:** seção 1, passo 5.
- **Resposta da IA parece inventada:** o mapa é heurístico; peça para ela
  citar arquivo e linha do mapa e conferir no código antes de editar.

## 9. Resumo do que depende de você

- Baixar a release e conferir a soma SHA (uma vez por versão).
- Guardar o `MAPA_TOKEN` como senha; trocar se vazar.
- Manter o servidor ligado só quando quiser consulta pela rede/HTTP.
  No modo stdio, nem isso: a IA inicia o `mapa` sozinha.
- Atualizar o índice (`mapa update`) ou deixar o polling ligado.

Não depende de você: baixar o repositório, pagar banco em nuvem, manter
cópia local do código para o mapa funcionar.
