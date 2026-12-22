# Decisões Técnicas e de Produto (ADRs) — NucleoDTI Terminal

Registro enxuto das decisões arquiteturais e de produto que guiam a evolução do **NucleoDTI Terminal**.

---

## ADR-01 — Rust + Tauri v2 em vez de Python/PySide6

- **Contexto:** Era necessário construir um cliente SSH desktop multiplataforma (Windows e Linux) rápido para abrir, leve para distribuir em um único executável portátil e sem fricção de instalação de dependências de sistema.
- **Decisão:** Adotar **Rust + Tauri v2** no backend com `russh`, `russh-sftp` e `reqwest` (`rustls-tls`) e **TypeScript + Vite + xterm.js** no frontend, eliminando completamente OpenSSL nativo.
- **Motivo:** Binários muito menores e mais rápidos que bundles Python/PySide6 ou Electron, zero dependência de `libssl`/OpenSSL entre distribuições Linux e Windows, execução assíncrona real com `tokio` para múltiplas sessões SSH/sondas TCP concorrentes e fidelidade completa de emulação ANSI via `xterm.js`.

---

## ADR-02 — Ausência Intencional de Senha Mestra / Cofre Criptografado

- **Contexto:** Clientes SSH corporativos frequentemente exigem desbloqueio por senha mestra, chaveiro do SO ou cofre criptografado a cada abertura.
- **Decisão:** Persistir hosts, macros e configurações diretamente em arquivos JSON locais dentro de `.nucleodti-terminal` (com permissões restritas `0700`/`0600` no Unix), sem camada de senha mestra ou cofre criptografado.
- **Motivo:** Priorizar abertura imediata e operação sem atrito em estações de trabalho de administração e ambientes portáteis, mantendo backups manuais simples, auditáveis e portáveis em JSON.

---

## ADR-03 — Ausência Intencional de Automação Web / Selenium

- **Contexto:** Algumas ferramentas de infraestrutura tentam embutir automação de interfaces web de roteadores/firewalls usando Selenium, Playwright ou navegadores headless.
- **Decisão:** Não incluir automação web ou drivers de navegador no NucleoDTI Terminal, mantendo o foco exclusivo em SSH, SFTP, diagnóstico de rede TCP/UDP e CLI assistida por IA.
- **Motivo:** Evitar aumento drástico no tamanho do binário, quebras frequentes por mudanças de DOM em firmwares de terceiros e manutenção frágil de WebDrivers entre Windows e Linux.

---

## ADR-04 — SFTP Enxuto e Estável com `russh-sftp`

- **Contexto:** Transferências de arquivos rápidas durante suporte exigem um navegador SFTP confiável integrado à aba SSH, mas transformar o app em um gerenciador de arquivos completo (como FileZilla/WinSCP) aumentaria a complexidade desnecessariamente.
- **Decisão:** Manter o módulo SFTP (`src-tauri/src/sftp.rs` e `src/ui/sftpPanel.ts`) enxuto sobre `russh-sftp`, reutilizando a conexão `russh` já autenticada da aba ativa com abertura lazy do subsistema SFTP e suporte às operações essenciais: listar/navegar (`..`), upload, download, criar pasta, renomear e excluir.
- **Motivo:** Entregar cobertura prática para o dia a dia de servidores mantendo código pequeno, estável, 100% Rust puro e fácil de manter.

---

## ADR-05 — Chat IA Limpo (Resumo Final por Padrão) com Espelhamento Ao Vivo no Terminal

- **Contexto:** Agentes que exibem cada comando e saída bruta em múltiplos cards dentro de um painel lateral estreito poluem o histórico da conversa e dificultam a leitura do diagnóstico final.
- **Decisão:** Por padrão (`showAiCommandCards: false`), o Chat IA exibe apenas a linha compacta de progresso ao vivo durante a execução e o **resumo/resposta final** na conversa, enquanto todos os comandos e saídas executados pela IA são espelhados em tempo real diretamente no terminal `xterm.js` (`[IA] $ <comando>`). O usuário pode reativar os cards detalhados em **Configurações > IA** quando desejar.
- **Motivo:** Manter o chat focado em diagnóstico claro e acionável, ao mesmo tempo em que o operador acompanha transparência total de tudo que roda no servidor no próprio terminal.

---

## ADR-06 — Arquitetura de IA Resiliente (Multi-Provedor, Failover, `thought_signature` e Guarda `<tool_call>`)

- **Contexto:** APIs gratuitas e comerciais sofrem com rate limits (`429`), créditos esgotados (`402`), chaves expiradas (`401`/`403`), incompatibilidades de tool calling em modelos gratuitos (vazamento de `<tool_call>` em texto) e exigências específicas de novos modelos thinking do Google Gemini (`extra_content.google.thought_signature`).
- **Decisão:** Implementar um motor unificado em `src-tauri/src/ai.rs` com:
  1. Suporte nativo a **OpenRouter** e **Google Gemini** (endpoint oficial compatível com OpenAI).
  2. Rotação automática de múltiplas chaves por provedor com wrap-around e persistência da chave ativa.
  3. Fallback automático entre provedores na mesma requisição, com remoção de campos proprietários incompatíveis (`extra_content`, `thought_signature`) ao trocar de provedor.
  4. Preservação integral dos campos originais da mensagem do assistente e de `tool_calls` para modelos Gemini thinking (`gemini-4-hydrogen` e variantes); ao alternar para o Gemini com `tool_calls` anteriores sem assinatura (ou diante de HTTP 400 citando `thought_signature`), compactar automaticamente o histórico de tools em contexto textual e refazer a chamada de forma transparente.
  5. Detecção de `<tool_call>` / `<arg_key>` / `<function=` / JSON bruto de `run_ssh_command` vazado em texto: no Auto-Free, colocar o modelo em blacklist temporária em memória na sessão e pular para o próximo candidato/provedor; em modelo fixo manual, tentar 1 reenvio corretivo e, se persistir, orientar a troca do modelo sem exibir marcação bruta ao usuário.
- **Motivo:** Eliminar falhas abruptas no meio de diagnósticos longos, garantir continuidade mesmo em cotas gratuitas e manter compatibilidade transparente entre modelos heterogêneos.

---

## ADR-07 — Modo Contínuo Automático, Cancelamento Imediato, Anti-Loop e Resumo Obrigatório

- **Contexto:** Limites baixos de iterações (como 6 passos) interrompiam diagnósticos reais no meio, muitas vezes de forma silenciosa e sem retorno ao usuário, enquanto comandos demorados (como testes de velocidade/transferência) estouravam timeout curto de 20s.
- **Decisão:**
  1. Ativar por padrão o modo contínuo (`autoContinueUntilDone: true`, retrocompatível via `#[serde(default = "default_true")]`), parando apenas quando a IA conclui, o usuário clica no botão vermelho **Parar** (`ai_chat_cancel` via `CancelSignal`), todos os provedores/chaves falham ou entra a proteção anti-loop (**teto interno de 30 passos** ou **3 falhas consecutivas do mesmo comando**).
  2. Aumentar o timeout dos comandos SSH executados pela IA para **120s** com retorno claro de timeout no resultado da tool.
  3. Sempre que o loop pausar por limite ou anti-loop, executar uma **chamada final obrigatória sem tools** pedindo resumo do que foi coletado e do que falta, acompanhada de banner discreto Dark Navy com botão clicável **Continuar diagnostico**.
  4. Substituir o botão Enviar por um botão vermelho **Parar** durante a execução e exibir progresso vivo com passo, ação atual e tempo decorrido.
- **Motivo:** Permitir investigações completas de ponta a ponta sem microgerenciamento ("continue"), dando controle total de interrupção imediata ao operador e garantindo que o Chat IA nunca encerre em silêncio.
