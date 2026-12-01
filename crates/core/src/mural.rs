//! Mural de arquivos: quem está mexendo em quê, agora.
//!
//! Duas tarefas podem rodar na mesma pasta ao mesmo tempo (modo direto), e uma
//! tarefa sozinha espalha subagentes que editam em paralelo. Até aqui ninguém
//! avisava ninguém: dois agentes abriam o mesmo arquivo, o segundo salvava por
//! cima do primeiro e o conflito só aparecia no diff, depois de pronto.
//!
//! O mural resolve isso sem pedir nada à CLI. O orquestrador já vê todo
//! `ToolUse` que passa; daqui a gente reconhece quais ferramentas tocam em
//! arquivo ([`tool_path`]) e anota. O recado volta para os agentes de duas
//! formas:
//!
//! - no começo do turno seguinte, como o aviso de [`Mural::aviso`] colado antes
//!   do pedido (é isso que faz um agente "saber" do outro);
//! - na tela, pelo evento `Mural` do orquestrador.
//!
//! Anotação é lembrete, não tranca: ninguém é impedido de escrever. Travar de
//! verdade exigiria a CLI cooperar, e um agente bloqueado em silêncio é pior do
//! que dois agentes avisados.
//!
//! Desde a Fase 1 do Enxame o mural tem duas coisas na mesma linha do tempo:
//! quem está **mexendo** em quê ([`Claim`]) e quem **falou** com quem
//! ([`Recado`]). O caminho de entrega é o mesmo — o aviso colado antes do pedido
//! do turno —, que é o truque que faz um agente ouvir o outro sem a CLI
//! cooperar. Não há mensagem privada: conversa partida não dá para auditar.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Quanto tempo uma anotação vale sem ser renovada. Agente que abriu um arquivo
/// e seguiu a vida não deve segurar o nome dele para sempre.
pub const VALIDADE_SECS: u64 = 15 * 60;

/// Quantos arquivos o aviso cita antes de resumir o resto em "e mais N".
const AVISO_MAX: usize = 8;

/// Uma anotação: um agente tocou num arquivo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub task: i64,
    /// Subagente que mexeu, quando foi um (`None` = o agente principal).
    pub agent: Option<String>,
    /// Caminho como a ferramenta escreveu (é o que vai para a tela).
    pub path: String,
    /// Escreveu (`true`) ou só leu.
    pub write: bool,
    /// Ferramenta que deu origem à anotação (`Edit`, `Write`, `Read`…).
    pub tool: String,
    /// Segundos desde 1970.
    pub at: u64,
}

impl Claim {
    /// Nome de quem mexeu, para uma linha de texto.
    pub fn quem(&self) -> String {
        match &self.agent {
            Some(a) => format!("tarefa {} / {a}", self.task),
            None => format!("tarefa {}", self.task),
        }
    }
}

/// Quantos recados o mural guarda antes de esquecer os mais antigos. Recado não
/// vence por tempo como a [`Claim`]: um agente que dormiu duas horas tem de
/// acordar com o que lhe disseram, senão a conversa do time fica pela metade.
/// O freio é de tamanho, não de relógio.
pub const RECADOS_MAX: usize = 500;

/// Quantos recados o aviso de um turno carrega. O resto fica no mural e na tela:
/// um turno não pode começar com cem mensagens coladas no prompt.
const RECADOS_NO_AVISO: usize = 10;

/// Quem fala ou é citado no mural. Hoje a identidade que existe de verdade é
/// essa: a conversa e, dentro dela, o subagente. Os nomes próprios do Enxame
/// (`@mural-core`) saem do `Brief` da Fase 2 e entram aqui sem mudar o tipo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quem {
    pub task: i64,
    /// Subagente, quando é um (`None` = o agente principal da conversa).
    pub agent: Option<String>,
}

impl Quem {
    pub fn principal(task: i64) -> Self {
        Self { task, agent: None }
    }

    pub fn sub(task: i64, agent: &str) -> Self {
        Self { task, agent: Some(agent.to_string()) }
    }

    /// Como este agente é endereçado por `Alvo::Agente`.
    pub fn nome(&self) -> String {
        match &self.agent {
            Some(a) => a.clone(),
            None => format!("tarefa {}", self.task),
        }
    }

    /// O grupo a que ele pertence. Enquanto não há times nomeados, o grupo que
    /// existe é a conversa — e é um grupo útil: "todo mundo nesta tarefa".
    pub fn grupo(&self) -> String {
        format!("tarefa {}", self.task)
    }

    /// Chave única para marcar o que ele já recebeu.
    fn chave(&self) -> String {
        format!("{}/{}", self.task, self.agent.as_deref().unwrap_or(""))
    }
}

/// Para quem um recado vai.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Alvo {
    /// Um agente pelo nome (`tarefa 3`, `revisor`).
    Agente(String),
    /// Todos de um grupo (hoje: `tarefa 3`).
    Grupo(String),
    /// Todo mundo.
    Todos,
}

impl Alvo {
    /// Se este alvo endereça `q`. A comparação de nome ignora caixa e o `@` da
    /// frente: quem escreve a menção é um modelo, e ele escreve dos dois jeitos.
    pub fn casa(&self, q: &Quem) -> bool {
        let limpo = |s: &str| s.trim().trim_start_matches('@').to_lowercase();
        match self {
            Alvo::Todos => true,
            Alvo::Agente(n) => limpo(n) == limpo(&q.nome()),
            Alvo::Grupo(g) => limpo(g) == limpo(&q.grupo()),
        }
    }
}

/// Uma mensagem no mural, endereçada a um ou mais agentes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recado {
    /// Ordem de chegada. É por este número que cada destinatário sabe o que já
    /// recebeu — data não serve, porque dois recados cabem no mesmo segundo.
    pub id: u64,
    pub de: Quem,
    pub para: Vec<Alvo>,
    pub texto: String,
    /// Segundos desde 1970.
    pub at: u64,
}

impl Recado {
    /// Se este recado é para `q`. Ninguém recebe o próprio recado de volta.
    fn e_para(&self, q: &Quem) -> bool {
        &self.de != q && self.para.iter().any(|a| a.casa(q))
    }
}

/// O que um agente declara **antes** de começar: por quais arquivos ele
/// responde e quando se considera pronto.
///
/// A `Claim` conta o que já aconteceu; o `Brief` conta o que vai acontecer. É a
/// diferença entre avisar duas horas depois que dois agentes escreveram no
/// mesmo arquivo e recusar a divisão antes de alguém escrever uma linha.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Brief {
    pub de: Quem,
    /// Padrões dos arquivos por que ele responde (`src/core/**`, `a.rs`).
    pub arquivos: Vec<String>,
    /// Como se sabe que ele terminou. Texto livre, lido por gente.
    pub criterio: String,
    pub at: u64,
}

/// Dois briefs disputando o mesmo terreno.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choque {
    pub com: Quem,
    /// O padrão de quem está declarando agora.
    pub meu: String,
    /// O padrão já declarado que ele invade.
    pub dele: String,
}

/// Casa um caminho com um padrão estilo glob: `*` não atravessa `/`, `**`
/// atravessa, `?` é um caractere. Comparação pela [`chave`], então `\` e `/` dão
/// no mesmo e, no Windows, a caixa não importa.
pub fn casa_glob(padrao: &str, caminho: &str) -> bool {
    fn casa(p: &[u8], c: &[u8]) -> bool {
        match p.first() {
            None => c.is_empty(),
            Some(b'*') => {
                // `**` atravessa separador; `*` para no primeiro `/`.
                let (resto, atravessa) = match p.get(1) {
                    Some(b'*') => (&p[2..], true),
                    _ => (&p[1..], false),
                };
                // `**/` também casa com nenhum nível: `src/**/a.rs` pega `src/a.rs`.
                if atravessa && resto.first() == Some(&b'/') && casa(&resto[1..], c) {
                    return true;
                }
                for i in 0..=c.len() {
                    if !atravessa && c[..i].contains(&b'/') {
                        break;
                    }
                    if casa(resto, &c[i..]) {
                        return true;
                    }
                }
                false
            }
            Some(&b'?') => !c.is_empty() && c[0] != b'/' && casa(&p[1..], &c[1..]),
            Some(&ch) => !c.is_empty() && c[0] == ch && casa(&p[1..], &c[1..]),
        }
    }
    casa(chave(padrao).as_bytes(), chave(caminho).as_bytes())
}

/// O pedaço do padrão antes do primeiro curinga (`src/core/**` → `src/core/`).
fn prefixo_literal(padrao: &str) -> String {
    let k = chave(padrao);
    let corte = k.find(['*', '?']).unwrap_or(k.len());
    match k[..corte].rfind('/') {
        Some(i) => k[..=i].to_string(),
        None => String::new(),
    }
}

/// Dois padrões disputam algum arquivo?
///
/// Quando um deles não tem curinga, a pergunta é exata: o outro casa com ele.
/// Com curinga dos dois lados, decidir de verdade é caro, então a conta é pelo
/// prefixo literal — e **erra para mais** de propósito. Uma colisão falsa custa
/// uma recusa que o coordenador conserta estreitando o padrão; uma colisão que
/// passa batido custa trabalho sobrescrito, que é o que isto existe para evitar.
pub fn padroes_colidem(a: &str, b: &str) -> bool {
    let (ca, cb) = (chave(a), chave(b));
    if ca == cb {
        return true;
    }
    let curinga = |s: &str| s.contains(['*', '?']);
    match (curinga(&ca), curinga(&cb)) {
        (false, false) => false,
        (true, false) => casa_glob(&ca, &cb),
        (false, true) => casa_glob(&cb, &ca),
        (true, true) => {
            let (pa, pb) = (prefixo_literal(&ca), prefixo_literal(&cb));
            pa.starts_with(&pb) || pb.starts_with(&pa)
        }
    }
}

/// Chave de comparação: no Windows `src\a.rs` e `SRC/A.RS` são o mesmo arquivo.
fn chave(path: &str) -> String {
    let p = path.replace('\\', "/");
    if cfg!(windows) { p.to_lowercase() } else { p }
}

/// Arquivo que uma ferramenta tocou, e se foi para escrever.
///
/// A lista cobre as ferramentas das quatro CLIs (claude, codex, gemini,
/// opencode). Ferramenta desconhecida não vira anotação: errar para menos aqui
/// custa um aviso a menos; errar para mais enche o mural de ruído.
pub fn tool_path(tool: &str, input: &serde_json::Value) -> Option<(String, bool)> {
    let t = tool.rsplit(['.', '/', '_']).next().unwrap_or(tool).to_lowercase();
    let write = match t.as_str() {
        "edit" | "write" | "multiedit" | "notebookedit" | "create" | "patch" | "replace" => true,
        "read" | "view" | "notebookread" | "cat" => false,
        _ => return None,
    };
    let path = ["file_path", "filePath", "path", "notebook_path", "target_file", "filename", "absolute_path"]
        .iter()
        .find_map(|k| input.get(k).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|p| !p.is_empty())?;
    Some((path.to_string(), write))
}

/// O quadro em si. Vive no processo, não no banco: o que importa é quem está
/// mexendo *agora*, e um Argus reiniciado não tem agente nenhum rodando.
#[derive(Default)]
pub struct Mural {
    itens: Mutex<Vec<Claim>>,
    recados: Mutex<Vec<Recado>>,
    /// Último recado que cada destinatário já recebeu, pela chave de [`Quem`].
    /// Sem isto, o aviso do turno repetiria a conversa inteira toda vez.
    lidos: Mutex<HashMap<String, u64>>,
    proximo: AtomicU64,
    /// Um brief por agente, pela chave de [`Quem`]. Declarar de novo substitui:
    /// um agente que redefine o próprio terreno não colide consigo mesmo.
    briefs: Mutex<HashMap<String, Brief>>,
}

/// Mural do processo.
pub fn global() -> &'static Mural {
    static M: OnceLock<Mural> = OnceLock::new();
    M.get_or_init(Mural::default)
}

/// Agora, em segundos desde 1970.
pub fn agora() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Mural {
    /// Anota um `ToolUse`. Devolve a anotação e com quem ela bate de frente —
    /// vazio quando ninguém mais está no arquivo. `None` se a ferramenta não
    /// mexe em arquivo.
    pub fn note(&self, task: i64, agent: Option<&str>, tool: &str, input: &serde_json::Value, now: u64) -> Option<(Claim, Vec<Claim>)> {
        let (path, write) = tool_path(tool, input)?;
        let novo = Claim { task, agent: agent.map(str::to_string), path, write, tool: tool.to_string(), at: now };
        let mut itens = self.itens.lock().unwrap();
        itens.retain(|c| now.saturating_sub(c.at) < VALIDADE_SECS);
        let k = chave(&novo.path);
        // Conflito é entre tarefas *diferentes* com pelo menos uma escrita:
        // dois subagentes da mesma tarefa já compartilham a conversa do pai, e
        // duas leituras não atrapalham ninguém.
        let conflitos: Vec<Claim> = itens.iter().filter(|c| c.task != task && (c.write || write) && chave(&c.path) == k).cloned().collect();
        // Mesma dupla no mesmo arquivo só renova a hora: um agente edita o mesmo
        // arquivo dez vezes seguidas e isso são dez linhas iguais na tela.
        match itens.iter_mut().find(|c| c.task == task && c.agent.as_deref() == agent && chave(&c.path) == k) {
            Some(c) => {
                c.at = now;
                c.write |= write;
                c.tool = novo.tool.clone();
            }
            None => itens.push(novo.clone()),
        }
        Some((novo, conflitos))
    }

    /// Tudo que ainda vale, do mais recente para o mais antigo.
    pub fn list(&self, now: u64) -> Vec<Claim> {
        let mut itens = self.itens.lock().unwrap();
        itens.retain(|c| now.saturating_sub(c.at) < VALIDADE_SECS);
        let mut out = itens.clone();
        out.sort_by(|a, b| b.at.cmp(&a.at));
        out
    }

    /// O que as *outras* tarefas estão mexendo (só escrita: é o que atrapalha).
    pub fn others(&self, task: i64, now: u64) -> Vec<Claim> {
        self.list(now).into_iter().filter(|c| c.task != task && c.write).collect()
    }

    /// Esquece a tarefa. Chamado quando ela termina: agente parado não segura
    /// arquivo. Não mexe nos recados nem nas marcas de leitura: é chamado no fim
    /// de **todo** turno, e zerar as marcas faria o turno seguinte receber a
    /// conversa inteira de novo. Recado também sobrevive a quem o postou — foi
    /// endereçado a outro agente, não ao mural.
    pub fn clear_task(&self, task: i64) {
        self.itens.lock().unwrap().retain(|c| c.task != task);
    }

    /// Declara o terreno de um agente antes de ele começar.
    ///
    /// `Err` com os choques quando algum padrão invade o de outro agente — e aí
    /// **nada é registrado**. É o único caso em que o Argus recusa dividir: é
    /// barato recusar antes e caro desfazer depois. Dando certo, o brief vira
    /// recado para todos, que é o "brief público no começo": uma mensagem por
    /// agente, e a tela inteira passa a ter contexto.
    pub fn declarar(&self, b: Brief) -> Result<Recado, Vec<Choque>> {
        let mut briefs = self.briefs.lock().unwrap();
        let choques: Vec<Choque> = briefs
            .values()
            .filter(|o| o.de != b.de)
            .flat_map(|o| {
                b.arquivos.iter().flat_map(move |meu| {
                    o.arquivos
                        .iter()
                        .filter(move |dele| padroes_colidem(meu, dele))
                        .map(move |dele| Choque { com: o.de.clone(), meu: meu.clone(), dele: dele.clone() })
                })
            })
            .collect();
        if !choques.is_empty() {
            return Err(choques);
        }
        let (de, arquivos, criterio, at) = (b.de.clone(), b.arquivos.join(", "), b.criterio.clone(), b.at);
        briefs.insert(b.de.chave(), b);
        drop(briefs);
        let texto = match criterio.is_empty() {
            true => format!("assumo {arquivos}"),
            false => format!("assumo {arquivos} — pronto quando: {criterio}"),
        };
        Ok(self.postar(de, vec![Alvo::Todos], &texto, at))
    }

    /// Os briefs de pé, por nome de quem declarou.
    pub fn briefs(&self) -> Vec<Brief> {
        let mut v: Vec<Brief> = self.briefs.lock().unwrap().values().cloned().collect();
        v.sort_by_key(|b| b.de.nome());
        v
    }

    /// Quem declarou responder por este arquivo, se alguém declarou.
    pub fn dono(&self, path: &str) -> Option<Quem> {
        self.briefs
            .lock()
            .unwrap()
            .values()
            .find(|b| b.arquivos.iter().any(|g| casa_glob(g, path)))
            .map(|b| b.de.clone())
    }

    /// Devolve o terreno: o agente acabou. Diferente de `clear_task`, isto é
    /// chamado por agente, não por turno — um brief vale até o trabalho sair.
    pub fn encerrar_brief(&self, q: &Quem) {
        self.briefs.lock().unwrap().remove(&q.chave());
    }

    /// Posta um recado. Devolve o que foi postado (com o `id` que lhe coube).
    ///
    /// Sem alvo o recado seria um sussurro: `para` vazio vira [`Alvo::Todos`],
    /// que é o padrão honesto num mural sem mensagem privada.
    pub fn postar(&self, de: Quem, para: Vec<Alvo>, texto: &str, now: u64) -> Recado {
        let para = if para.is_empty() { vec![Alvo::Todos] } else { para };
        let r = Recado {
            id: self.proximo.fetch_add(1, Ordering::SeqCst) + 1,
            de,
            para,
            texto: texto.trim().to_string(),
            at: now,
        };
        let mut rs = self.recados.lock().unwrap();
        rs.push(r.clone());
        // Freio de tamanho, não de relógio: ver `RECADOS_MAX`.
        if rs.len() > RECADOS_MAX {
            let sobra = rs.len() - RECADOS_MAX;
            rs.drain(..sobra);
        }
        r
    }

    /// Todos os recados que ainda estão no mural, do mais antigo para o mais
    /// novo (é uma conversa: ordem de leitura, não de novidade).
    pub fn recados(&self) -> Vec<Recado> {
        self.recados.lock().unwrap().clone()
    }

    /// Os recados para `q` que ele ainda não recebeu, e os marca como entregues.
    /// Chamar duas vezes no mesmo turno devolve vazio na segunda — a entrega é
    /// o que o aviso do turno faz, e repetir seria ler a conversa de novo.
    pub fn receber(&self, q: &Quem) -> Vec<Recado> {
        let mut lidos = self.lidos.lock().unwrap();
        let desde = lidos.get(&q.chave()).copied().unwrap_or(0);
        let rs = self.recados.lock().unwrap();
        let novos: Vec<Recado> = rs.iter().filter(|r| r.id > desde && r.e_para(q)).cloned().collect();
        // A marca anda até o último recado do mural, não até o último entregue:
        // o que não era para ele já foi considerado e não volta a ser olhado.
        let topo = rs.last().map_or(desde, |r| r.id);
        lidos.insert(q.chave(), topo.max(desde));
        novos
    }

    /// Aviso para colar antes do pedido do turno, ou `None` se não há nada a
    /// dizer. Vale para o agente principal da conversa; para um subagente, use
    /// [`Mural::aviso_de`].
    pub fn aviso(&self, task: i64, now: u64) -> Option<String> {
        self.aviso_de(&Quem::principal(task), now)
    }

    /// O aviso de `q`: os arquivos que as outras tarefas estão mexendo e os
    /// recados endereçados a ele desde o último turno.
    ///
    /// É assim que um agente fica sabendo do outro: o texto entra no prompt como
    /// contexto, em português, no mesmo tom do resto dos avisos do Argus.
    pub fn aviso_de(&self, q: &Quem, now: u64) -> Option<String> {
        let mut blocos: Vec<String> = Vec::new();

        let outros = self.others(q.task, now);
        if !outros.is_empty() {
            let mut linhas: Vec<String> = Vec::new();
            for c in outros.iter().take(AVISO_MAX) {
                linhas.push(format!("- {} ({})", c.path, c.quem()));
            }
            if outros.len() > AVISO_MAX {
                linhas.push(format!("- e mais {} arquivo(s)", outros.len() - AVISO_MAX));
            }
            blocos.push(format!(
                "[Argus] Outros agentes estão editando estes arquivos agora:\n{}\n\nSe precisar mexer num deles, leia o arquivo de novo imediatamente antes de escrever, e prefira avisar no texto da resposta a sobrescrever trabalho alheio.",
                linhas.join("\n")
            ));
        }

        let recados = self.receber(q);
        if !recados.is_empty() {
            let mostrados = recados.len().min(RECADOS_NO_AVISO);
            let mut linhas: Vec<String> = Vec::new();
            // Os mais novos primeiro quando há corte: perder o começo de uma
            // conversa longa dói menos do que perder o que acabaram de pedir.
            for r in recados.iter().rev().take(mostrados).rev() {
                linhas.push(format!("- {}: {}", r.de.nome(), r.texto));
            }
            if recados.len() > mostrados {
                linhas.push(format!("- ({} recado(s) mais antigo(s) ficaram no mural)", recados.len() - mostrados));
            }
            blocos.push(format!(
                "[Argus] Recados no mural para você ({}):\n{}\n\nResponda pelo mural a quem falou com você, não só no texto da resposta.",
                q.nome(),
                linhas.join("\n")
            ));
        }

        (!blocos.is_empty()).then(|| blocos.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reconhece_so_ferramenta_de_arquivo() {
        assert_eq!(tool_path("Edit", &json!({"file_path": "a.rs"})), Some(("a.rs".into(), true)));
        assert_eq!(tool_path("Read", &json!({"path": "b.rs"})), Some(("b.rs".into(), false)));
        // Nome com prefixo de servidor MCP (`mcp__x__write`) cai no último pedaço.
        assert_eq!(tool_path("mcp__fs__write", &json!({"filePath": "c.rs"})), Some(("c.rs".into(), true)));
        // Sem caminho, ou ferramenta que não é de arquivo: nada.
        assert_eq!(tool_path("Edit", &json!({"velho": "x"})), None);
        assert_eq!(tool_path("Bash", &json!({"file_path": "a.rs"})), None);
        assert_eq!(tool_path("Write", &json!({"file_path": "  "})), None);
    }

    #[test]
    fn aponta_conflito_entre_tarefas_e_poupa_a_mesma() {
        let m = Mural::default();
        let t = 1_000;
        let (_, c) = m.note(1, None, "Edit", &json!({"file_path": "src/a.rs"}), t).unwrap();
        assert!(c.is_empty(), "primeiro a chegar não conflita com ninguém");

        // Mesma tarefa, outro subagente: não é conflito.
        let (_, c) = m.note(1, Some("sub-1"), "Edit", &json!({"file_path": "src/a.rs"}), t).unwrap();
        assert!(c.is_empty());

        // Outra tarefa só lendo o que a 1 escreve: conflita (ela vai ler metade).
        let (_, c) = m.note(2, None, "Read", &json!({"file_path": "src/a.rs"}), t).unwrap();
        assert_eq!(c.len(), 2, "as duas anotações da tarefa 1: {c:?}");

        // Duas leituras não atrapalham.
        let (_, c) = m.note(3, None, "Read", &json!({"file_path": "só-leitura.md"}), t).unwrap();
        assert!(c.is_empty());
        let (_, c) = m.note(4, None, "Read", &json!({"file_path": "só-leitura.md"}), t).unwrap();
        assert!(c.is_empty());
    }

    #[test]
    fn repetir_no_mesmo_arquivo_nao_duplica_a_linha() {
        let m = Mural::default();
        m.note(1, None, "Read", &json!({"file_path": "a.rs"}), 10).unwrap();
        m.note(1, None, "Edit", &json!({"file_path": "a.rs"}), 20).unwrap();
        let l = m.list(20);
        assert_eq!(l.len(), 1);
        // A leitura virou escrita e a hora é a da última vez.
        assert!(l[0].write && l[0].at == 20 && l[0].tool == "Edit");
    }

    #[test]
    fn esquece_o_que_venceu_e_a_tarefa_que_acabou() {
        let m = Mural::default();
        m.note(1, None, "Edit", &json!({"file_path": "a.rs"}), 100).unwrap();
        m.note(2, None, "Edit", &json!({"file_path": "b.rs"}), 100).unwrap();
        assert_eq!(m.list(100 + VALIDADE_SECS - 1).len(), 2);
        m.clear_task(2);
        assert_eq!(m.list(100).len(), 1);
        assert!(m.list(100 + VALIDADE_SECS).is_empty(), "passou da validade");
    }

    #[test]
    fn aviso_cita_os_outros_e_cala_sobre_a_propria_tarefa() {
        let m = Mural::default();
        let t = 500;
        m.note(1, None, "Edit", &json!({"file_path": "src/a.rs"}), t).unwrap();
        m.note(1, Some("revisor"), "Edit", &json!({"file_path": "src/b.rs"}), t).unwrap();
        m.note(2, None, "Edit", &json!({"file_path": "src/c.rs"}), t).unwrap();

        assert!(m.aviso(1, t).is_some_and(|a| a.contains("src/c.rs") && !a.contains("src/a.rs")));
        let a = m.aviso(2, t).unwrap();
        assert!(a.contains("src/a.rs") && a.contains("tarefa 1 / revisor"));
        // Tarefa sozinha no campo não recebe aviso nenhum.
        m.clear_task(1);
        assert_eq!(m.aviso(2, t), None);
    }

    #[test]
    fn recado_chega_a_quem_foi_endereçado() {
        let m = Mural::default();
        let coord = Quem::principal(1);
        let revisor = Quem::sub(1, "revisor");
        let fora = Quem::principal(2);

        m.postar(coord.clone(), vec![Alvo::Agente("revisor".into())], "confere o parser", 10);
        m.postar(coord.clone(), vec![Alvo::Grupo("tarefa 1".into())], "briefing: mural.rs", 11);
        m.postar(coord.clone(), vec![Alvo::Todos], "o campo está livre", 12);

        // O revisor recebe os três; quem está fora da tarefa só o que é de todos.
        let r = m.receber(&revisor);
        assert_eq!(r.len(), 3, "{r:#?}");
        assert_eq!(m.receber(&fora).len(), 1);
        // Ninguém recebe o próprio recado de volta.
        assert!(m.receber(&coord).is_empty());
        // Entrega é uma vez só.
        assert!(m.receber(&revisor).is_empty());

        // Menção com `@` e caixa diferente é a mesma pessoa.
        m.postar(fora, vec![Alvo::Agente("@Revisor".into())], "e o meu?", 13);
        assert_eq!(m.receber(&revisor).len(), 1);
    }

    #[test]
    fn aviso_carrega_recados_junto_dos_arquivos() {
        let m = Mural::default();
        let t = 500;
        m.note(2, None, "Edit", &json!({"file_path": "src/c.rs"}), t).unwrap();
        m.postar(Quem::principal(2), vec![Alvo::Agente("tarefa 1".into())], "parei no mural.rs", t);

        let a = m.aviso(1, t).unwrap();
        assert!(a.contains("src/c.rs"), "{a}");
        assert!(a.contains("tarefa 2: parei no mural.rs"), "{a}");
        // Já entregue: o turno seguinte vê só os arquivos.
        let a = m.aviso(1, t).unwrap();
        assert!(a.contains("src/c.rs") && !a.contains("parei no mural.rs"), "{a}");

        // Sem arquivo alheio e sem recado novo, não há aviso nenhum.
        m.clear_task(2);
        assert_eq!(m.aviso(1, t), None);
    }

    /// O fim do turno não pode apagar a conversa: `clear_task` roda a cada turno.
    #[test]
    fn fim_do_turno_nao_apaga_recado_nem_a_marca_de_leitura() {
        let m = Mural::default();
        m.postar(Quem::principal(2), vec![Alvo::Todos], "oi", 1);
        assert_eq!(m.aviso(1, 1).map(|a| a.contains("oi")), Some(true));
        m.clear_task(1);
        m.clear_task(2);
        assert_eq!(m.recados().len(), 1, "o recado continua no mural");
        assert_eq!(m.aviso(1, 1), None, "e não é entregue de novo");
    }

    #[test]
    fn aviso_corta_a_conversa_longa_pelos_mais_novos() {
        let m = Mural::default();
        for i in 0..RECADOS_NO_AVISO + 2 {
            m.postar(Quem::principal(9), vec![Alvo::Todos], &format!("recado {i}"), 1);
        }
        let a = m.aviso(1, 1).unwrap();
        assert!(a.contains("2 recado(s) mais antigo(s)"), "{a}");
        assert!(a.contains(&format!("recado {}", RECADOS_NO_AVISO + 1)), "o mais novo entra: {a}");
        assert!(!a.contains("recado 0:"), "o mais antigo fica de fora: {a}");
    }

    #[test]
    fn mural_de_recados_tem_freio_de_tamanho() {
        let m = Mural::default();
        for i in 0..RECADOS_MAX + 5 {
            m.postar(Quem::principal(1), vec![Alvo::Todos], &format!("r{i}"), 1);
        }
        let rs = m.recados();
        assert_eq!(rs.len(), RECADOS_MAX);
        assert_eq!(rs[0].texto, "r5", "esquece os mais antigos, não os novos");
    }

    #[test]
    fn glob_respeita_a_barra() {
        assert!(casa_glob("src/*.rs", "src/a.rs"));
        assert!(!casa_glob("src/*.rs", "src/core/a.rs"), "`*` não atravessa separador");
        assert!(casa_glob("src/**", "src/core/a.rs"));
        assert!(casa_glob("src/**/a.rs", "src/core/fundo/a.rs"));
        assert!(casa_glob("src/**/a.rs", "src/a.rs"), "`**/` também casa com nenhum nível");
        assert!(casa_glob("a?.rs", "ab.rs") && !casa_glob("a?.rs", "ab c.rs"));
        // Barra invertida e caixa: o mesmo arquivo (a chave normaliza).
        assert!(casa_glob("src/**", "src\\core\\a.rs"));
        assert_eq!(casa_glob("SRC/*.RS", "src/a.rs"), cfg!(windows));
    }

    #[test]
    fn colisao_entre_padroes_erra_para_mais() {
        assert!(padroes_colidem("src/a.rs", "src/a.rs"));
        assert!(padroes_colidem("src/**", "src/a.rs"), "glob contra literal é exato");
        assert!(padroes_colidem("src/core/**", "src/**"), "prefixo contido: colide");
        assert!(!padroes_colidem("src/a.rs", "src/b.rs"));
        assert!(!padroes_colidem("src/core/*.rs", "docs/*.md"));
        // Erra para mais, e de propósito: estes dois não disputam arquivo
        // nenhum, mas compartilham o prefixo `src/` e são recusados.
        assert!(padroes_colidem("src/*.rs", "src/*.md"));
    }

    /// O único caso em que o Argus recusa dividir. Recusar é barato; desfazer,
    /// não — e em caso de recusa nada fica registrado pela metade.
    #[test]
    fn brief_que_invade_terreno_alheio_e_recusado() {
        let m = Mural::default();
        let brief = |q: Quem, globs: Vec<&str>| Brief {
            de: q,
            arquivos: globs.into_iter().map(str::to_string).collect(),
            criterio: "testes passando".into(),
            at: 10,
        };
        let parser = Quem::sub(1, "parser");
        let docs = Quem::sub(1, "docs");

        assert!(m.declarar(brief(parser.clone(), vec!["crates/core/src/agents/**"])).is_ok());
        assert!(m.declarar(brief(docs.clone(), vec!["docs/**"])).is_ok());

        // Terceiro agente pedindo um arquivo que já é do parser.
        let intruso = brief(Quem::sub(1, "intruso"), vec!["crates/core/src/agents/claude.rs", "docs/**"]);
        let erro = m.declarar(intruso).unwrap_err();
        assert_eq!(erro.len(), 2, "um choque por par de padrões: {erro:#?}");
        assert!(erro.iter().any(|c| c.com == parser && c.dele == "crates/core/src/agents/**"));
        assert!(erro.iter().any(|c| c.com == docs));
        assert_eq!(m.briefs().len(), 2, "recusa não registra nada pela metade");

        // Redeclarar o próprio terreno não colide consigo mesmo.
        assert!(m.declarar(brief(parser.clone(), vec!["crates/core/src/agents/**", "crates/core/src/mural.rs"])).is_ok());
        assert_eq!(m.briefs().len(), 2);
        assert_eq!(m.dono("crates/core/src/mural.rs").as_ref(), Some(&parser));
        assert_eq!(m.dono("README.md"), None);

        // Terreno devolvido: o arquivo fica livre e o intruso agora entra.
        m.encerrar_brief(&parser);
        assert_eq!(m.dono("crates/core/src/mural.rs"), None);
        assert!(m.declarar(brief(Quem::sub(1, "intruso"), vec!["crates/core/src/agents/claude.rs"])).is_ok());
    }

    /// Brief que passa vira recado para todos: é o "brief público no começo".
    #[test]
    fn brief_aceito_vira_recado_para_todos() {
        let m = Mural::default();
        m.declarar(Brief {
            de: Quem::sub(1, "parser"),
            arquivos: vec!["src/parser/**".into()],
            criterio: "cargo test -p parser verde".into(),
            at: 1,
        })
        .unwrap();
        let r = m.receber(&Quem::sub(1, "outro"));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].texto, "assumo src/parser/** — pronto quando: cargo test -p parser verde");
    }

    #[test]
    fn aviso_resume_quando_a_lista_e_longa() {
        let m = Mural::default();
        for i in 0..AVISO_MAX + 3 {
            m.note(9, None, "Edit", &json!({ "file_path": format!("f{i}.rs") }), 1).unwrap();
        }
        let a = m.aviso(1, 1).unwrap();
        assert!(a.contains("e mais 3 arquivo(s)"), "{a}");
        assert!(!a.contains("f10.rs"));
    }
}
