//! Gravação da trilha num arquivo de texto, por um tempo escolhido.
//!
//! Serve para levar embora o que aconteceu numa janela curta — mandar para
//! alguém, anexar a um chamado, comparar dois dias. A trilha continua sendo a
//! fonte; isto é uma cópia legível do que entrou nela enquanto a gravação
//! esteve ligada.
//!
//! Três decisões que valem explicar:
//!
//! - **Começa do presente.** A gravação anota o último `seq` no instante em que
//!   liga e só copia o que vier depois. Quem quer o passado usa a exportação,
//!   que é para isso; misturar os dois faria um arquivo que diz "gravado às
//!   15h" com eventos das 9h dentro.
//! - **Acrescenta, nunca reescreve.** O arquivo é aberto em modo `append` a
//!   cada volta. Se o app fechar no meio, o que já saiu está no disco.
//! - **Para sozinha.** Toda gravação tem prazo. Uma gravação esquecida ligada
//!   vira um arquivo que cresce sem ninguém olhando, e o conteúdo da trilha
//!   não é pouco.
//!
//! O arquivo é texto, uma linha por evento, legível sem ferramenta. Nenhum
//! campo novo aparece aqui: o `details` já passou pela redação da trilha ao ser
//! gravado, então o que não podia estar lá também não está no arquivo.

use crate::audit::{Filter, Record};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Prazo mínimo e máximo, em minutos. O teto não é desconfiança: é o tamanho
/// que um arquivo de texto ainda tem quando alguém for lê-lo.
pub const MIN_MINUTOS: i64 = 1;
pub const MAX_MINUTOS: i64 = 240;
/// Quantos eventos uma volta do laço copia. Acima disso, sobra para a próxima.
const LOTE: usize = 500;

/// Uma gravação em andamento (ou a última que terminou).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Gravacao {
    pub arquivo: PathBuf,
    /// Quando ligou e quando para (segundos desde 1970).
    pub inicio: i64,
    pub fim: i64,
    /// Último `seq` já copiado. Começa no do instante em que ligou.
    pub ultimo_seq: i64,
    pub eventos: usize,
    /// Ainda está gravando.
    pub ativa: bool,
}

impl Gravacao {
    pub fn restam(&self, agora: i64) -> i64 {
        (self.fim - agora).max(0)
    }
}

static ATUAL: Mutex<Option<Gravacao>> = Mutex::new(None);

fn atual() -> std::sync::MutexGuard<'static, Option<Gravacao>> {
    ATUAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Estado de agora (None = nunca houve gravação nesta sessão do app).
pub fn estado() -> Option<Gravacao> {
    atual().clone()
}

/// Nome do arquivo de uma gravação começada em `inicio`.
///
/// Sem dois-pontos nem espaço: é nome de arquivo no Windows, e o usuário vai
/// anexar isso em algum lugar.
pub fn nome_de(inicio: i64) -> String {
    let t = chrono::DateTime::from_timestamp(inicio, 0).unwrap_or_default().with_timezone(&chrono::Local);
    format!("auditoria-{}.txt", t.format("%Y%m%d-%H%M%S"))
}

/// Liga a gravação por `minutos`, escrevendo em `pasta`.
///
/// Recusa se já houver uma ativa: duas gravações ao mesmo tempo dividiriam os
/// eventos entre dois arquivos, e nenhum dos dois teria a janela inteira.
pub fn comecar(pasta: &Path, minutos: i64, agora: i64) -> Result<Gravacao, String> {
    if !(MIN_MINUTOS..=MAX_MINUTOS).contains(&minutos) {
        return Err(format!("Escolha de {MIN_MINUTOS} a {MAX_MINUTOS} minutos."));
    }
    let mut g = atual();
    if g.as_ref().is_some_and(|a| a.ativa && a.fim > agora) {
        return Err("Já existe uma gravação em andamento.".into());
    }
    let trilha = crate::audit::global().ok_or("A trilha de auditoria não está disponível.")?;
    // De onde começar: o último evento de agora. O que vier depois é o que entra.
    let ultimo_seq = trilha
        .list(&Filter { limit: Some(1), ..Default::default() })
        .map_err(|e| e.to_string())?
        .rows
        .first()
        .map(|r| r.seq)
        .unwrap_or(0);
    std::fs::create_dir_all(pasta).map_err(|e| e.to_string())?;
    let arquivo = pasta.join(nome_de(agora));
    let nova = Gravacao {
        arquivo: arquivo.clone(),
        inicio: agora,
        fim: agora + minutos * 60,
        ultimo_seq,
        eventos: 0,
        ativa: true,
    };
    let cabecalho = format!(
        "# Registro da auditoria do Argus\n\
         # Início: {}\n\
         # Prazo: {minutos} min\n\
         # Uma linha por evento, na ordem em que entraram na trilha.\n\n",
        hora(agora)
    );
    std::fs::write(&arquivo, cabecalho).map_err(|e| e.to_string())?;
    *g = Some(nova.clone());
    Ok(nova)
}

/// Desliga antes do prazo. Devolve o estado final (None se não havia nenhuma).
pub fn parar(agora: i64) -> Option<Gravacao> {
    let mut g = atual();
    let a = g.as_mut()?;
    if a.ativa {
        a.ativa = false;
        a.fim = agora.min(a.fim);
        let _ = rodape(&a.arquivo, a.eventos, agora);
    }
    Some(a.clone())
}

/// Copia para o arquivo o que entrou na trilha desde a última volta.
///
/// Chamada pelo laço de fundo. Devolve quantos eventos escreveu. Ao passar do
/// prazo, fecha a gravação — por isso ela para sozinha mesmo que ninguém mexa
/// na tela.
pub fn passo(agora: i64) -> usize {
    let (arquivo, desde, fim) = {
        let g = atual();
        match g.as_ref() {
            Some(a) if a.ativa => (a.arquivo.clone(), a.ultimo_seq, a.fim),
            _ => return 0,
        }
    };
    let Some(trilha) = crate::audit::global() else { return 0 };
    // O laço só anda com a tela aberta: uma volta atrasada não pode trazer o
    // que aconteceu depois do prazo (`to`), nem perder o meio quando entrou
    // mais de um lote desde a última volta (pagina até alcançar `desde`).
    // `list` devolve do mais novo para o mais velho; a gravação escreve na
    // ordem em que aconteceram, que é como alguém lê depois.
    let mut novos: Vec<Record> = Vec::new();
    let mut antes: Option<i64> = None;
    loop {
        let Ok(pagina) = trilha.list(&Filter { to: Some(fim), before: antes, limit: Some(LOTE), ..Default::default() }) else { return 0 };
        let alcancou = pagina.rows.iter().any(|r| r.seq <= desde);
        novos.extend(pagina.rows.into_iter().filter(|r| r.seq > desde));
        match pagina.next {
            Some(n) if !alcancou && novos.len() < LOTE * 20 => antes = Some(n),
            _ => break,
        }
    }
    novos.sort_by_key(|r| r.seq);
    let novos: Vec<&Record> = novos.iter().collect();

    let escritos = if novos.is_empty() {
        0
    } else {
        match escrever(&arquivo, &novos) {
            Ok(()) => novos.len(),
            Err(e) => {
                tracing::warn!("gravação da auditoria falhou: {e}");
                0
            }
        }
    };

    let mut g = atual();
    if let Some(a) = g.as_mut() {
        if escritos > 0 {
            a.eventos += escritos;
            a.ultimo_seq = novos.last().map(|r| r.seq).unwrap_or(a.ultimo_seq);
        }
        if agora >= a.fim {
            a.ativa = false;
            // O fim é o prazo, não a hora em que a volta atrasada passou.
            let _ = rodape(&a.arquivo, a.eventos, a.fim);
        }
    }
    escritos
}

fn escrever(arquivo: &Path, rows: &[&Record]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(arquivo)?;
    for r in rows {
        f.write_all(linha(r).as_bytes())?;
    }
    Ok(())
}

fn rodape(arquivo: &Path, eventos: usize, agora: i64) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(arquivo)?;
    write!(f, "\n# Fim: {} — {eventos} evento(s).\n", hora(agora))
}

fn hora(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
        .format("%d/%m/%Y %H:%M:%S")
        .to_string()
}

/// Uma linha legível por evento. Campo vazio é omitido: o que sobra é o que
/// aconteceu, não um gabarito com buracos.
pub fn linha(r: &Record) -> String {
    let mut s = format!("[{}] #{} {}", hora(r.occurred_at), r.seq, r.action);
    let mut par = |rotulo: &str, v: String| {
        if !v.is_empty() {
            s.push_str(&format!(" {rotulo}={v}"));
        }
    };
    let txt = |o: &Option<String>| o.clone().unwrap_or_default();
    let dois = |a: &Option<String>, b: &str| match (txt(a).as_str(), b) {
        ("", "") => String::new(),
        (x, y) => format!("{}:{}", if x.is_empty() { "?" } else { x }, if y.is_empty() { "?" } else { y }),
    };
    par("ator", dois(&Some(r.actor_type.clone()), &txt(&r.actor_id)));
    par("recurso", dois(&r.resource_type, &txt(&r.resource_id)));
    par("origem", r.origin.clone());
    par("decisao", r.decision.clone());
    par("resultado", r.result.clone());
    par("projeto", txt(&r.project_id));
    par("sessao", txt(&r.session_id));
    par("correlacao", txt(&r.correlation_id));
    if !r.details.is_null() && r.details.to_string() != "{}" {
        s.push_str(&format!(" detalhes={}", r.details));
    }
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{ActorType, Event, Origin, Outcome};

    const T: i64 = 1_700_000_000;

    /// A gravação é uma só por app (é um estado global, como a própria trilha),
    /// então os testes que a ligam não podem correr ao mesmo tempo.
    static UMA_POR_VEZ: Mutex<()> = Mutex::new(());

    /// Trilha em memória + gravação zerada. Devolve a tranca: ela vale até o
    /// fim do teste.
    ///
    /// A trilha global é um `OnceLock`: o primeiro teste que a abre define a de
    /// todos, e outros testes do módulo de auditoria escrevem nela. Por isso
    /// nada aqui conta eventos — o que se confere é se a ação **deste** teste
    /// (nome único) saiu no arquivo, e se o que ficou de fora continuou fora.
    fn trilha() -> std::sync::MutexGuard<'static, ()> {
        let g = UMA_POR_VEZ.lock().unwrap_or_else(|e| e.into_inner());
        crate::audit::init_global_in_memory();
        *atual() = None;
        g
    }

    /// Evento logo depois de `T` (as gravações dos testes começam em `T`).
    fn evento(acao: &str) {
        evento_em(acao, T + 1);
    }

    fn evento_em(acao: &str, quando: i64) {
        crate::audit::log(Event::new(ActorType::User, Origin::Desktop, acao).actor("eu").result(Outcome::Success).at(quando));
    }

    /// A gravação começa do presente: o que já estava na trilha não entra.
    /// Quem quer o passado usa a exportação.
    #[test]
    fn grava_so_o_que_vem_depois_de_ligar() {
        let _uma = trilha();
        let dir = tempfile::tempdir().unwrap();
        evento("antes.de.ligar");

        let g = comecar(dir.path(), 5, T).expect("liga");
        assert!(g.ativa && g.eventos == 0);
        evento("depois.de.ligar");
        assert!(passo(T + 1) >= 1);

        let txt = std::fs::read_to_string(&g.arquivo).unwrap();
        assert!(txt.contains("depois.de.ligar"));
        assert!(!txt.contains("antes.de.ligar"), "o passado não entra:\n{txt}");
        assert!(txt.contains("# Registro da auditoria"));
    }

    /// O mesmo evento não é copiado duas vezes, e o arquivo só cresce.
    #[test]
    fn nao_repete_evento_entre_voltas() {
        let _uma = trilha();
        let dir = tempfile::tempdir().unwrap();
        let g = comecar(dir.path(), 5, T).unwrap();
        evento("repete.um");
        assert!(passo(T + 1) >= 1);
        // Uma volta a mais entre os dois eventos: o que já saiu não sai de novo.
        // (Não se afirma que ela escreve zero — outros testes do módulo de
        // auditoria compartilham a trilha global e podem ter escrito nela.)
        passo(T + 2);
        evento("repete.dois");
        assert!(passo(T + 3) >= 1);

        let txt = std::fs::read_to_string(&g.arquivo).unwrap();
        assert_eq!(txt.matches("repete.um").count(), 1, "cada evento sai uma vez:
{txt}");
        assert_eq!(txt.matches("repete.dois").count(), 1, "{txt}");
    }

    /// Passou do prazo, para sozinha — mesmo que ninguém mexa na tela.
    #[test]
    fn para_sozinha_no_prazo() {
        let _uma = trilha();
        let dir = tempfile::tempdir().unwrap();
        let g = comecar(dir.path(), 1, T).unwrap();
        evento("prazo.dentro");
        assert!(passo(T + 10) >= 1);
        assert!(estado().unwrap().ativa);

        // Depois do fim: fecha. Esta volta ainda copia o que chegou antes de
        // fechar, então o número dela não se afirma — a trilha global é
        // compartilhada com outros testes e eles escrevem nela. O que importa
        // é que ela fecha, e que nada posterior entra (conferido no arquivo).
        passo(T + 61);
        assert!(!estado().unwrap().ativa);
        evento("prazo.fora");
        assert_eq!(passo(T + 62), 0);

        let txt = std::fs::read_to_string(&g.arquivo).unwrap();
        assert!(txt.contains("prazo.dentro"), "{txt}");
        assert!(!txt.contains("prazo.fora"), "o que veio depois do prazo não entra:
{txt}");
        assert!(txt.contains("# Fim:"));
    }

    /// Volta atrasada (tela fechada durante o prazo): o que aconteceu depois
    /// do prazo fica de fora e o rodapé marca o prazo. Nos registros de
    /// 09/12/2026 uma gravação de 60 min foi até 102 min.
    #[test]
    fn volta_atrasada_nao_passa_do_prazo() {
        let _uma = trilha();
        let dir = tempfile::tempdir().unwrap();
        let g = comecar(dir.path(), 1, T).unwrap();
        evento_em("atrasada.dentro", T + 30);
        evento_em("atrasada.fora", T + 3600);
        passo(T + 3700);
        assert!(!estado().unwrap().ativa);
        let txt = std::fs::read_to_string(&g.arquivo).unwrap();
        assert!(txt.contains("atrasada.dentro"), "{txt}");
        assert!(!txt.contains("atrasada.fora"), "depois do prazo não entra:\n{txt}");
        assert!(txt.contains(&format!("# Fim: {}", hora(T + 60))), "{txt}");
    }

    /// Mais de um lote entre duas voltas: nada do meio se perde.
    #[test]
    fn volta_com_mais_de_um_lote_nao_perde_o_meio() {
        let _uma = trilha();
        let dir = tempfile::tempdir().unwrap();
        let g = comecar(dir.path(), 5, T).unwrap();
        for i in 0..(LOTE + 50) {
            evento_em(&format!("lote.{i:04}"), T + 2);
        }
        passo(T + 10);
        let txt = std::fs::read_to_string(&g.arquivo).unwrap();
        assert!(txt.contains("lote.0000"), "o começo do lote entrou");
        assert!(txt.contains(&format!("lote.{:04}", LOTE + 49)));
    }

    #[test]
    fn duas_ao_mesmo_tempo_nao() {
        let _uma = trilha();
        let dir = tempfile::tempdir().unwrap();
        comecar(dir.path(), 5, T).unwrap();
        assert!(comecar(dir.path(), 5, T + 1).is_err());
        // Parando, dá para começar outra.
        parar(T + 2);
        assert!(comecar(dir.path(), 5, T + 3).is_ok());
    }

    #[test]
    fn prazo_fora_da_faixa_e_recusado() {
        let _uma = trilha();
        let dir = tempfile::tempdir().unwrap();
        assert!(comecar(dir.path(), 0, T).is_err());
        assert!(comecar(dir.path(), MAX_MINUTOS + 1, T).is_err());
    }

    /// O nome serve de nome de arquivo no Windows (sem `:` nem espaço).
    #[test]
    fn nome_do_arquivo_e_valido_no_windows() {
        let n = nome_de(T);
        assert!(n.starts_with("auditoria-") && n.ends_with(".txt"));
        assert!(!n.contains(':') && !n.contains(' '), "{n}");
    }

    /// Campo vazio não vira rótulo solto na linha.
    #[test]
    fn a_linha_omite_o_que_esta_vazio() {
        let r = Record {
            seq: 7,
            occurred_at: T,
            action: "tarefa.iniciou".into(),
            actor_type: "user".into(),
            actor_id: Some("eu".into()),
            details: serde_json::json!({}),
            ..Record::default()
        };
        let l = linha(&r);
        assert!(l.contains("#7 tarefa.iniciou") && l.contains("ator=user:eu"));
        assert!(!l.contains("recurso=") && !l.contains("detalhes="), "{l}");
    }
}
