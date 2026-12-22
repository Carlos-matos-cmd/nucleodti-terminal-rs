# NucleoDTI Terminal

Cliente SSH desktop leve, responsivo e portatil desenvolvido em **Rust** com **Tauri v2**, cliente SSH/SFTP/HTTP 100% puro em Rust (`russh`, `russh-sftp` e `reqwest` com `rustls-tls`, sem dependencia de OpenSSL nativo do sistema) e frontend leve em **TypeScript + Vite + xterm.js**.

## Recursos Implementados

### Fase 1 — Base Solida + SSH Real + CI/CD Portatil
- **Arquitetura 100% Rust no backend**: Tauri v2 + `tokio` + `russh` + `serde` / `serde_json`.
- **Armazenamento local limpo**: configuracoes, hosts e macros persistidos em `.nucleodti-terminal` (`%APPDATA%\.nucleodti-terminal` no Windows Roaming e `~/.config/.nucleodti-terminal` no Linux).
- **Visual Dark Navy e navegacao unificada**: barra superior integrada em estilo pill com **Hosts**, **Terminal**, toggles independentes **Chat IA**, **Arquivos** e **Macros**, **Config**, **Sobre** (com versao dinamica) e aviso compacto de nova versao.
- **Gerenciamento de Hosts (CRUD)**: multiplos IPs/hostnames (`+` / `-`), porta, usuario, senha, OS (`Auto / Generico`, `Linux`, `MikroTik RouterOS`, `FortiOS`, `Palo Alto`, `VMware ESXi`, `Windows`), pasta/grupo, tags e cor do ambiente.
- **Terminal SSH Multi-Abas real**: PTY interativo com resize dinamico, paleta Tokyo Night Dark Navy (`#0B1120`), cursor `#38BDF8`, abas arrastaveis estilo navegador, botao **Fechar todas**, streaming binario/UTF-8 intacto e foco automatico consistente.

### Fase 2 — Operacao Avancada (Status TCP, Port Knocking, SFTP, Macros e Multi-Host)
- **Status Online e Latencia TCP nos Cards**: sonda assincrona `check_hosts_status` (`tokio::net::TcpStream` com timeout curto e `Semaphore`), executada ao abrir e sob demanda via **Atualizar Status**.
- **Filtros Avancados e Port Knocking**: busca por texto, filtro por Grupo e Tag, ordenacao (`Nome`, `Grupo`, `Status`), limpeza de foco ao clicar fora dos inputs e sequencia TCP/UDP de **Port Knocking** executada automaticamente antes da conexao `russh`.
- **Painel Lateral Arquivos (SFTP real)**: navegacao (`..`), upload, download, criar pasta, renomear e excluir usando `russh-sftp` sobre a sessao SSH ativa.
- **Painel Lateral Macros**: comandos rapidos persistidos em `macros.json` com exemplos iniciais, busca, filtro por categoria, CRUD em modal Dark Navy, checkbox **Enviar com Enter automatico** e retorno imediato de foco ao terminal.
- **Execucao em Massa (Multi-Host)**: selecao multipla com filtros por grupo/tag, execucao paralela via `russh` com concorrencia controlada e timeout por host, progresso ao vivo e saida monospace com botao de copiar.

### Fase 3 — Chat IA Inteligente, Backup JSON e Auto-Update Check
- **Chat IA com Multiplas Chaves, Failover, Auto-Free e Fallback**: suporte a **OpenRouter** (incluindo descoberta de modelos via API e modo **Auto-Free** com rotacao automatica) e **Google Gemini** (endpoint oficial compativel com OpenAI, modelo padrao `gemini-2.5-flash`), rotacao automatica de chaves em HTTP `429`/`402`/`403`/`401` com wrap-around e fallback automatico entre provedores na mesma requisicao.
- **Contexto por OS, Chat Limpo e Trava de Seguranca**: injecao automatica do contexto do host/OS, System Prompt editavel com preview ao vivo, comandos executados ao vivo no terminal `xterm.js` com exibicao limpa apenas do resumo final por padrao (cards detalhados opcionais em Config), toggle **Modo Somente Leitura**, splitters redimensionaveis, modais arrastaveis e trava de seguranca com modal vermelho para comandos criticos/destrutivos (`rm -rf`, `mkfs`, `dd if=`, `reboot`, `shutdown`, `poweroff`, `halt`, `iptables -F`, `nft flush`, `reset-configuration`, `execute factoryreset`, `format`, `chmod -R 777 /`, `> /dev/sd`).
- **Backup Manual Versionado (Aba Backup)**: exportacao/importacao em JSON proprio e validado com opcao de **Mesclar** ou **Substituir**, alem de botao **Abrir Pasta de Dados**.
- **Verificacao Assincrona de Atualizacoes**: consulta silenciosamente as GitHub Releases em background e exibe botao compacto na barra superior com notas da release e link direto para download quando houver versao mais nova.

### Fase 4 — Agente IA Continuo, Cancelavel e Resiliente
- **Modo Continuo Automatico + Botao "Parar"**: a IA continua executando diagnosticos ate concluir sem interromper no limite baixo padrao, com botao vermelho **Parar** (`ai_chat_cancel`) para cancelamento imediato do loop e do comando em andamento, alem de progresso em tempo real exibindo passo, acao atual e tempo decorrido.
- **Protecao Anti-Loop, Timeout SSH Estendido e Resumo Obrigatorio**: teto interno de seguranca de 30 passos, detector de loop repetido (pausa se o mesmo comando falhar 3 vezes seguidas), timeout de ate **120s** para comandos SSH da IA e chamada final obrigatoria sem tools garantindo resumo parcial + botao clicavel **Continuar diagnostico** (fim das paradas silenciosas).
- **Resiliencia Multi-Provedor e Blindagem de Tools**: preservacao integral de `extra_content` / `google.thought_signature` em modelos thinking do Google Gemini (como `gemini-4-hydrogen`), sanitizacao e compactacao automatica de historico no fallback entre OpenRouter e Gemini, deteccao e blacklist em sessao de modelos gratuitos que vazam `<tool_call>` bruto em texto e prompt base priorizando CLIs nativas dos servicos instalados.

## Documentacao

- [Contexto Tecnico do Projeto](PROJECT_CONTEXT.md) — arquitetura, stack, mapa de modulos, comandos/eventos Tauri, persistencia e regras do projeto.
- [Decisoes Tecnicas e de Produto (ADRs)](docs/DECISIONS.md) — registro objetivo do porque das escolhas arquiteturais e de UX.
- [Roadmap e Backlog](docs/ROADMAP.md) — entregas concluidas por fase e proximas melhorias priorizadas.

## Desenvolvimento e Validacao

```bash
npm install
npm run build
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
```
