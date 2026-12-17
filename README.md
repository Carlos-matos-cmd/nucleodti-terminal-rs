# NucleoDTI Terminal

Cliente SSH desktop leve, responsivo e portatil desenvolvido em **Rust** com **Tauri v2**, cliente SSH/SFTP puro em Rust (`russh` + `russh-sftp`, sem dependencia de OpenSSL nativo do sistema) e frontend leve em **TypeScript + Vite + xterm.js**.

## Recursos Implementados

### Fase 1 — Base Solida + SSH Real + CI/CD Portatil
- **Arquitetura 100% Rust no backend**: Tauri v2 + `tokio` + `russh` + `serde` / `serde_json`.
- **Armazenamento local dedicado**: configuracoes, hosts e macros persistidos em `.nucleodti-terminal` no diretorio de dados do usuario (`%APPDATA%\.nucleodti-terminal` no Windows Roaming e `~/.config/.nucleodti-terminal` no Linux).
- **Visual Dark Navy e navegacao unificada**: barra superior integrada em estilo pill com **Hosts**, **Terminal**, toggles independentes **Chat IA**, **Arquivos** e **Macros**, **Config** e **Sobre** com versao dinamica do app.
- **Gerenciamento de Hosts (CRUD)**: multiplos IPs/hostnames (`+` / `-`), porta, usuario, senha, OS (`Auto / Generico`, `Linux`, `MikroTik RouterOS`, `FortiOS`, `Palo Alto`, `VMware ESXi`, `Windows`), pasta/grupo, tags e cor do ambiente.
- **Terminal SSH Multi-Abas real**: PTY interativo com resize dinamico, paleta Tokyo Night Dark Navy (`#0B1120`), cursor `#38BDF8`, streaming binario/UTF-8 intacto e foco automatico consistente.
- **Build portatil multiplataforma (GitHub Actions)**: gera `nucleodti-terminal.exe` (Windows) e `NucleoDTI-Terminal.AppImage` + binario release (Linux).

### Fase 2 — Operacao Avancada (Status TCP, Port Knocking, SFTP, Macros e Multi-Host)
- **Status Online e Latencia TCP nos Cards**: sonda assincrona `check_hosts_status` em Rust (`tokio::net::TcpStream` com timeout curto e `Semaphore`), executada ao abrir e sob demanda via botao **Atualizar Status**, exibindo bolinha verde + latencia em ms, vermelho (`Offline`) ou cinza (`Verificando...`).
- **Filtros Avancados e Port Knocking**: busca por texto, filtro por Grupo e Tag, ordenacao por Nome/Grupo/Status, limpeza de foco ao clicar fora dos inputs e secao recolhivel de **Port Knocking** TCP/UDP executada automaticamente antes de abrir a sessao `russh`.
- **Painel Lateral Arquivos (SFTP real)**: navega diretorios remotos (incluindo `..`), faz upload, download, cria pastas, renomeia e exclui com confirmacao Dark Navy usando `russh-sftp` sobre a sessao SSH ativa.
- **Painel Lateral Macros**: comandos rapidos persistidos em `macros.json` com exemplos iniciais (Linux, MikroTik, Fortinet, Diagnostico), busca, filtro por categoria, CRUD em modal Dark Navy, checkbox **Enviar com Enter automatico** e retorno imediato de foco ao terminal.
- **Execucao em Massa (Multi-Host)**: selecao multipla com filtros por grupo/tag, execucao paralela via `russh` com concorrencia controlada e timeout por host, barra de progresso ao vivo e saida monospace por servidor com botao de copiar.
- **Responsividade**: suporte a paineis simultaneos (**Arquivos + Terminal + Macros**) em telas 1280x720 e 1366x768 sem corte de botoes.

## Desenvolvimento local

```bash
npm install
npm run tauri dev
```

## Validacao de build

```bash
npm run build
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
```
