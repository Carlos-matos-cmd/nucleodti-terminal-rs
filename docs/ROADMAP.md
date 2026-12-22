# Roadmap — NucleoDTI Terminal

Acompanhamento estruturado da evolução do projeto por fases concluídas e backlog priorizado.

---

## Concluído

### Fase 1 — Base Sólida, SSH Real e CI/CD Portátil
- [x] Arquitetura Tauri v2 + Rust 100% pura (`russh`, `tokio`, `serde`, zero OpenSSL).
- [x] Persistência local atômica em `.nucleodti-terminal` (`hosts.json`, `settings.json`, `macros.json`).
- [x] CRUD completo de hosts (múltiplos IPs/hostnames, porta, credenciais, OS, grupo, tags e cor).
- [x] Terminal SSH multi-abas real com `xterm.js`, resize dinâmico (PTY) e tema Dark Navy / Tokyo Night (`#0B1120`).
- [x] Pipeline GitHub Actions gerando executável portátil Windows (`.exe`) e Linux (`AppImage`).

### Fase 2 — Operação Avançada (Rede, SFTP, Macros e Multi-Host)
- [x] Sonda TCP assíncrona de status online e latência em ms nos cards de hosts.
- [x] Busca textual, filtros por Grupo/Tag, ordenação (`Nome`, `Grupo`, `Status`) e Port Knocking TCP/UDP pré-conexão.
- [x] Painel lateral **Arquivos** (SFTP real sobre `russh-sftp`: listar, upload, download, mkdir, renomear, excluir).
- [x] Painel lateral **Macros** com seed inicial, categorias, busca, CRUD e opção de Enter automático.
- [x] **Execução em Massa (Multi-Host)** paralela com concorrência controlada, timeout e progresso ao vivo.

### Fase 3 — Chat IA Multi-Provedor, Segurança, Backup e Updates
- [x] Chat IA com suporte a **OpenRouter** e **Google Gemini**, múltiplas chaves mascaradas, rotação automática (`429`/`402`/`401`/`403`) e fallback entre provedores.
- [x] Descoberta de modelos via API com cache em memória e modo **OpenRouter Auto-Free** com rotação e cooldown.
- [x] Injeção automática de contexto do host/OS, **System Prompt** editável com preview ao vivo, **Modo Somente Leitura** e trava de segurança com modal vermelho para comandos críticos/destrutivos.
- [x] Backup manual versionado em JSON (exportar, pré-visualizar e importar em modo **Mesclar** ou **Substituir**) + botão **Abrir Pasta de Dados**.
- [x] Verificação assíncrona e silenciosa de atualizações via GitHub Releases.

### Refinamentos de UI/UX
- [x] Janelas modais arrastáveis e redimensionáveis com memória de tamanho.
- [x] Splitters arrastáveis para redimensionamento dos painéis laterais e inferior (Arquivos, Macros e Chat IA).
- [x] Abas do terminal arrastáveis estilo navegador (drag-to-reorder) e botão **Fechar todas**.
- [x] Espelhamento ao vivo dos comandos da IA no `xterm.js` e modo de **Chat IA limpo** (apenas resumo final por padrão, com opção em Config para exibir cards).

### Fase 4 — Agente IA Contínuo, Cancelável e Resiliente + Documentação Base
- [x] Modo contínuo automático (`autoContinueUntilDone`, ativo por padrão e retrocompatível com JSON legado).
- [x] Cancelamento imediato via comando `ai_chat_cancel` (`CancelSignal` com `Arc<AtomicBool>` + `watch`) e botão vermelho **Parar** substituindo Enviar durante a execução.
- [x] Linha compacta de progresso em tempo real exibindo passo, ação atual e tempo decorrido (`Passo N • Ação... (Xs)`).
- [x] Proteção anti-loop: teto interno de 30 passos e detecção de 3 falhas consecutivas do mesmo comando.
- [x] Fim das paradas silenciosas: chamada final obrigatória sem tools gerando resumo parcial + aviso Dark Navy com botão clicável **Continuar diagnostico**.
- [x] Timeout estendido de comandos SSH da IA para **120s** com mensagem clara de timeout.
- [x] Correção de `thought_signature` no Google Gemini (preservação integral de campos extras em multi-turn, limpeza em fallback para OpenRouter e compactação transparente ao alternar para Gemini ou receber HTTP 400).
- [x] Blindagem do Auto-Free contra vazamento de `<tool_call>` bruto em texto (blacklist em memória na sessão + skip/fallback automático + 1 reenvio corretivo em modelo manual) e refino do prompt padrão priorizando CLIs nativas dos serviços.
- [x] Documentação estruturada criada: `PROJECT_CONTEXT.md`, `docs/DECISIONS.md`, `docs/ROADMAP.md` e atualização do `README.md`.

---

## Próximas Melhorias (Backlog Priorizado)

1. **Autenticação por Chave SSH (`id_ed25519` / `.pem`)**
   - Suporte a seleção de arquivo de chave privada e passphrase opcional por host no `HostModal` e no fluxo de autenticação `russh`, mantendo total retrocompatibilidade com autenticação por senha.
2. **Keep-Alive Aprimorado + Botão/Atalho `R` para Reconectar Aba Caída**
   - Melhor feedback visual quando a conexão cair por ociosidade/rede e reconexão rápida via botão em destaque ou tecla `R` diretamente na aba desconectada.
3. **Busca no Terminal (`Ctrl+Shift+F`)**
   - Barra de pesquisa discreta Dark Navy integrada ao `xterm.js` (via addon de busca) com navegação próximo/anterior e destaque de ocorrências no scrollback.
4. **Atalhos de Teclado e Paleta Rápida (`Ctrl+K`, `Ctrl+T`, `Ctrl+W`, `Ctrl+I`, `Ctrl+E`)**
   - Paleta de comandos/hosts rápida (`Ctrl+K`), abrir/alternar abas (`Ctrl+T` / `Ctrl+W`), abrir/fechar Chat IA (`Ctrl+I`) e abrir Execução em Massa (`Ctrl+E`).
5. **Persistência de Histórico do Chat IA por Host**
   - Salvar e restaurar opcionalmente conversas anteriores associadas a cada host (com limpeza rápida e limite seguro de armazenamento local).
6. **Backup Automático Opcional via Telegram**
   - Envio opcional e manual/agendado do arquivo JSON de backup para um chat/bot Telegram configurado pelo usuário.
