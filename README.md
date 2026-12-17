# NucleoDTI Terminal

Cliente SSH desktop leve, responsivo e portatil desenvolvido em **Rust** com **Tauri v2**, cliente SSH/SFTP/HTTP 100% puro em Rust (`russh`, `russh-sftp` e `reqwest` com `rustls-tls`, sem dependencia de OpenSSL nativo do sistema) e frontend leve em **TypeScript + Vite + xterm.js**.

## Recursos Implementados

### Fase 1 — Base Solida + SSH Real + CI/CD Portatil
- **Arquitetura 100% Rust no backend**: Tauri v2 + `tokio` + `russh` + `serde` / `serde_json`.
- **Armazenamento local limpo**: configuracoes, hosts e macros persistidos em `.nucleodti-terminal` (`%APPDATA%\.nucleodti-terminal` no Windows Roaming e `~/.config/.nucleodti-terminal` no Linux).
- **Visual Dark Navy e navegacao unificada**: barra superior integrada em estilo pill com **Hosts**, **Terminal**, toggles independentes **Chat IA**, **Arquivos** e **Macros**, **Config**, **Sobre** (com versao dinamica) e aviso compacto de nova versao.
- **Gerenciamento de Hosts (CRUD)**: multiplos IPs/hostnames (`+` / `-`), porta, usuario, senha, OS (`Auto / Generico`, `Linux`, `MikroTik RouterOS`, `FortiOS`, `Palo Alto`, `VMware ESXi`, `Windows`), pasta/grupo, tags e cor do ambiente.
- **Terminal SSH Multi-Abas real**: PTY interativo com resize dinamico, paleta Tokyo Night Dark Navy (`#0B1120`), cursor `#38BDF8`, streaming binario/UTF-8 intacto e foco automatico consistente.

### Fase 2 — Operacao Avancada (Status TCP, Port Knocking, SFTP, Macros e Multi-Host)
- **Status Online e Latencia TCP nos Cards**: sonda assincrona `check_hosts_status` (`tokio::net::TcpStream` com timeout curto e `Semaphore`), executada ao abrir e sob demanda via **Atualizar Status**.
- **Filtros Avancados e Port Knocking**: busca por texto, filtro por Grupo e Tag, ordenacao (`Nome`, `Grupo`, `Status`), limpeza de foco ao clicar fora dos inputs e sequencia TCP/UDP de **Port Knocking** executada automaticamente antes da conexao `russh`.
- **Painel Lateral Arquivos (SFTP real)**: navegacao (`..`), upload, download, criar pasta, renomear e excluir usando `russh-sftp` sobre a sessao SSH ativa.
- **Painel Lateral Macros**: comandos rapidos persistidos em `macros.json` com exemplos iniciais, busca, filtro por categoria, CRUD em modal Dark Navy, checkbox **Enviar com Enter automatico** e retorno imediato de foco ao terminal.
- **Execucao em Massa (Multi-Host)**: selecao multipla com filtros por grupo/tag, execucao paralela via `russh` com concorrencia controlada e timeout por host, progresso ao vivo e saida monospace com botao de copiar.

### Fase 3 — Chat IA Inteligente, Backup JSON e Auto-Update Check
- **Chat IA com Multiplas Chaves, Failover e Fallback**: suporte a **OpenRouter** e **Google Gemini** (endpoint oficial compativel com OpenAI, modelo padrao `gemini-2.5-flash`), gerenciador de chaves mascaradas por provedor, rotacao automatica em HTTP `429`/`402`/`403`/`401` com wrap-around e fallback automatico entre provedores na mesma requisicao.
- **Contexto por OS, Execucao Controlada e Trava de Seguranca**: injecao automatica de `os_type` do host ativo, execucao controlada de diagnosticos na sessao SSH ativa, toggle **Modo Somente Leitura**, posicao configuravel (direita ou abaixo do terminal) e trava de seguranca com modal vermelho exigindo autorizacao explicita para comandos criticos/destrutivos (`rm -rf`, `mkfs`, `dd if=`, `reboot`, `shutdown`, `poweroff`, `halt`, `iptables -F`, `nft flush`, `reset-configuration`, `execute factoryreset`, `format`, `chmod -R 777 /`, `> /dev/sd`).
- **Backup Manual Versionado (Aba Backup)**: exportacao/importacao em JSON proprio e validado com opcao de **Mesclar** ou **Substituir**, alem de botao **Abrir Pasta de Dados**.
- **Verificacao Assincrona de Atualizacoes**: consulta silenciosamente as GitHub Releases em background e exibe botao compacto na barra superior com notas da release e link direto para download quando houver versao mais nova.

## Desenvolvimento e Validacao

```bash
npm install
npm run build
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
```
