# PROJECT_CONTEXT — NucleoDTI Terminal

Guia técnico de contexto rápido para desenvolvedores humanos e agentes de IA trabalharem no **NucleoDTI Terminal** sem precisar varrer todo o repositório.

---

## 1. Visão Geral

O **NucleoDTI Terminal** é um cliente SSH desktop leve, portátil e focado em operação de infraestrutura/NOC (Linux, MikroTik RouterOS, FortiOS, Palo Alto, VMware ESXi e Windows). Combina terminal SSH multi-abas real, sonda TCP de disponibilidade/latência, Port Knocking, navegador SFTP enxuto, macros rápidas, execução em massa (Multi-Host) e um agente de IA técnico resiliente integrado diretamente à sessão SSH ativa.

---

## 2. Stack Tecnológica

### Backend (`src-tauri/`)
- **Framework Desktop:** Tauri v2 (`tauri`, `tauri-plugin-dialog`)
- **Linguagem & Runtime Async:** Rust (edition 2021) + `tokio` (`rt-multi-thread`, `sync`, `time`, `net`, `io-util`, `fs`)
- **SSH & SFTP 100% Rust:** `russh` (com `ring`, `flate2`, cifras AES/ChaCha, KEX DH/ECDH/ML-KEM) + `russh-sftp`
- **HTTP / APIs de IA & Updates:** `reqwest` com `default-features = false` e `features = ["rustls-tls", "json"]` (**zero OpenSSL**)
- **Serialização & Utilitários:** `serde`, `serde_json`, `dirs`, `uuid`, `base64`

### Frontend (`src/`)
- **Linguagem & Bundler:** TypeScript (`tsc --noEmit`) + Vite 6
- **Terminal Emulator:** `@xterm/xterm` v6 + `@xterm/addon-fit` + `@xterm/addon-web-links`
- **UI:** HTML/CSS/TypeScript vanilla modular (sem frameworks pesados), tema **Dark Navy / Tokyo Night** (`#0B1120`)

---

## 3. Mapa de Diretórios e Módulos

```text
nucleodti-terminal-rs/
├── PROJECT_CONTEXT.md             # Este guia de contexto rápido
├── README.md                      # Apresentação, recursos e links de documentação
├── docs/
│   ├── DECISIONS.md               # Registro de decisões técnicas e de produto (ADRs)
│   └── ROADMAP.md                 # Histórico concluído e backlog priorizado
├── .github/workflows/build.yml    # Pipeline CI/CD (Windows .exe + Linux AppImage + GitHub Release)
├── scripts/sync-version.mjs       # Sincroniza versão entre package.json, Cargo.toml e tauri.conf.json
├── index.html                     # Entrada SPA
├── package.json / vite.config.ts  # Scripts e empacotamento frontend
├── src/                           # Frontend TypeScript
│   ├── main.ts                    # AppController: shell, barra superior, navegação, settings e listeners globais
│   ├── api.ts                     # Wrappers tipados para invoke() e listen() do Tauri v2
│   ├── types.ts                   # Interfaces/tipos espelhados com models.rs (camelCase)
│   ├── icons.ts                   # Ícones SVG inline leves
│   ├── styles/main.css            # Folha de estilo única Dark Navy
│   └── ui/
│       ├── hostsView.ts           # Grade/lista de hosts, busca, filtros (Grupo/Tag), ordenação e status TCP
│       ├── hostModal.ts           # Modal CRUD de host (múltiplos IPs, OS, tags, cor, Port Knocking)
│       ├── terminalView.ts        # Gerenciador multi-abas xterm.js, drag-to-reorder, splitters e dock de painéis
│       ├── aiChatPanel.ts         # Chat IA limpo, botão Parar, progresso vivo, retomada e aprovação crítica
│       ├── sftpPanel.ts           # Painel lateral Arquivos SFTP (navegação, upload, download, mkdir, rename, delete)
│       ├── macrosPanel.ts         # Painel lateral Macros com busca, filtro e envio direto ao terminal
│       ├── macroModal.ts          # Modal CRUD de macro
│       ├── multiExecModal.ts      # Modal de execução paralela em múltiplos hosts com progresso ao vivo
│       ├── configModal.ts         # Modal Config (abas Terminal, IA, Prompt e Segurança, Backup)
│       ├── aboutModal.ts          # Modal Sobre com versão dinâmica e pasta de dados
│       ├── updateModal.ts         # Modal de nova versão disponível (GitHub Releases)
│       └── modal.ts               # Helpers de modal (drag, resize persistido, confirmDialog, toast, escapeHtml)
└── src-tauri/                     # Backend Rust (Tauri v2)
    ├── Cargo.toml / tauri.conf.json
    └── src/
        ├── main.rs                # Entrypoint binário (chama nucleodti_terminal_lib::run)
        ├── lib.rs                 # Registro de estado (Storage, SshManager, AiManager) e comandos Tauri
        ├── models.rs              # Structs serde (camelCase + #[serde(default)]), DEFAULT_AI_SYSTEM_PROMPT
        ├── storage.rs             # Persistência JSON atômica em .nucleodti-terminal (hosts, settings, macros)
        ├── ssh.rs                 # SshManager: PTY interativo, exec_command (até 120s + CancelSignal), SFTP lazy
        ├── sftp.rs                # Operações SFTP essenciais sobre russh-sftp (módulo estável/enxuto)
        ├── network.rs             # Sonda TCP concorrente (latência) e Port Knocking TCP/UDP
        ├── multi_exec.rs          # Execução SSH paralela controlada por Semaphore
        ├── ai.rs                  # Agente IA: loop contínuo, anti-loop, resumo obrigatório, failover/fallback, Auto-Free, thought_signature e guarda <tool_call>
        ├── backup.rs              # Exportação/preview/importação (Mesclar/Substituir) JSON versionado
        └── updater.rs             # Consulta assíncrona e silenciosa de GitHub Releases (semver)
```

---

## 4. Arquitetura de Comandos Tauri e Eventos

### Comandos Tauri (`src-tauri/src/lib.rs` ↔ `src/api.ts`)
- **App & Dados:** `get_app_info`, `get_settings`, `save_settings`, `open_config_dir`, `open_external_url`, `check_for_updates`
- **Hosts & Rede:** `list_hosts`, `save_host`, `delete_host`, `check_hosts_status`
- **Macros:** `list_macros`, `save_macro`, `delete_macro`
- **SSH:** `ssh_connect`, `ssh_write`, `ssh_resize`, `ssh_disconnect`, `ssh_disconnect_all`
- **SFTP:** `sftp_list_dir`, `sftp_upload_file`, `sftp_download_file`, `sftp_create_dir`, `sftp_rename`, `sftp_delete`
- **Multi-Host:** `exec_multi_host`
- **Agente de IA:** `ai_chat_send`, `ai_chat_cancel`, `ai_resolve_approval`, `get_default_ai_system_prompt`, `preview_ai_system_prompt`, `fetch_provider_models`
- **Backup:** `export_backup`, `preview_backup`, `import_backup`

### Eventos Backend → Frontend (`app.emit` ↔ `listen`)
- **`ssh-data`** (`SshDataEvent`): streaming de saída PTY e espelhamento ao vivo dos comandos executados pela IA (`[IA] $ ...`), codificado em Base64 (`dataB64`) para preservar bytes/UTF-8 intactos no `xterm.js`.
- **`ssh-status`** (`SshStatusEvent`): mudanças de estado da sessão (`connecting`, `connected`, `disconnected`, `error`) e endereço efetivamente conectado.
- **`ai-chat-event`** (`AiChatEvent`): ciclo de vida completo do agente por `sessionId`/`requestId`:
  - `progress` (passo atual, teto, ação em andamento)
  - `notice` (failover de chave, fallback de provedor, Auto-Free, avisos)
  - `tool_start`, `tool_result`, `tool_blocked`, `approval_required` (trava de segurança destrutiva)
  - `assistant_message` (resposta final ou resumo obrigatório ao pausar)
  - `paused` (limite configurado, teto interno de 30 passos ou loop repetido de 3 falhas — exibe botão **Continuar diagnostico**)
  - `cancelled` (interrupção imediata via `ai_chat_cancel` / botão **Parar**)
  - `error`, `done`
- **`multi-exec-progress`** (`MultiExecHostResult`): status por host (`running`, `success`, `error`), exit code, duração e saída em tempo real durante execução em massa.

---

## 5. Persistência de Dados

### Arquivos Locais (`.nucleodti-terminal`)
Gerenciados por `src-tauri/src/storage.rs` via escrita atômica (`.tmp` + rename, com permissão `0700` na pasta e `0600` nos arquivos em sistemas Unix):
- **Linux:** `~/.config/.nucleodti-terminal/`
- **Windows:** `%APPDATA%\.nucleodti-terminal\`
- **Arquivos:**
  - `hosts.json` — lista de hosts, endereços múltiplos, OS, grupo, tags, cor e Port Knocking
  - `settings.json` — configurações de terminal e bloco `ai` (provedores, chaves de API, modelo, Auto-Free, modo contínuo `autoContinueUntilDone`, System Prompt, segurança e visualização)
  - `macros.json` — comandos rápidos (com seed inicial automático na primeira abertura)

### Preferências Efêmeras de UI (`localStorage`)
- Tamanhos dos painéis redimensionáveis (`nucleodti:layout:panelSizes:v1`) e dimensões de modais redimensionáveis.

---

## 6. Fluxo de CI/CD (`.github/workflows/build.yml`)

- **Gatilhos:** `push` na branch `main`, tags `v*` e `workflow_dispatch` (com parâmetro opcional `release_version`).
- **Job `build-windows` (`windows-latest`):** Node 22 + Rust stable + cache Cargo → `npm ci` → sync opcional de versão (`scripts/sync-version.mjs`) → `npx tauri build --no-bundle` → publica artifact `nucleodti-terminal.exe` (portátil, sem instalador).
- **Job `build-linux` (`ubuntu-22.04`):** instala bibliotecas GTK/WebKit2GTK 4.1/AppImage → `npm ci` → `npx tauri build --bundles appimage` → publica artifacts `NucleoDTI-Terminal.AppImage` e binário `nucleodti-terminal-linux`.
- **Job `release`:** acionado em tags `v*` ou `workflow_dispatch` com `release_version`, cria a **GitHub Release** anexando `nucleodti-terminal.exe` e `NucleoDTI-Terminal.AppImage`.

---

## 7. Regras Inegociáveis do Projeto

1. **Tema Dark Navy:** manter identidade visual escura Tokyo Night (`#0B1120` no terminal, superfícies slate/navy, acento `#38BDF8`, vermelho `#EF4444` para ações destrutivas/Parar).
2. **Zero OpenSSL:** toda pilha TLS/SSH/HTTP deve permanecer 100% pura em Rust (`rustls-tls`, `ring`, `russh`, `russh-sftp`). Nunca introduzir dependências que exijam `libssl`/`openssl-sys`.
3. **Portabilidade Windows e Linux:** o app deve compilar e rodar como executável portátil nos dois sistemas sem dependências externas obrigatórias de runtime (como Python, OpenSSL ou drivers de navegador).
4. **Retrocompatibilidade Total de JSON:** todo novo campo em `models.rs` (`Host`, `AppSettings`, `AiSettings`, etc.) deve possuir `#[serde(default)]` (ou função `default_*`) garantindo abertura limpa de arquivos `settings.json`, `hosts.json` e backups antigos.
5. **Simplicidade Operacional Intencional:**
   - **Não** adicionar senha mestra ou cofre criptografado.
   - **Não** adicionar automação web/Selenium.
   - Manter o módulo SFTP (`sftp.rs` / `sftpPanel.ts`) enxuto e estável.
6. **Validação Obrigatória antes de Push:** `cargo check --manifest-path src-tauri/Cargo.toml`, `cargo test --manifest-path src-tauri/Cargo.toml` e `npm run build` com zero erros e zero warnings.
