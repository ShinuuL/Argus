//! Título automático de uma sessão, gerado pelo próprio agente.
//!
//! Depois do primeiro turno o Argus roda uma chamada curta e separada da
//! conversa: o pedido do usuário e o começo da resposta entram, uma linha de
//! texto sai. É um processo de CLI a mais por conversa, no modelo mais barato
//! do provedor ([`AgentProvider::cheap_model`]), e **só** acontece em conversa
//! que ainda não tem título próprio. Depois, no 4º, 8º, 16º… turno, o título
//! automático é conferido contra a troca mais recente ([`prompt_reavaliar`]);
//! o título posto à mão nunca entra nessa conta.
//!
//! Por que não reaproveitar `run_turn`: aquele caminho grava ponto de retorno,
//! recado do mural, consumo e eventos na conversa. Nada disso vale para uma
//! pergunta que o usuário nunca vê. Aqui é spawn, lê a saída, mata no tempo
//! limite e pronto.
//!
//! Falhar é normal e silencioso: CLI ausente, tempo esgotado, resposta vazia ou
//! esquisita deixam a sessão sem título próprio, e a interface segue mostrando
//! a primeira linha do pedido, como sempre fez.

use super::provider::{AgentEvent, AgentProvider, CommandSpec};
use std::sync::Arc;
use std::time::Duration;

/// Tempo máximo da chamada. Um título é uma frase: se passou disso, a CLI
/// travou ou foi conversar, e o turno de verdade não pode esperar por isso.
pub const TIMEOUT: Duration = Duration::from_secs(45);

/// Quanto do pedido e da resposta vai na pergunta. O assunto da conversa está
/// no começo dos dois; mandar mais só encarece a chamada.
const MAX_TRECHO: usize = 1200;

/// Teto do nome gerado. O título posto à mão continua indo até
/// [`crate::agents::orchestrator::TITLE_MAX`]; o automático é para a aba e para
/// a lista de sessões, onde 60 caracteres sempre apareciam cortados.
pub const AUTO_MAX: usize = 36;

fn trecho(s: &str, max: usize) -> String {
    let s = s.trim();
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max { s.to_string() } else { chars[..max].iter().collect::<String>() + "…" }
}

/// A pergunta mandada ao modelo. Pede uma linha só e proíbe o enfeite que um
/// assistente costuma pôr em volta ("Claro! O título seria:").
pub fn prompt(pedido: &str, resposta: &str) -> String {
    format!(
        "Dê um nome curto para a conversa abaixo, em português do Brasil, para caber numa aba. \
Responda com o nome e nada mais: sem aspas, sem markdown, sem ponto final, sem explicação, sem prefixo como Título:. \
De 2 a 5 palavras e no máximo {} caracteres, sem artigo no começo. \
Diga o assunto concreto da conversa, não o que o agente fez (por exemplo: G Hub e RGB no Linux, Cálculo do ICMS ST, Login do app celular).\n\n\
PEDIDO DO USUÁRIO:\n{}\n\nRESPOSTA DO AGENTE:\n{}",
        AUTO_MAX,
        trecho(pedido, MAX_TRECHO),
        trecho(resposta, MAX_TRECHO)
    )
}

/// Resposta da reavaliação quando o assunto não mudou.
pub const MANTER: &str = "MANTER";

/// A pergunta da reavaliação: o nome atual e a troca mais recente. O modelo
/// devolve [`MANTER`] ou um nome novo, com as mesmas regras de [`prompt`].
/// Pende para manter: mudança pequena de rumo dentro do mesmo assunto não
/// deve trocar o nome da aba que o usuário já reconhece.
pub fn prompt_reavaliar(atual: &str, pedido: &str, resposta: &str) -> String {
    format!(
        "Uma conversa tem o nome abaixo. Veja o pedido e a resposta mais recentes e diga se o nome ainda serve. \
Se a conversa continua no mesmo assunto, ou só avançou dentro dele, responda apenas {MANTER}. \
Se o assunto mudou de verdade, responda com um nome novo, em português do Brasil, para caber numa aba: \
sem aspas, sem markdown, sem ponto final, sem explicação, de 2 a 5 palavras e no máximo {} caracteres, sem artigo no começo.\n\n\
NOME ATUAL:\n{}\n\nPEDIDO MAIS RECENTE:\n{}\n\nRESPOSTA MAIS RECENTE:\n{}",
        AUTO_MAX,
        trecho(atual, 200),
        trecho(pedido, MAX_TRECHO),
        trecho(resposta, MAX_TRECHO)
    )
}

/// A reavaliação manda ficar com o nome: [`MANTER`] ou o próprio nome atual
/// de volta (sem diferença de caixa).
pub fn mantem(novo: &str, atual: &str) -> bool {
    let n = novo.trim();
    n.eq_ignore_ascii_case(MANTER) || n.to_lowercase() == atual.trim().to_lowercase()
}

/// Transforma a resposta crua no título, ou `None` quando não dá para usar.
///
/// O modelo quase sempre responde certo, mas as sobras são previsíveis: aspas
/// em volta, `Título:` na frente, um `#` de markdown, uma segunda linha
/// explicando. Tudo isso cai aqui, e o que sobra é cortado em
/// [`crate::agents::orchestrator::TITLE_MAX`].
pub fn clean(raw: &str) -> Option<String> {
    let linha = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut t = linha.trim_start_matches('#').trim().to_string();
    for prefixo in ["título:", "titulo:", "title:"] {
        if t.to_lowercase().starts_with(prefixo) {
            t = t[prefixo.len()..].trim().to_string();
        }
    }
    t = t.trim_matches(|c| c == '"' || c == '\'' || c == '`' || c == '*').trim().to_string();
    t = t.trim_end_matches('.').trim().to_string();
    t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    // Frase inteira em vez de título: o modelo ignorou o pedido. Melhor ficar
    // com a primeira linha do pedido do que com um parágrafo na aba.
    let chars: Vec<char> = t.chars().collect();
    if chars.is_empty() || chars.len() > 160 {
        return None;
    }
    let max = super::orchestrator::TITLE_MAX;
    Some(if chars.len() > max { chars[..max].iter().collect() } else { t })
}

/// Roda a chamada e devolve o título já limpo. `spec` tem o prompt no `stdin`.
pub async fn run(spec: CommandSpec, prov: Arc<dyn AgentProvider>) -> Option<String> {
    let saida = tokio::time::timeout(TIMEOUT, capture(spec)).await.ok()??;
    let eventos: Vec<AgentEvent> = saida.lines().flat_map(|l| prov.parse_line(l)).collect();
    clean(&texto_da_resposta(&eventos))
}

/// O texto da resposta. A CLI do claude manda o mesmo texto duas vezes: em
/// pedaços (`TextDelta`, do stream) e inteiro (`Text`, da mensagem final).
/// Juntar os dois gravava o título repetido ("Assunto XAssunto X"). Vale o
/// texto inteiro quando existe; os pedaços só servem para CLI que não manda o
/// inteiro.
fn texto_da_resposta(eventos: &[AgentEvent]) -> String {
    let inteiro = eventos.iter().find_map(|e| match e {
        AgentEvent::Text(t) if !t.trim().is_empty() => Some(t.clone()),
        _ => None,
    });
    inteiro.unwrap_or_else(|| {
        eventos
            .iter()
            .filter_map(|e| match e {
                AgentEvent::TextDelta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    })
}

/// Sobe o processo, manda o prompt pelo stdin e junta a saída padrão.
async fn capture(spec: CommandSpec) -> Option<String> {
    use tokio::io::AsyncWriteExt;

    let mut cmd = tokio::process::Command::new(&spec.program);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(&spec.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        // A CLI fala bastante no stderr e nada disso interessa a um título.
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    // `tokio::process::Command` tem `creation_flags` próprio, sem o trait do std.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut filho = cmd.spawn().ok()?;
    if let Some(texto) = &spec.stdin {
        if let Some(mut entrada) = filho.stdin.take() {
            let _ = entrada.write_all(texto.as_bytes()).await;
            let _ = entrada.shutdown().await;
        }
    }
    let out = filho.wait_with_output().await.ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pedaços e mensagem inteira com o mesmo texto: o título sai uma vez só.
    #[test]
    fn texto_inteiro_vence_os_pedacos() {
        let ev = vec![
            AgentEvent::TextDelta("G Hub e ".into()),
            AgentEvent::TextDelta("RGB no Linux".into()),
            AgentEvent::Text("G Hub e RGB no Linux".into()),
        ];
        assert_eq!(texto_da_resposta(&ev), "G Hub e RGB no Linux");
        let so_pedacos = vec![AgentEvent::TextDelta("Cálculo ".into()), AgentEvent::TextDelta("do ICMS".into())];
        assert_eq!(texto_da_resposta(&so_pedacos), "Cálculo do ICMS");
    }

    /// O que o modelo costuma devolver em volta do título.
    #[test]
    fn limpa_o_enfeite_da_resposta() {
        for (bruto, esperado) in [
            ("Ajuste do cálculo de ICMS ST", "Ajuste do cálculo de ICMS ST"),
            ("\"Ajuste do cálculo de ICMS ST\"", "Ajuste do cálculo de ICMS ST"),
            ("Título: Ajuste do cálculo de ICMS ST", "Ajuste do cálculo de ICMS ST"),
            ("título: Ajuste do cálculo", "Ajuste do cálculo"),
            ("# Ajuste do cálculo", "Ajuste do cálculo"),
            ("**Ajuste do cálculo**", "Ajuste do cálculo"),
            ("Ajuste do cálculo.", "Ajuste do cálculo"),
            ("`Ajuste do cálculo`", "Ajuste do cálculo"),
            ("\n\n  Ajuste   do cálculo \nsegunda linha ignorada", "Ajuste do cálculo"),
        ] {
            assert_eq!(clean(bruto).as_deref(), Some(esperado), "bruto: {bruto}");
        }
    }

    /// Sem título utilizável, a sessão continua sem título próprio.
    #[test]
    fn recusa_o_que_nao_e_titulo() {
        assert_eq!(clean(""), None);
        assert_eq!(clean("   \n  "), None);
        assert_eq!(clean("\"\""), None);
        // Parágrafo: o modelo ignorou o pedido de uma linha curta.
        assert_eq!(clean(&"palavra ".repeat(40)), None);
    }

    /// Título comprido é cortado no mesmo teto do renomear à mão, por
    /// caracteres (um acento no limite não pode partir o UTF-8).
    #[test]
    fn corta_no_teto() {
        let longo = "ção ".repeat(30);
        let t = clean(&longo).unwrap();
        assert_eq!(t.chars().count(), super::super::orchestrator::TITLE_MAX);
    }

    /// "MANTER" ou o nome atual de volta não trocam o título.
    #[test]
    fn reavaliacao_reconhece_manter() {
        assert!(mantem("MANTER", "Cálculo do ICMS"));
        assert!(mantem("manter", "Cálculo do ICMS"));
        assert!(mantem("cálculo do icms", "Cálculo do ICMS"));
        assert!(!mantem("Login do app celular", "Cálculo do ICMS"));
        let p = prompt_reavaliar("Cálculo do ICMS", &"a".repeat(5000), "b");
        assert!(p.contains("NOME ATUAL:\nCálculo do ICMS") && p.contains(MANTER));
        assert!(p.chars().count() < 2 * MAX_TRECHO + 800);
    }

    /// A pergunta não vaza o histórico inteiro nem perde o assunto.
    #[test]
    fn pergunta_limita_os_trechos() {
        let p = prompt(&"a".repeat(5000), &"b".repeat(5000));
        assert!(p.contains("PEDIDO DO USUÁRIO:") && p.contains("RESPOSTA DO AGENTE:"));
        assert!(p.chars().count() < 2 * MAX_TRECHO + 600);
        assert!(p.contains('…'), "trecho comprido devia ser cortado");
    }
}
