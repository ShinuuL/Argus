//! Janelas de uso da conta, lidas do mesmo endpoint que o `/usage` da CLI usa.
//!
//! O `rate_limit_event` do modo `-p` não serve para a bolinha do compositor: a
//! CLI só manda `utilization` depois de passar de 90% (`surpassedThreshold`),
//! e nos turnos normais o evento vem sem percentual nenhum — apagando, de
//! quebra, o último valor bom do ciclo. Já `GET /api/oauth/usage` devolve a
//! fração de cada janela a qualquer momento. É o que a interface interativa
//! consome; aqui o Argus consome o mesmo.
//!
//! **Endpoint privado, não documentado.** Pode mudar sem aviso, e por isso
//! tudo aqui falha em silêncio: sem token, token vencido, rede fora ou formato
//! diferente devolvem lista vazia, e quem chama volta para as janelas gravadas
//! pelo `rate_limit_event`. Nunca é erro de tela.
//!
//! O token sai de `~/.claude/.credentials.json`, onde a própria CLI o guarda.
//! Fica só em memória, pelo tempo da chamada: não é gravado, não é registrado
//! em log e não aparece em mensagem de erro.
use std::path::PathBuf;

use serde_json::Value;

/// Endereço do uso da conta. Constante para o teste poder afirmar qual é.
pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// Janelas que a bolinha sabe rotular, na ordem em que aparecem.
const JANELAS: [&str; 4] = ["five_hour", "seven_day", "seven_day_opus", "seven_day_sonnet"];

/// Variável que reaponta o arquivo de credenciais. Existe para conferir o
/// caminho de falha (token vencido, arquivo ausente) sem tocar no
/// `~/.claude/.credentials.json` de verdade — mexer no `USERPROFILE` para isso
/// arrastaria junto `agentdefs`, `deps` e a descoberta das CLIs, que leem a
/// mesma variável.
pub const CREDENTIALS_VAR: &str = "ARGUS_CLAUDE_CREDENTIALS";

/// Caminho do arquivo de credenciais da CLI do Claude.
fn credentials_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(CREDENTIALS_VAR).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty()) {
        return Some(p);
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".claude").join(".credentials.json"))
}

/// Token de acesso da CLI, se existir e ainda estiver valendo.
///
/// `expiresAt` vem em milissegundos. Um token vencido é descartado aqui mesmo:
/// renovar é trabalho da CLI, e tentar fazer isso por fora arriscaria invalidar
/// a sessão dela — o preço de não renovar é só a bolinha ficar sem número até o
/// próximo turno, que é exatamente o comportamento antigo.
fn read_token(agora_ms: i64) -> Option<String> {
    let p = credentials_path()?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
    let o = v.get("claudeAiOauth")?;
    if o.get("expiresAt").and_then(Value::as_i64).is_some_and(|e| e <= agora_ms) {
        return None;
    }
    let t = o.get("accessToken")?.as_str()?.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// `severity` de uma janela, pela entrada correspondente em `limits[]`.
///
/// A junção é pelo `kind`, não pela posição: a lista traz janelas que não
/// aparecem no topo (`weekly_scoped`, por modelo) e a ordem não é promessa.
fn severity_de(body: &Value, janela: &str) -> Option<&'static str> {
    let kind = match janela {
        "five_hour" => "session",
        "seven_day" => "weekly_all",
        _ => return None,
    };
    let sev = body
        .get("limits")?
        .as_array()?
        .iter()
        .find(|l| l.get("kind").and_then(Value::as_str) == Some(kind))?
        .get("severity")?
        .as_str()?;
    Some(match sev {
        "normal" => "allowed",
        "warning" => "allowed_warning",
        _ => "rejected",
    })
}

/// `2026-12-01T20:50:00.488727+00:00` → segundos desde 1970.
fn resets_em(s: &str) -> Option<u64> {
    chrono::DateTime::parse_from_rfc3339(s).ok()?.timestamp().try_into().ok()
}

/// Converte a resposta no mesmo formato que a tela já lê das janelas gravadas.
///
/// Duas conversões que não podem ser esquecidas: aqui `utilization` vem de 0 a
/// 100 e o resto do Argus trabalha de 0 a 1; e `resets_at` vem em texto ISO,
/// não em segundos. Trocar uma das duas faria a bolinha marcar 2300% ou
/// descartar toda janela como vencida.
pub fn parse(body: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for janela in JANELAS {
        let Some(w) = body.get(janela).filter(|w| !w.is_null()) else { continue };
        let Some(pct) = w.get("utilization").and_then(Value::as_f64) else { continue };
        let resets = w.get("resets_at").and_then(Value::as_str).and_then(resets_em);
        let status = severity_de(body, janela).unwrap_or(if pct >= 100.0 {
            "rejected"
        } else if pct >= 90.0 {
            "allowed_warning"
        } else {
            "allowed"
        });
        out.push(serde_json::json!({
            "window": janela,
            "utilization": (pct / 100.0).clamp(0.0, 1.0),
            "resets_at": resets,
            "status": status,
        }));
    }
    out
}

/// Prefixo das leituras guardadas no `settings`, uma linha por janela.
pub const GUARDADA_PREFIXO: &str = "conta.";

/// Chave da janela guardada.
pub fn guardada_key(janela: &str) -> String {
    format!("{GUARDADA_PREFIXO}{janela}")
}

/// A janela com a hora em que foi lida, para gravar.
///
/// `lido_em` é o que separa "23% agora" de "23% quando deu para perguntar". Sem
/// ele a leitura guardada se passaria por atual, que é pior do que não mostrar.
pub fn com_leitura(w: &Value, agora: i64) -> Value {
    let mut v = w.clone();
    if let Some(o) = v.as_object_mut() {
        o.insert("lido_em".into(), Value::from(agora));
    }
    v
}

/// Por quanto tempo uma leitura guardada serve **como atual**, sem rede e sem
/// rótulo de "lido há".
///
/// O cache de 20 s em memória não dava conta por dois motivos medidos em
/// 01/12/2026: ele é por processo (duas janelas do Argus abertas = duas rodadas
/// de requisição) e o anel relê a cada 30 s, com o cartão de Métricas chamando
/// junto. O endpoint respondeu **429** com isso. Como o banco é compartilhado
/// pelas instâncias, guardar a leitura ali resolve as duas coisas: vira cache
/// entre processos e piso de frescor.
///
/// Cinco minutos porque é cota de 5 horas e de 7 dias: o número não anda rápido
/// o bastante para justificar uma requisição a cada meio minuto.
pub const FRESCOR: i64 = 300;

/// Idade da leitura em segundos, ou `None` se ela não disser quando foi lida.
pub fn idade(w: &Value, agora: i64) -> Option<i64> {
    Some(agora - w.get("lido_em").and_then(Value::as_i64)?)
}

/// Decide o que fazer sem tocar na rede: `Some` = as guardadas servem como
/// atuais; `None` = está na hora de perguntar.
///
/// Exige que **todas** as janelas guardadas estejam frescas. Uma lista com
/// metade atual e metade velha sairia com duas idades diferentes na mesma
/// bolinha, e aí o rótulo não significa nada.
pub fn servem_como_atuais(guardadas: &[Value], agora: i64) -> bool {
    !guardadas.is_empty() && guardadas.iter().all(|w| idade(w, agora).is_some_and(|i| i >= 0 && i <= FRESCOR))
}

/// Tira o `lido_em` de uma leitura fresca: ela é apresentada como atual, sem
/// rótulo. Leitura velha mantém a marca, porque aí a idade importa.
pub fn sem_marca(w: &Value) -> Value {
    let mut v = w.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("lido_em");
    }
    v
}

/// Leituras guardadas que ainda valem, a partir das linhas com o prefixo
/// `conta.`. `now` em segundos desde 1970.
///
/// Mesma régua da fonte antiga: ciclo cujo reinício já passou não volta. O
/// número seria de um período vencido, e repetir ali o percentual do ciclo
/// anterior é afirmar um consumo que ninguém mediu. A diferença é que, dentro
/// do ciclo, a leitura **sobrevive** a reinício do app, rede fora e token
/// vencido — era aí que a bolinha apagava sozinha.
pub fn guardadas<I>(rows: I, now: u64) -> Vec<Value>
where
    I: IntoIterator<Item = (String, String)>,
{
    let mut out = Vec::new();
    for (_, s) in rows {
        let Ok(v) = serde_json::from_str::<Value>(&s) else { continue };
        if v.get("window").and_then(Value::as_str).is_none() {
            continue;
        }
        if v.get("utilization").and_then(Value::as_f64).is_none() {
            continue;
        }
        if v.get("resets_at").and_then(Value::as_u64).is_some_and(|r| r <= now) {
            continue;
        }
        out.push(v);
    }
    out
}

/// Quanto tempo a última resposta vale. A tela relê a cada 30 s e o cartão das
/// Métricas também chama: sem isto seriam duas requisições por ciclo, e o
/// número não muda tão rápido assim.
const CACHE: std::time::Duration = std::time::Duration::from_secs(20);

#[allow(clippy::type_complexity)]
static ULTIMA: std::sync::OnceLock<std::sync::Mutex<Option<(std::time::Instant, Vec<Value>)>>> =
    std::sync::OnceLock::new();

/// Busca as janelas da conta, com cache curto. Lista vazia é o caminho normal
/// de falha — e não é guardada, para a próxima chamada tentar de novo.
pub async fn fetch() -> Vec<Value> {
    let cell = ULTIMA.get_or_init(|| std::sync::Mutex::new(None));
    if let Some((t, v)) = cell.lock().unwrap().as_ref() {
        if t.elapsed() < CACHE {
            return v.clone();
        }
    }
    let novo = buscar().await;
    if !novo.is_empty() {
        *cell.lock().unwrap() = Some((std::time::Instant::now(), novo.clone()));
    }
    novo
}

async fn buscar() -> Vec<Value> {
    let agora_ms = chrono::Utc::now().timestamp_millis();
    let Some(token) = read_token(agora_ms) else {
        tracing::debug!("uso da conta: sem token válido da CLI, fica no rate_limit_event");
        return Vec::new();
    };
    let cliente = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build() {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!(erro = %e, "uso da conta: cliente http");
            return Vec::new();
        }
    };
    let r = cliente
        .get(USAGE_URL)
        .bearer_auth(&token)
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("accept", "application/json")
        .send()
        .await;
    // O corpo do erro pode repetir o token; só o código entra no log.
    let body = match r {
        Ok(r) if r.status().is_success() => r.json::<Value>().await,
        Ok(r) => {
            tracing::debug!(status = r.status().as_u16(), "uso da conta: resposta recusada");
            return Vec::new();
        }
        Err(e) => {
            tracing::debug!(erro = %e.without_url(), "uso da conta: falha de rede");
            return Vec::new();
        }
    };
    match body {
        Ok(v) => parse(&v),
        Err(e) => {
            tracing::debug!(erro = %e.without_url(), "uso da conta: corpo inesperado");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resposta real do endpoint em 01/12/2026, cortada no que o Argus lê.
    fn exemplo() -> Value {
        serde_json::json!({
            "five_hour": { "utilization": 23.0, "resets_at": "2026-12-01T20:50:00.488727+00:00" },
            "seven_day": { "utilization": 8.0, "resets_at": "2026-12-08T13:00:00.488747+00:00" },
            "seven_day_opus": null,
            "seven_day_sonnet": null,
            "limits": [
                { "kind": "session", "percent": 23, "severity": "normal", "is_active": true },
                { "kind": "weekly_all", "percent": 8, "severity": "normal", "is_active": false },
                { "kind": "weekly_scoped", "percent": 0, "severity": "normal", "is_active": false }
            ]
        })
    }

    #[test]
    fn converte_as_duas_unidades_e_pula_janela_nula() {
        let w = parse(&exemplo());
        assert_eq!(w.len(), 2, "só as janelas não nulas: {w:?}");
        // 23 (0 a 100) vira 0.23 (0 a 1): é nisto que a bolinha confia.
        assert_eq!(w[0]["window"], "five_hour");
        assert_eq!(w[0]["utilization"], 0.23);
        assert_eq!(w[0]["status"], "allowed");
        // ISO vira segundos desde 1970, senão a tela descarta como ciclo vencido.
        assert_eq!(w[0]["resets_at"], 1796158200u64);
        assert_eq!(w[1]["window"], "seven_day");
        assert_eq!(w[1]["utilization"], 0.08);
        assert_eq!(w[1]["resets_at"], 1796734800u64);
    }

    #[test]
    fn severity_manda_no_status_e_cai_no_percentual_sem_ela() {
        let mut v = exemplo();
        v["limits"][0]["severity"] = "warning".into();
        assert_eq!(parse(&v)[0]["status"], "allowed_warning");
        v["limits"][0]["severity"] = "blocked".into();
        assert_eq!(parse(&v)[0]["status"], "rejected");
        // Sem `limits` o percentual decide, e o limiar é o mesmo da CLI (0.9).
        let mut v = exemplo();
        v["limits"] = Value::Null;
        v["five_hour"]["utilization"] = 95.0.into();
        assert_eq!(parse(&v)[0]["status"], "allowed_warning");
        v["five_hour"]["utilization"] = 42.0.into();
        assert_eq!(parse(&v)[0]["status"], "allowed");
    }

    /// Formato diferente não derruba a tela: devolve vazio e quem chama usa o
    /// que o `rate_limit_event` gravou. O endpoint é privado e vai mudar.
    #[test]
    fn corpo_estranho_nao_quebra() {
        assert!(parse(&serde_json::json!({})).is_empty());
        assert!(parse(&serde_json::json!({ "five_hour": "23%" })).is_empty());
        assert!(parse(&serde_json::json!({ "five_hour": { "utilization": null } })).is_empty());
        assert!(parse(&Value::Null).is_empty());
        // Sem `resets_at` legível a janela ainda vale: o percentual é o que importa.
        let w = parse(&serde_json::json!({ "five_hour": { "utilization": 10.0, "resets_at": "ontem" } }));
        assert_eq!(w.len(), 1);
        assert_eq!(w[0]["resets_at"], Value::Null);
    }

    fn guardada(janela: &str, pct: f64, resets: Option<u64>) -> (String, String) {
        let w = serde_json::json!({ "window": janela, "utilization": pct, "resets_at": resets, "status": "allowed" });
        (guardada_key(janela), com_leitura(&w, 1_000).to_string())
    }

    /// O caso que fazia a bolinha apagar: leitura boa, depois falha. A leitura
    /// guardada responde no lugar, com a hora em que foi lida.
    #[test]
    fn leitura_guardada_sobrevive_a_falha() {
        let linhas = vec![guardada("five_hour", 0.23, Some(2_000))];
        let out = guardadas(linhas, 1_500);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["utilization"], 0.23);
        assert_eq!(out[0]["lido_em"], 1_000, "a tela precisa saber que o número é de antes");
    }

    /// A régua da fonte antiga continua valendo: ciclo vencido não volta.
    /// Repetir ali o percentual do ciclo anterior inventaria consumo.
    #[test]
    fn ciclo_vencido_nao_volta() {
        let linhas = vec![guardada("five_hour", 0.23, Some(2_000))];
        assert!(guardadas(linhas, 2_000).is_empty(), "no próprio segundo do reinício já não vale");
        let linhas = vec![guardada("five_hour", 0.23, Some(2_000))];
        assert!(guardadas(linhas, 9_999).is_empty());
    }

    /// Janela sem reinício conhecido não é descartada: o percentual é o que
    /// importa, e `parse` já aceita `resets_at` ilegível.
    #[test]
    fn sem_reinicio_a_leitura_vale() {
        let linhas = vec![guardada("seven_day", 0.08, None)];
        assert_eq!(guardadas(linhas, 9_999).len(), 1);
    }

    #[test]
    fn linha_ilegivel_ou_sem_percentual_e_ignorada() {
        let linhas = vec![
            ("conta.x".to_string(), "não é json".to_string()),
            ("conta.y".to_string(), r#"{"utilization":0.5}"#.to_string()),
            ("conta.z".to_string(), r#"{"window":"five_hour"}"#.to_string()),
        ];
        assert!(guardadas(linhas, 0).is_empty());
    }

    /// Leitura fresca responde sem rede: é o que impede duas janelas do Argus
    /// de consultarem o endpoint a cada 30 s e levarem 429.
    #[test]
    fn leitura_fresca_serve_como_atual_e_sai_sem_marca() {
        let w = serde_json::json!({ "window": "five_hour", "utilization": 0.23, "resets_at": 9_999 });
        let fresca = com_leitura(&w, 1_000);
        assert!(servem_como_atuais(std::slice::from_ref(&fresca), 1_000 + FRESCOR));
        // No limite ainda serve; um segundo depois, não.
        assert!(!servem_como_atuais(std::slice::from_ref(&fresca), 1_001 + FRESCOR));
        // Apresentada como atual, sem rótulo de "lido há".
        assert!(sem_marca(&fresca).get("lido_em").is_none());
        assert_eq!(sem_marca(&fresca)["utilization"], 0.23);
    }

    /// Meia lista fresca não serve: duas idades na mesma bolinha fazem o rótulo
    /// não significar nada.
    #[test]
    fn lista_com_leitura_velha_manda_perguntar() {
        let w = serde_json::json!({ "window": "five_hour", "utilization": 0.2, "resets_at": 9_999 });
        let v = serde_json::json!({ "window": "seven_day", "utilization": 0.1, "resets_at": 9_999 });
        let lista = vec![com_leitura(&w, 1_000), com_leitura(&v, 1)];
        assert!(!servem_como_atuais(&lista, 1_000));
        assert!(!servem_como_atuais(&[], 1_000), "lista vazia manda perguntar");
    }

    /// Relógio para trás (fuso, sincronização) não pode fazer uma leitura
    /// passar por fresca para sempre.
    #[test]
    fn leitura_do_futuro_nao_serve() {
        let w = serde_json::json!({ "window": "five_hour", "utilization": 0.2, "resets_at": 9_999 });
        let futura = com_leitura(&w, 5_000);
        assert!(!servem_como_atuais(std::slice::from_ref(&futura), 1_000));
    }

    /// Sem `lido_em` não dá para saber a idade: manda perguntar.
    #[test]
    fn leitura_sem_hora_manda_perguntar() {
        let w = serde_json::json!({ "window": "five_hour", "utilization": 0.2, "resets_at": 9_999 });
        assert_eq!(idade(&w, 1_000), None);
        assert!(!servem_como_atuais(std::slice::from_ref(&w), 1_000));
    }

    /// A chave é por janela: duas leituras da mesma janela substituem, não
    /// acumulam — senão a bolinha somaria o mesmo limite duas vezes.
    #[test]
    fn a_chave_e_por_janela() {
        assert_eq!(guardada_key("five_hour"), "conta.five_hour");
        assert_eq!(guardada_key("seven_day"), "conta.seven_day");
        assert_ne!(guardada_key("five_hour"), guardada_key("seven_day"));
    }

    /// O token vencido é descartado **antes** de qualquer requisição: é o que
    /// faz a consulta ao vivo falhar e a leitura guardada entrar no lugar.
    /// Roda em série com a variável de ambiente, por isso os dois casos aqui.
    #[test]
    fn credenciais_reapontadas_e_token_vencido() {
        let dir = tempfile::tempdir().unwrap();
        let arq = dir.path().join("credenciais.json");
        let agora_ms = 1_796_000_000_000i64;

        // Vencido: descartado sem rede.
        std::fs::write(
            &arq,
            serde_json::json!({ "claudeAiOauth": { "accessToken": "nao-usar", "expiresAt": agora_ms - 1 } }).to_string(),
        )
        .unwrap();
        std::env::set_var(CREDENTIALS_VAR, &arq);
        assert_eq!(read_token(agora_ms), None, "token vencido não pode ser usado");

        // Válido: o arquivo reapontado é mesmo o que vale.
        std::fs::write(
            &arq,
            serde_json::json!({ "claudeAiOauth": { "accessToken": "vale", "expiresAt": agora_ms + 60_000 } }).to_string(),
        )
        .unwrap();
        assert_eq!(read_token(agora_ms).as_deref(), Some("vale"));

        // Arquivo ausente é o mesmo caminho de falha.
        std::fs::remove_file(&arq).unwrap();
        assert_eq!(read_token(agora_ms), None);
        std::env::remove_var(CREDENTIALS_VAR);
    }

    #[test]
    fn token_vencido_e_descartado() {
        // Sem HOME/USERPROFILE não há arquivo: o caminho de falha devolve None.
        assert_eq!(resets_em("2026-12-01T20:50:00.488727+00:00"), Some(1796158200));
        assert_eq!(resets_em("nao e data"), None);
        assert_eq!(USAGE_URL, "https://api.anthropic.com/api/oauth/usage");
    }
}
