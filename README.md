# NucleoDTI Terminal

Cliente SSH desktop leve, responsivo e portatil desenvolvido em **Rust** com **Tauri v2**, cliente SSH nativo (`russh`, sem dependencia de OpenSSL do sistema) e frontend leve em **TypeScript + Vite + xterm.js**.

## Recursos da Fase 1

- **Arquitetura 100% Rust no backend**: Tauri v2 + `tokio` + `russh` + `serde` / `serde_json`.
- **Armazenamento local dedicado**: configuracoes e hosts persistidos em `.nucleodti-terminal` no diretorio de dados do usuario (`%APPDATA%\.nucleodti-terminal` no Windows Roaming e `~/.config/.nucleodti-terminal` no Linux).
- **Visual Dark Navy e navegacao unificada**: barra superior integrada em estilo pill com abas **Hosts** e **Terminal**, botoes toggle preparados (**Chat IA**, **Arquivos** e **Macros** — exibidos apenas com sessao SSH ativa), **Config** e **Sobre** com versao dinamica do app.
- **Gerenciamento de Hosts (CRUD)**: busca, filtro por grupo e tag, cards responsivos com cor do ambiente, multiplos IPs/hostnames (`+` / `-`), porta, usuario, senha, OS (`Auto / Generico`, `Linux`, `MikroTik RouterOS`, `FortiOS`, `Palo Alto`, `VMware ESXi`, `Windows`), pasta/grupo e tags.
- **Terminal SSH Multi-Abas real**: PTY interativo com resize dinamico, cores ANSI (tema Dark Navy + Tokyo Night), cursor `#38BDF8`, streaming binario/UTF-8 sem quebrar acentos e foco automatico consistente.
- **Build portatil multiplataforma (GitHub Actions)**: gera `nucleodti-terminal.exe` (Windows) e `NucleoDTI-Terminal.AppImage` + binario release (Linux), com publicacao automatica em GitHub Release quando disparado por tag ou `workflow_dispatch` com versao.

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
