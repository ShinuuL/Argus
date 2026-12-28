//! Elenco do Enxame: quem existe, com que nome e sobre que terreno.
//!
//! O plano do Enxame travava nas Fases 1 e 2 pelo mesmo nó — *"o prompt do
//! subagente quem monta é a CLI"*. Isso vale para o prompt **do turno**, mas
//! não para o **de sistema**: a 2.1.220 tem `--agents <json>`, no formato
//! `{"nome": {"description": …, "prompt": …}}`. É ali que cabem o nome próprio,
//! o terreno declarado e a instrução de ler o mural.
//!
//! **O Argus não cria o subagente.** Quem decide chamá-lo é o agente principal.
//! O que este módulo controla é *quem existe no elenco* e *o que cada um já
//! sabe ao nascer* — que, para o Enxame, é o suficiente: nome estável (é o que
//! faz menção funcionar) e terreno declarado antes da primeira linha escrita.
//!
//! O `Brief` não é declarado aqui. Declarar os papéis todos de uma vez seguraria
//! terreno de quem nunca foi chamado — o principal pode usar dois de cinco. Quem
//! declara é o orquestrador, no `SubagentStart`, que traz o `subagent_type`: é
//! esse campo que liga o papel ao subagente que de fato nasceu.
use serde::{Deserialize, Serialize};

/// Um papel do elenco: um pedaço de trabalho com dono, nome e fronteira.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Papel {
    /// Nome estável, vindo do pedaço de trabalho (`mural-core`, `git-area`).
    pub nome: String,
    /// O que o agente principal lê para decidir chamá-lo.
    pub descricao: String,
    /// Padrões dos arquivos por que ele responde. Vira o `Brief` ao nascer.
    pub arquivos: Vec<String>,
    /// Como se sabe que terminou. Texto livre, lido por gente.
    pub criterio: String,
}

/// Tamanho máximo do nome. A CLI mostra o nome em cada chamada e o mural o usa
/// como menção; nome longo vira linha cortada nos dois.
const NOME_MAX: usize = 32;

/// Um subagente que a CLI oferece por conta própria.
///
/// O Argus já lê os agentes em arquivo (`agentdefs`), que são os mesmos que a
/// CLI lê. O que só a CLI sabe são os embutidos dela — e é por isso que vale
/// perguntar: sem essa lista, o elenco do Enxame parece ser tudo o que existe.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgenteDaCli {
    pub nome: String,
    #[serde(default)]
    pub descricao: String,
    /// Veio de arquivo do projeto/usuário (`false` = embutido da CLI).
    #[serde(default)]
    pub de_arquivo: bool,
}

/// Uma sessão viva da CLI (`claude agents --json` a partir da 2.1.358).
///
/// A partir dessa versão o subcomando deixou de listar subagentes disponíveis e
/// passou a listar sessões interativas e em segundo plano da máquina. Nunca
/// entra no elenco de subagentes; é identificado por `sessionId` + `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessaoDaCli {
    pub session_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub started_at: String,
    /// `interactive` ou `background`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub pid: Option<u64>,
    /// `idle` ou `busy` (sessões interativas).
    #[serde(default)]
    pub status: Option<String>,
    /// Id da tarefa em segundo plano.
    #[serde(default)]
    pub id: Option<String>,
    /// `blocked` ou `working` (sessões em segundo plano).
    #[serde(default)]
    pub state: Option<String>,
}

/// Estado da sessão traduzido para a interface. Valor desconhecido nunca vira
/// "Concluída": sem informação, diz "Sem resposta".
pub fn estado_da_sessao(s: &SessaoDaCli) -> &'static str {
    let v = s.state.as_deref().or(s.status.as_deref()).unwrap_or("");
    match v {
        "busy" | "working" => "Rodando",
        "blocked" => "Esperando você",
        "idle" => "Ociosa",
        _ => "Sem resposta",
    }
}

/// Lê a saída nova de `claude agents --json`: sessões, não subagentes.
///
/// Aceita uma lista solta ou `{ "sessions": [...] }`. Só entra o item que tem
/// `sessionId` e `kind`; qualquer outro formato devolve lista vazia.
pub fn sessoes_da_cli(json: &str) -> Vec<SessaoDaCli> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json.trim()) else { return Vec::new() };
    let lista = v.get("sessions").unwrap_or(&v);
    let serde_json::Value::Array(a) = lista else { return Vec::new() };
    let campo = |o: &serde_json::Value, k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let mut out: Vec<SessaoDaCli> = a
        .iter()
        .filter(|o| o.is_object() && !campo(o, "sessionId").is_empty() && !campo(o, "kind").is_empty())
        .map(|o| SessaoDaCli {
            session_id: campo(o, "sessionId"),
            name: campo(o, "name"),
            cwd: campo(o, "cwd"),
            started_at: campo(o, "startedAt"),
            kind: campo(o, "kind"),
            pid: o.get("pid").and_then(|x| x.as_u64()),
            status: o.get("status").and_then(|x| x.as_str()).map(str::to_string),
            id: o.get("id").and_then(|x| x.as_str()).map(str::to_string),
            state: o.get("state").and_then(|x| x.as_str()).map(str::to_string),
        })
        .collect();
    out.sort_by(|a, b| b.started_at.cmp(&a.started_at).then(a.session_id.cmp(&b.session_id)));
    out.dedup_by(|a, b| a.session_id == b.session_id);
    out
}

/// Lê a saída de `claude agents --json` no formato antigo (subagentes).
///
/// A CLI mudou o formato mais de uma vez: aceita tanto uma lista solta quanto
/// um objeto com `agents`, e tanto `name` quanto a chave do mapa. Itens com
/// `sessionId` ou `kind` são sessões da CLI nova e são ignorados aqui.
/// Formato que não se reconhece devolve lista vazia.
pub fn agentes_da_cli(json: &str) -> Vec<AgenteDaCli> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json.trim()) else { return Vec::new() };
    let lista = v.get("agents").unwrap_or(&v);
    let campo = |o: &serde_json::Value, k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let eh_sessao = |o: &serde_json::Value| o.is_object() && (o.get("sessionId").is_some() || o.get("kind").is_some());
    let de_arquivo = |o: &serde_json::Value| {
        o.get("source")
            .and_then(|s| s.as_str())
            .map(|s| s != "built-in" && s != "builtin")
            .unwrap_or_else(|| o.get("path").is_some())
    };
    let mut out: Vec<AgenteDaCli> = match lista {
        serde_json::Value::Array(a) => a
            .iter()
            .filter(|o| !eh_sessao(o))
            .filter_map(|o| {
                let nome = campo(o, "name");
                (!nome.is_empty()).then(|| AgenteDaCli {
                    nome,
                    descricao: campo(o, "description"),
                    de_arquivo: de_arquivo(o),
                })
            })
            .collect(),
        serde_json::Value::Object(m) => m
            .iter()
            .filter(|(k, o)| k.as_str() != "agents" && !eh_sessao(o))
            .map(|(k, o)| AgenteDaCli {
                nome: k.clone(),
                descricao: campo(o, "description"),
                de_arquivo: de_arquivo(o),
            })
            .collect(),
        _ => Vec::new(),
    };
    out.sort_by(|a, b| a.nome.cmp(&b.nome));
    out.dedup_by(|a, b| a.nome == b.nome);
    out
}

/// Normaliza um nome para servir de menção: minúsculas, `a-z0-9-`, sem repetir
/// nem terminar em hífen.
///
/// Menção é o que acorda o agente, então o nome não pode mudar de forma entre
/// quem escreve e quem lê. Normalizar na entrada é mais barato do que casar
/// cinco variações depois.
pub fn normalizar_nome(bruto: &str) -> Option<String> {
    let mut s = String::new();
    for c in bruto.trim().chars() {
        let c = match c {
            'a'..='z' | '0'..='9' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            // Acento vira a letra sem acento: `@revisão` e `@revisao` têm de ser
            // o mesmo agente, senão a menção erra e ninguém acorda.
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'ë' => 'e',
            'í' | 'ï' => 'i',
            'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ü' => 'u',
            'ç' => 'c',
            _ => '-',
        };
        if c == '-' && (s.is_empty() || s.ends_with('-')) {
            continue;
        }
        s.push(c);
    }
    while s.ends_with('-') {
        s.pop();
    }
    s.truncate(NOME_MAX);
    while s.ends_with('-') {
        s.pop();
    }
    // Nome que começa com dígito confunde com índice (`@2`); e vazio não serve.
    (!s.is_empty() && !s.starts_with(|c: char| c.is_ascii_digit())).then_some(s)
}

/// Prompt de sistema do papel.
///
/// Três coisas, nesta ordem: quem ele é (o nome, para assinar no mural), qual é
/// o terreno dele (para não invadir), e que o mural existe (para ler antes de
/// começar). O resto do comportamento continua vindo do prompt do turno, que é
/// da CLI.
///
/// O texto é fixo por papel: ele entra no prompt de sistema, que a CLI usa como
/// chave de cache. Variar a cada chamada regravaria o cache do subagente.
pub fn prompt_de(p: &Papel) -> String {
    let mut s = format!(
        "Você é @{} no enxame do Argus.\n\n\
         Assine como @{} ao falar no mural. Este é o seu nome fixo: \
         outros agentes chamam você por ele, e é por ele que você é acordado.\n",
        p.nome, p.nome
    );
    if !p.arquivos.is_empty() {
        s.push_str(&format!(
            "\nSeu terreno é: {}.\n\
             Só você responde por esses arquivos. Não edite fora deles: \
             se precisar de uma mudança em terreno alheio, peça no mural ao dono \
             em vez de editar. Outro agente pode estar escrevendo ali agora.\n",
            p.arquivos.join(", ")
        ));
    }
    if !p.criterio.trim().is_empty() {
        s.push_str(&format!("\nVocê terminou quando: {}\n", p.criterio.trim()));
    }
    s.push_str(
        "\nO enxame conversa num mural só, sem mensagem privada. \
         Antes de começar, chame `mural_ver` para saber o terreno declarado, \
         o que já foi mexido e os recados endereçados a você. \
         Use `mural_postar` para avisar o que decidiu e para pedir o que \
         depende de outro agente. Quem não escreve no mural trabalha às cegas, \
         e o enxame descobre o conflito tarde demais.\n",
    );
    s
}

/// O JSON do `--agents`: `{"nome": {"description": …, "prompt": …}}`.
///
/// Papel com nome inválido é descartado, não corrigido em silêncio: um papel
/// que entra com nome diferente do que o coordenador escreveu quebra a menção,
/// que é o que faz o enxame funcionar. Nome repetido fica com o primeiro —
/// sobrescrever trocaria o terreno de um agente pelo de outro.
pub fn agents_json(papeis: &[Papel]) -> Option<String> {
    let mut m = serde_json::Map::new();
    for p in papeis {
        let Some(nome) = normalizar_nome(&p.nome) else { continue };
        if m.contains_key(&nome) {
            continue;
        }
        m.insert(
            nome,
            serde_json::json!({ "description": p.descricao, "prompt": prompt_de(p) }),
        );
    }
    (!m.is_empty()).then(|| serde_json::Value::Object(m).to_string())
}

/// O papel de `subagent_type`, se ele for do elenco.
///
/// A CLI devolve o nome como foi definido, mas comparar pelo normalizado é mais
/// seguro: é o mesmo nome que o `agents_json` escreveu.
pub fn papel_de<'a>(papeis: &'a [Papel], subagent_type: &str) -> Option<&'a Papel> {
    let alvo = normalizar_nome(subagent_type)?;
    papeis.iter().find(|p| normalizar_nome(&p.nome).as_deref() == Some(alvo.as_str()))
}

#[cfg(test)]
mod tests {
    /// A CLI já mudou o formato desta saída: as duas formas são aceitas, e a
    /// origem separa o que veio de arquivo do que é embutido.
    #[test]
    fn le_os_dois_formatos_de_agents_json() {
        let lista = r#"{"agents":[
            {"name":"Explore","description":"busca","source":"built-in"},
            {"name":"revisor","description":"revisa","path":"/p/.claude/agents/revisor.md"}]}"#;
        let v = agentes_da_cli(lista);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].nome, "Explore");
        assert!(!v[0].de_arquivo, "embutido da CLI");
        assert_eq!(v[1].nome, "revisor");
        assert!(v[1].de_arquivo, "veio de arquivo");

        // Mapa de nome → definição, sem invólucro.
        let mapa = r#"{"general-purpose":{"description":"geral"},"Plan":{"description":"planeja"}}"#;
        let v = agentes_da_cli(mapa);
        assert_eq!(v.iter().map(|a| a.nome.as_str()).collect::<Vec<_>>(), ["Plan", "general-purpose"]);
        assert_eq!(v[1].descricao, "geral");
    }

    /// Formato desconhecido não derruba nada: o elenco segue sem os embutidos.
    #[test]
    fn saida_estranha_vira_lista_vazia() {
        for s in ["", "não é json", "[]", "null", "42", r#"{"agents":"oi"}"#] {
            assert!(agentes_da_cli(s).is_empty(), "{s:?}");
        }
    }

    use super::*;

    fn papel(nome: &str) -> Papel {
        Papel {
            nome: nome.into(),
            descricao: "cuida de uma parte".into(),
            arquivos: vec!["src/core/**".into()],
            criterio: "os testes do módulo passam".into(),
        }
    }

    #[test]
    fn nome_vira_mencao_estavel() {
        assert_eq!(normalizar_nome("Mural Core").as_deref(), Some("mural-core"));
        assert_eq!(normalizar_nome("@git-area").as_deref(), Some("git-area"));
        assert_eq!(normalizar_nome("  revisão  ").as_deref(), Some("revisao"));
        assert_eq!(normalizar_nome("A__B").as_deref(), Some("a-b"));
        assert_eq!(normalizar_nome("traço-").as_deref(), Some("traco"));
    }

    #[test]
    fn nome_que_nao_serve_de_mencao_e_recusado() {
        assert_eq!(normalizar_nome(""), None);
        assert_eq!(normalizar_nome("   "), None);
        assert_eq!(normalizar_nome("---"), None);
        // Começar com dígito confunde com índice.
        assert_eq!(normalizar_nome("2fase"), None);
    }

    #[test]
    fn nome_longo_e_cortado_sem_sobrar_hifen() {
        let n = normalizar_nome(&format!("{}-x", "a".repeat(NOME_MAX))).unwrap();
        assert_eq!(n.len(), NOME_MAX);
        assert!(!n.ends_with('-'));
    }

    #[test]
    fn o_json_tem_a_forma_que_a_cli_espera() {
        let j = agents_json(&[papel("mural-core")]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert!(v["mural-core"]["description"].is_string());
        assert!(v["mural-core"]["prompt"].is_string());
        assert_eq!(v.as_object().unwrap().len(), 1);
    }

    #[test]
    fn nome_repetido_fica_com_o_primeiro() {
        let a = Papel { arquivos: vec!["a/**".into()], ..papel("Mural Core") };
        let b = Papel { arquivos: vec!["b/**".into()], ..papel("mural core") };
        let j = agents_json(&[a, b]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 1, "os dois normalizam para o mesmo nome");
        assert!(v["mural-core"]["prompt"].as_str().unwrap().contains("a/**"));
    }

    #[test]
    fn elenco_sem_nome_valido_nao_vira_argumento() {
        assert_eq!(agents_json(&[]), None);
        assert_eq!(agents_json(&[papel("---")]), None, "sem papel válido, melhor não passar a opção");
    }

    #[test]
    fn o_prompt_carrega_nome_terreno_e_mural() {
        let s = prompt_de(&papel("mural-core"));
        assert!(s.contains("@mural-core"));
        assert!(s.contains("src/core/**"));
        assert!(s.contains("os testes do módulo passam"));
        assert!(s.contains("mural_ver") && s.contains("mural_postar"));
    }

    /// Papel sem terreno não inventa fronteira: sem a seção, em vez de dizer
    /// "seu terreno é: " e deixar a frase pela metade.
    #[test]
    fn papel_sem_terreno_nao_fala_de_terreno() {
        let p = Papel { arquivos: vec![], criterio: String::new(), ..papel("solto") };
        let s = prompt_de(&p);
        assert!(!s.contains("Seu terreno"));
        assert!(!s.contains("Você terminou quando"));
        assert!(s.contains("@solto") && s.contains("mural_ver"));
    }

    /// É por aqui que o `SubagentStart` acha o papel para declarar o `Brief`.
    #[test]
    fn o_subagente_que_nasce_acha_o_proprio_papel() {
        let ps = vec![papel("mural-core"), papel("git-area")];
        assert_eq!(papel_de(&ps, "mural-core").unwrap().nome, "mural-core");
        assert_eq!(papel_de(&ps, "Mural Core").unwrap().nome, "mural-core");
        assert!(papel_de(&ps, "general-purpose").is_none(), "subagente de fora do elenco não tem papel");
        assert!(papel_de(&ps, "").is_none());
    }

    /// O prompt entra como chave de cache da CLI: o mesmo papel tem de dar
    /// sempre o mesmo texto, senão todo turno do subagente regrava o cache.
    #[test]
    fn o_prompt_nao_muda_entre_chamadas() {
        let p = papel("mural-core");
        assert_eq!(prompt_de(&p), prompt_de(&p));
        assert_eq!(agents_json(std::slice::from_ref(&p)), agents_json(std::slice::from_ref(&p)));
    }

    /// Formato novo da CLI 2.1.358: sessões, não subagentes.
    #[test]
    fn formato_novo_da_cli_da_sessoes_e_zero_subagentes() {
        let json = r#"[
          {"sessionId":"s1","name":"Terminal","cwd":"/p","startedAt":"2026-12-28T10:00:00Z","kind":"interactive","pid":123,"status":"busy"},
          {"sessionId":"s2","name":"Rotina","cwd":"/p","startedAt":"2026-12-28T11:00:00Z","kind":"background","id":"bs1","state":"blocked"}
        ]"#;
        assert!(agentes_da_cli(json).is_empty(), "sessão nunca entra no elenco");
        let ss = sessoes_da_cli(json);
        assert_eq!(ss.len(), 2);
        assert_eq!(ss[0].session_id, "s2");
        assert_eq!(estado_da_sessao(&ss[0]), "Esperando você");
        assert_eq!(estado_da_sessao(&ss[1]), "Rodando");
    }

    /// Estados desconhecidos não viram "Concluída".
    #[test]
    fn estado_desconhecido_e_sem_resposta() {
        let s = SessaoDaCli {
            session_id: "s".into(), name: "x".into(), cwd: "/p".into(),
            started_at: "".into(), kind: "background".into(),
            pid: None, status: None, id: None, state: Some("desconhecido".into()),
        };
        assert_eq!(estado_da_sessao(&s), "Sem resposta");
        assert_eq!(sessoes_da_cli(r#"{"sessions":[{"sessionId":"s","kind":"interactive","status":"idle"}]}"#).len(), 1);
        assert!(sessoes_da_cli("lixo").is_empty());
    }
}
