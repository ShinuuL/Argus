//! Caixa de saída do celular: pendências escritas sem rede, revisadas no
//! computador.
//!
//! O aparelho grava a pendência onde estiver, inclusive em modo avião, e
//! sincroniza quando voltar à rede do Argus. Chegando aqui, ela **não vira
//! tarefa**: fica em `awaiting_review` até alguém olhar no computador e
//! despachar. Um texto escrito no ônibus não pode disparar agente, comando nem
//! escrita em disco sozinho — por isso o estado de entrada é uma caixa de
//! entrada, não uma fila de execução.
//!
//! Este módulo é só a régua: o que é aceito, quanto cabe e qual estado pode
//! virar qual. A gravação está no `db.rs` e as rotas, no `remote.rs`.

use crate::db::{OutboxIncoming, OutboxRecord};

/// Versão do formato que o celular envia. O servidor recusa o que não conhece
/// em vez de adivinhar: um aparelho com versão nova na frente de um computador
/// antigo precisa ouvir "atualize o computador", não perder a pendência.
pub const VERSAO: i64 = 1;

/// Quantas pendências cabem num envio. O celular pagina o resto.
pub const LOTE_MAX: usize = 50;
pub const TITULO_MAX: usize = 200;
pub const CORPO_MAX: usize = 8_000;
/// Chaves e identificadores: UUID com folga, nada de texto livre.
pub const ID_MAX: usize = 100;

/// Estados do lado do computador.
pub const AWAITING_REVIEW: &str = "awaiting_review";
pub const DISPATCHED: &str = "dispatched";
pub const REJECTED: &str = "rejected";
pub const CANCELLED: &str = "cancelled";

/// Por que uma pendência foi recusada na porta de entrada.
///
/// Recusa é por item, nunca pelo lote: um título vazio no meio de dez não pode
/// fazer o aparelho reenviar os nove que já estavam bons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recusa {
    VersaoDesconhecida(i64),
    SemChave,
    SemTitulo,
    MuitoLongo(&'static str),
}

impl Recusa {
    pub fn motivo(&self) -> String {
        match self {
            Self::VersaoDesconhecida(v) => {
                format!("formato {v} desconhecido; este Argus entende até o {VERSAO}")
            }
            Self::SemChave => "faltou identificador do item ou do aparelho".into(),
            Self::SemTitulo => "pendência sem título".into(),
            Self::MuitoLongo(campo) => format!("{campo} passou do tamanho aceito"),
        }
    }
}

/// A pendência entra? Devolve o motivo quando não.
pub fn conferir(p: &OutboxIncoming) -> Result<(), Recusa> {
    if p.payload_version <= 0 || p.payload_version > VERSAO {
        return Err(Recusa::VersaoDesconhecida(p.payload_version));
    }
    let vazio = |s: &str| s.trim().is_empty();
    if vazio(&p.idempotency_key) || vazio(&p.local_id) || vazio(&p.device_id) {
        return Err(Recusa::SemChave);
    }
    if vazio(&p.title) {
        return Err(Recusa::SemTitulo);
    }
    for (campo, texto, max) in [
        ("identificador", p.idempotency_key.as_str(), ID_MAX),
        ("identificador local", p.local_id.as_str(), ID_MAX),
        ("identificador do aparelho", p.device_id.as_str(), ID_MAX),
        ("título", p.title.as_str(), TITULO_MAX),
        ("texto", p.body.as_str(), CORPO_MAX),
    ] {
        if texto.chars().count() > max {
            return Err(Recusa::MuitoLongo(campo));
        }
    }
    Ok(())
}

/// Um estado pode virar o outro?
///
/// `dispatched`, `rejected` e `cancelled` são finais: depois de virar tarefa,
/// quem conta a história é a tarefa. Repetir a mudança não é erro — a rede faz
/// o celular reenviar —, mas também não mexe em nada.
pub fn pode_virar(de: &str, para: &str) -> bool {
    de == AWAITING_REVIEW && matches!(para, DISPATCHED | REJECTED | CANCELLED)
}

/// Cursor de sincronização: o par `(updated_at, id)` da última linha que o
/// aparelho já viu. Texto `"<tempo>.<id>"`, porque ele viaja na URL.
pub fn ler_cursor(s: Option<&str>) -> (i64, i64) {
    let Some(s) = s else { return (0, 0) };
    let Some((t, i)) = s.split_once('.') else { return (0, 0) };
    (t.parse().unwrap_or(0), i.parse().unwrap_or(0))
}

pub fn escrever_cursor(r: &OutboxRecord) -> String {
    format!("{}.{}", r.updated_at, r.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boa() -> OutboxIncoming {
        OutboxIncoming {
            idempotency_key: "k1".into(),
            local_id: "l1".into(),
            device_id: "d1".into(),
            payload_version: VERSAO,
            project_hint: None,
            title: "arrumar o rodapé".into(),
            body: String::new(),
            created_at_device: Some(10),
        }
    }

    #[test]
    fn pendencia_minima_entra() {
        assert_eq!(conferir(&boa()), Ok(()));
    }

    #[test]
    fn versao_de_um_aparelho_mais_novo_e_recusada_sem_adivinhar() {
        let mut p = boa();
        p.payload_version = VERSAO + 1;
        let e = conferir(&p).unwrap_err();
        assert_eq!(e, Recusa::VersaoDesconhecida(VERSAO + 1));
        assert!(e.motivo().contains("atualize") || e.motivo().contains("desconhecido"));
    }

    #[test]
    fn titulo_so_de_espaco_nao_passa() {
        let mut p = boa();
        p.title = "   ".into();
        assert_eq!(conferir(&p), Err(Recusa::SemTitulo));
    }

    #[test]
    fn o_limite_do_texto_conta_caractere_e_nao_byte() {
        let mut p = boa();
        // Acentuado ocupa 2 bytes: contar byte recusaria texto que cabe.
        p.body = "á".repeat(CORPO_MAX);
        assert_eq!(conferir(&p), Ok(()));
        p.body = "á".repeat(CORPO_MAX + 1);
        assert_eq!(conferir(&p), Err(Recusa::MuitoLongo("texto")));
    }

    #[test]
    fn so_sai_de_aguardando_revisao() {
        assert!(pode_virar(AWAITING_REVIEW, DISPATCHED));
        assert!(pode_virar(AWAITING_REVIEW, REJECTED));
        assert!(!pode_virar(DISPATCHED, REJECTED));
        assert!(!pode_virar(AWAITING_REVIEW, AWAITING_REVIEW));
    }

    #[test]
    fn cursor_ruim_recomeca_do_zero_em_vez_de_quebrar() {
        assert_eq!(ler_cursor(None), (0, 0));
        assert_eq!(ler_cursor(Some("")), (0, 0));
        assert_eq!(ler_cursor(Some("abc")), (0, 0));
        assert_eq!(ler_cursor(Some("12.x")), (12, 0));
        assert_eq!(ler_cursor(Some("12.7")), (12, 7));
    }
}
