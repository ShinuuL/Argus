//! Caracterização do orquestrador (skill `caracterizar`).
//!
//! Não julga se o comportamento está certo: fotografa o que o orquestrador faz
//! hoje, uma linha estável por verificação (`área | caso | valor`), para que
//! uma refatoração que mude comportamento apareça como diferença em
//! `testes/orquestrador/esperado.txt`.
//!
//! Roda só quando pedido (é `#[ignore]`):
//! `cargo test -q -p argus-core --lib caracterizacao_do_orquestrador -- --ignored`
//! e grava `testes/orquestrador/atual.txt` na raiz do repositório. Quem
//! compara é o Argus (`.argus/caracterizacao.json`); o teste não falha por
//! diferença.

use super::*;
use serde_json::json;

struct Linhas(Vec<String>);

impl Linhas {
    fn add(&mut self, area: &str, caso: &str, valor: impl std::fmt::Display) {
        // Uma verificação por linha: quebra de linha no valor vira `⏎`.
        let v = valor.to_string().replace("\r\n", "⏎").replace('\n', "⏎");
        self.0.push(format!("{area} | {caso} | {v}"));
    }
}

fn mostra<T: std::fmt::Debug>(v: T) -> String {
    format!("{v:?}")
}

/// Início e tamanho de um texto longo: muda se o texto mudar, sem despejar o texto todo.
fn resumo(t: &str) -> String {
    let ini: String = t.chars().take(48).collect();
    format!("{} chars · {ini}…", t.chars().count())
}

fn funcoes_puras(l: &mut Linhas) {
    // Notas de sistema
    let proj = Path::new("/proj/loja");
    for (caso, mode, mem, breve) in [
        ("direto", WorkMode::Direct, None, false),
        ("isolado", WorkMode::Isolated, None, false),
        ("direto+memoria", WorkMode::Direct, Some("MEM"), false),
        ("direto+memoria vazia", WorkMode::Direct, Some(""), false),
        ("isolado+memoria+breve", WorkMode::Isolated, Some("MEM"), true),
    ] {
        let n = compose_note(mode, proj, mem, breve);
        l.add("compose_note", caso, resumo(&n));
        l.add("compose_note", &format!("{caso}: tem MEM"), n.contains("MEM"));
        l.add("compose_note", &format!("{caso}: tem worktree"), n.contains("git worktree"));
    }
    l.add("isolation_note", "/proj/loja", resumo(&isolation_note(proj)));

    // Limites de uso
    l.add("rate_limit_key", "claude/five_hour", rate_limit_key("claude", "five_hour"));
    let rows = vec![
        ("ratelimit.claude.five_hour".to_string(), json!({"window":"five_hour","utilization":0.4,"resets_at":2000}).to_string()),
        ("ratelimit.claude.seven_day".to_string(), json!({"RateLimit":{"window":"seven_day","utilization":null,"resets_at":5000}}).to_string()),
        ("ratelimit.opencode.five_hour".to_string(), json!({"window":"five_hour","utilization":0.1,"resets_at":900}).to_string()),
        ("ratelimit.codex.x".to_string(), "não é json".to_string()),
        ("ratelimit.gemini.x".to_string(), json!({"utilization":0.2}).to_string()),
        ("ratelimit.semponto".to_string(), json!({"window":"w","utilization":0.3}).to_string()),
    ];
    for (k, v) in live_rate_limit_rows(rows.clone(), 1000) {
        l.add("live_rate_limit_rows", "agora=1000", format!("{k} -> {v}"));
    }
    l.add("live_rate_limits", "agora=1000: quantos", live_rate_limits(rows.clone(), 1000).len());
    l.add("providers_with_live_limits", "agora=1000", mostra(providers_with_live_limits(rows.clone(), 1000)));
    l.add("providers_with_live_limits", "agora=3000", mostra(providers_with_live_limits(rows, 3000)));
    let ant = json!({"RateLimit":{"window":"five_hour","utilization":0.97,"resets_at":100}}).to_string();
    for (caso, novo, reset, anterior) in [
        ("novo vale", Some(0.5), Some(100), Some(ant.as_str())),
        ("sem novo, mesmo ciclo", None, Some(100), Some(ant.as_str())),
        ("sem novo, ciclo novo", None, Some(200), Some(ant.as_str())),
        ("sem novo, sem anterior", None, Some(100), None),
        ("sem novo, anterior ilegível", None, Some(100), Some("{")),
    ] {
        l.add("manter_utilization", caso, mostra(manter_utilization(novo, reset, anterior)));
    }

    // Compactação
    for (caso, ctx, lim, idle) in [
        ("sem contexto", None, 100_000, None),
        ("limite 0", Some(500_000), 0, None),
        ("abaixo", Some(50_000), 100_000, None),
        ("no limite", Some(100_000), 100_000, None),
        ("acima", Some(150_000), 100_000, Some(10)),
        ("parada longa, contexto grande", Some(70_000), 100_000, Some(CACHE_TTL_SECS + 1)),
        ("parada longa, contexto pequeno", Some(10_000), 100_000, Some(CACHE_TTL_SECS + 1)),
        ("parada no limite do cache", Some(70_000), 100_000, Some(CACHE_TTL_SECS)),
        ("limite baixo, parada longa", Some(30_000), 30_000, Some(CACHE_TTL_SECS + 1)),
        ("limite baixo, abaixo, parada longa", Some(20_000), 30_000, Some(CACHE_TTL_SECS + 1)),
    ] {
        l.add("compact_reason", caso, mostra(compact_reason(ctx, lim, idle)));
    }
    for (caso, motivo, prov, bg, voo) in [
        ("claude livre", Some(CompactReason::Size), "claude", 0, 0),
        ("claude com fundo", Some(CompactReason::Idle), "claude", 2, 0),
        ("claude em voo", Some(CompactReason::Size), "claude", 0, 1),
        ("opencode", Some(CompactReason::Size), "opencode", 0, 0),
        ("sem motivo", None, "claude", 0, 0),
    ] {
        l.add("decide_compactar", caso, mostra(decide_compactar(motivo, prov, bg, voo)));
    }

    // Estados
    for st in [
        TaskState::Queued,
        TaskState::Running,
        TaskState::Completed,
        TaskState::Failed("x".into()),
        TaskState::Cancelled,
        TaskState::Applied,
        TaskState::Discarded,
    ] {
        l.add("turno_de", &mostra(&st), mostra(turno_de(&st)));
    }

    // Textos e números
    for n in [0u64, 7, 999, 1000, 12_345, 1_234_567] {
        l.add("int_pt", &n.to_string(), int_pt(n));
    }
    let mut p = crate::checkpoints::Pulados { arquivos: 1, bytes: 1_572_864, prefixos: Default::default() };
    p.prefixos.insert("target/".into());
    l.add("aviso_retrato_parcial", "1 arquivo", aviso_retrato_parcial(&p));
    p.arquivos = 1500;
    for d in ["a/", "b/", "c/", "d/"] {
        p.prefixos.insert(d.into());
    }
    l.add("aviso_retrato_parcial", "1500 arquivos, 5 pastas", aviso_retrato_parcial(&p));

    // Linha de comando e chaves
    let args: Vec<String> = [
        "-p", "--resume", "s1", "--allowedTools", "Bash(git:*)", "Read", "--permission-mode", "auto", "--add-dir", "/x",
        "--disallowedTools", "Bash(rm:*)", "--settings", "/t/s.json", "--model", "m",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    l.add("permission_args", "linha mista", permission_args(&args).join(" "));
    l.add("permission_args", "vazia", permission_args(&[]).join(" "));
    let pp = Path::new("C:\\Dev\\Loja\\");
    l.add("mode_key", "sem projeto", mode_key(None));
    // Minúsculas só no Windows: a linha diz se a regra do sistema foi seguida,
    // para o mesmo esperado servir aos dois.
    let regra = |k: String, prefixo: &str| {
        let cru = format!("{prefixo}:C:/Dev/Loja");
        if cfg!(windows) { k == cru.to_lowercase() } else { k == cru }
    };
    l.add("mode_key", "caixa: minúscula só no Windows", regra(mode_key(Some(pp)), "work_mode"));
    l.add("perm_key", "caixa: minúscula só no Windows", regra(perm_key(Some(pp)), "perm_mode"));
    l.add("git_key", "caixa: minúscula só no Windows", regra(git_key(Some(pp), "remote"), "git_remote"));
    // Preferência gravada em minúsculas antes de 10/12/2026 continua valendo.
    let db = Db::open_in_memory().unwrap();
    let pasta = Path::new("/Proj/Loja");
    let nova = mode_key(Some(pasta));
    db.set_setting(&nova.to_lowercase(), Some("direct")).unwrap();
    l.add("ler_pref", "só a chave antiga", mostra(ler_pref(&db, &nova, Some(pasta))));
    gravar_pref(&db, &nova, Some(pasta), Some("isolated")).unwrap();
    l.add("ler_pref", "depois de gravar", mostra(ler_pref(&db, &nova, Some(pasta))));
    gravar_pref(&db, &nova, Some(pasta), None).unwrap();
    l.add("ler_pref", "depois de apagar", mostra(ler_pref(&db, &nova, Some(pasta))));
    l.add("branch_name", "42", branch_name(42));
    l.add("worktree_path", "/proj/loja #42", worktree_path(proj, 42).to_string_lossy().replace('\\', "/"));
    for c in ["src/a.rs", "a\\b.rs", "", "/abs", "-x", "c:/x", "a/../b", "a//b", "./a"] {
        l.add("safe_rel", c, mostra(safe_rel(c).map_err(|e| e.to_string())));
    }

    // Ferramentas
    for t in [
        "Bash", "PowerShell", "shell", "run_terminal_cmd", "Read", "Edit", "Write", "MultiEdit", "apply_patch", "write_file",
        "Grep", "Agent", "",
    ] {
        l.add("roda_comando", t, roda_comando(t));
        l.add("mexe_em_arquivo", t, mexe_em_arquivo(t));
    }
    for (caso, input) in [
        ("command", json!({"command":"ls"})),
        ("cmd", json!({"cmd":"dir"})),
        ("command vazio, script", json!({"command":"  ","script":"x.sh"})),
        ("commandLine", json!({"commandLine":"pwsh"})),
        ("nenhum", json!({"path":"a"})),
        ("não texto", json!({"command":["ls"]})),
    ] {
        l.add("comando_de", caso, mostra(comando_de(&input)));
    }
    for c in ["git push --force origin main", "git status", "rm -rf /", ""] {
        l.add("acao_da_negacao", c, mostra(acao_da_negacao(c)));
    }
    let proj_abs = if cfg!(windows) { Path::new("C:\\raiz\\loja") } else { Path::new("/raiz/loja") };
    let wt = if cfg!(windows) { Path::new("C:\\wt\\loja-1") } else { Path::new("/wt/loja-1") };
    let abs = |s: &str| if cfg!(windows) { format!("C:{}", s.replace('/', "\\")) } else { s.to_string() };
    for (caso, nome, caminho) in [
        ("env relativo", "Read", ".env".to_string()),
        ("env.local", "Read", "config/.env.local".to_string()),
        ("pem", "read_file", "certs/x.pem".to_string()),
        ("ssh", "Read", abs("/home/u/.ssh/config")),
        ("dentro do projeto", "Read", abs("/raiz/loja/src/a.rs")),
        ("projeto vizinho", "Read", abs("/raiz/outro/a.rs")),
        ("dentro do worktree", "view", abs("/wt/loja-1/a.rs")),
        ("fora", "Read", abs("/etc/hosts")),
        ("relativo comum", "Read", "src/a.rs".to_string()),
        ("ferramenta de editar", "Edit", abs("/etc/hosts")),
        ("credentials.json", "Read", "credentials.json".to_string()),
    ] {
        let r = leitura_que_importa(nome, &json!({"file_path": caminho}), proj_abs, Some(wt));
        l.add("leitura_que_importa", caso, mostra(r.map(|(_, m)| m)));
    }
    l.add("leitura_que_importa", "campo filePath", mostra(leitura_que_importa("read", &json!({"filePath":".env"}), proj_abs, None).map(|(_, m)| m)));

    // Host da CLI
    for (c, e, k, f) in [
        (true, false, false, false),
        (false, true, true, false),
        (false, true, false, false),
        (true, true, true, true),
        (false, false, false, false),
    ] {
        l.add("host_survives_cancel", &format!("ack={c} fim={e} correl={k} eof={f}"), host_survives_cancel(c, e, k, f));
    }
    let id = host_message_id(7, 3);
    l.add("host_message_id", "formato", id.split('-').map(str::len).map(|n| n.to_string()).collect::<Vec<_>>().join("-"));
    l.add("host_message_id", "dois seguidos diferem", host_message_id(7, 3) != host_message_id(7, 3));

    // Título automático
    l.add(
        "deve_reavaliar_titulo",
        "1..=40",
        (1..=40u32).filter(|t| deve_reavaliar_titulo(*t)).map(|t| t.to_string()).collect::<Vec<_>>().join(","),
    );
    let hist = vec![
        AgentEvent::User("primeiro".into()),
        AgentEvent::Text("resposta 1".into()),
        AgentEvent::User("segundo".into()),
        AgentEvent::Text("parcial".into()),
        AgentEvent::Text("  ".into()),
        AgentEvent::Text("final".into()),
    ];
    l.add("ultima_troca", "dois pedidos", mostra(ultima_troca(&hist)));
    l.add("ultima_troca", "pedido sem resposta", mostra(ultima_troca(&hist[..3])));
    l.add(
        "ultima_troca",
        "resposta de pergunta",
        mostra(ultima_troca(&[
            AgentEvent::AskAnswered { text: "A".into(), picked: vec![], extra: vec![] },
            AgentEvent::Text("ok".into()),
        ])),
    );
    l.add("ultima_troca", "vazio", mostra(ultima_troca(&[])));

    // Diff
    let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ fn a\n-a\n+b\n@@ -10,1 +10,1 @@\n-c\n+d\n";
    l.add("hunk_patch", "segundo trecho", mostra(hunk_patch(diff, "@@ -10,1 +10,1 @@")));
    l.add("hunk_patch", "primeiro, com contexto", mostra(hunk_patch(diff, "@@ -1,2 +1,2 @@ fn a\r\n")));
    l.add("hunk_patch", "sumiu", mostra(hunk_patch(diff, "@@ -5,1 +5,1 @@")));

    // Fim do turno na trilha
    let res = |ok| AgentEvent::Result { ok, summary: String::new(), cost: None };
    let neg = AgentEvent::Denied { tool: "Bash".into(), command: "x".into(), reason: None };
    for (caso, evs) in [
        ("nada", vec![]),
        ("ok", vec![res(true)]),
        ("ok com negação", vec![neg.clone(), res(true)]),
        ("erro", vec![res(false)]),
        ("erro depois ok", vec![res(false), res(true)]),
    ] {
        let mut f = FimTurno::default();
        for e in &evs {
            f.anotar(e);
        }
        l.add("fim_turno", caso, format!("{} {:?} negacoes={}", f.fim(), f.resultado(), f.negacoes));
    }
}

/// Provedor que devolve uma gravação real do claude com o parser real.
struct Gravacao(PathBuf, crate::agents::claude::ClaudeProvider);
impl AgentProvider for Gravacao {
    fn id(&self) -> &str {
        "gravacao"
    }
    fn display_name(&self) -> &str {
        "Gravação"
    }
    fn detect(&self) -> Option<PathBuf> {
        None
    }
    fn login_status(&self) -> crate::agents::provider::LoginStatus {
        crate::agents::provider::LoginStatus::Unknown
    }
    fn login_command(&self) -> CommandSpec {
        CommandSpec::new("cmd")
    }
    fn task_command(&self, _p: &str, cwd: &Path, _s: Option<&str>, _o: &TurnOptions) -> CommandSpec {
        let f = self.0.to_string_lossy().into_owned();
        let c = if cfg!(windows) {
            CommandSpec::new("cmd").arg("/c").arg("type").arg(f.replace('/', "\\"))
        } else {
            CommandSpec::new("cat").arg(f)
        };
        c.cwd(cwd)
    }
    fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
        self.1.parse_line(l)
    }
}

/// Resumo estável de um evento: o tipo e, quando ajuda, um pedaço do conteúdo.
fn evento(e: &AgentEvent) -> String {
    match e {
        AgentEvent::Scoped { subagent, event } => format!("[{}] {}", &subagent[subagent.len().saturating_sub(6)..], evento(event)),
        AgentEvent::Text(t) => format!("Text {}", t.chars().take(40).collect::<String>()),
        AgentEvent::User(t) => format!("User {}", t.chars().take(40).collect::<String>()),
        AgentEvent::ToolUse { name, .. } => format!("ToolUse {name}"),
        AgentEvent::ToolResult { ok, output } => format!("ToolResult ok={ok} {}", output.chars().count()),
        AgentEvent::Result { ok, cost, .. } => format!("Result ok={ok} custo={}", cost.map_or("-".into(), |c| format!("{c:.6}"))),
        AgentEvent::SubagentEnd { ok, .. } => format!("SubagentEnd ok={ok}"),
        AgentEvent::Usage(u) => format!("Usage in={} out={}", u.input_tokens, u.output_tokens),
        outro => outro.kind().to_string(),
    }
}

async fn turno_gravado(l: &mut Linhas, fixture: &str) {
    let dir = tempfile::tempdir().unwrap();
    let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(fixture);
    let o = Orchestrator::with_db(vec![Arc::new(Gravacao(f, Default::default()))], Some(Db::open_in_memory().unwrap()));
    let id = o.submit(dir.path(), "gravacao", "pedido de teste").unwrap();
    let mut fim = None;
    for _ in 0..300 {
        let s = o.task(id).unwrap().state;
        if !matches!(s, TaskState::Queued | TaskState::Running) {
            fim = Some(s);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let area = format!("turno {fixture}");
    l.add(&area, "estado final", mostra(fim));
    let t = o.task(id).unwrap();
    l.add(&area, "turnos", t.turns);
    l.add(&area, "sessão", mostra(t.session_id));
    l.add(&area, "modo", mostra(t.mode));
    let hist = o.history(id);
    l.add(&area, "eventos", hist.len());
    for (i, e) in hist.iter().enumerate() {
        l.add(&area, &format!("evento {i:02}"), evento(e));
    }
    for s in o.subagents(id) {
        l.add(&area, "subagente", format!("{} {} done={}", &s.id[s.id.len().saturating_sub(6)..], s.subagent_type, s.done));
    }
}

#[tokio::test]
#[ignore = "caracterização: rode com --ignored; grava testes/orquestrador/atual.txt"]
async fn caracterizacao_do_orquestrador() {
    let mut l = Linhas(Vec::new());
    funcoes_puras(&mut l);
    turno_gravado(&mut l, "claude_subagent.jsonl").await;
    turno_gravado(&mut l, "claude_handback.jsonl").await;
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let saida = raiz.join("testes/orquestrador/atual.txt");
    std::fs::create_dir_all(saida.parent().unwrap()).unwrap();
    std::fs::write(&saida, l.0.join("\n") + "\n").unwrap();
    println!("{} verificações em {}", l.0.len(), saida.display());
}
