//! O Argus como **servidor** MCP: a rota `/mcp` do [`crate::remote`].
//!
//! O outro lado desta história está em [`crate::mcp`], que registra servidores
//! MCP de terceiros nas CLIs. Aqui é o inverso: qualquer agente, de qualquer
//! projeto, consulta o que o Argus sabe — a memória, os projetos, o mural — sem
//! reaprender onde cada coisa mora.
//!
//! O transporte é o *streamable HTTP* do MCP: um `POST` com JSON-RPC 2.0 por
//! requisição. Não há sessão nem SSE: toda chamada daqui responde de uma vez, e
//! inventar estado para um servidor que não transmite nada seria peso morto.
//!
//! **As três decisões que a proposta mandava tomar antes de escrever** (seção
//! "Argus como servidor MCP" do `PROXIMOS_PASSOS.md`):
//!
//! 1. **Escopo de leitura.** A memória atravessa projetos, e uma nota do projeto
//!    B copiada para o histórico de A é um vazamento silencioso. Então
//!    `memoria_buscar` filtra pelo `projetos:` do frontmatter e só sai disso com
//!    `todos_os_projetos: true` — pedido explícito, e a resposta diz que foi
//!    mais longe. Nenhuma ferramenta devolve credencial, e nenhuma lê arquivo de
//!    fora da pasta da memória.
//! 2. **Recursão.** Nenhuma ferramenta daqui cria turno, tarefa ou subagente.
//!    Um agente do Argus chamando o Argus no meio de um turno do Argus lê e
//!    posta recado; não consegue se multiplicar. O `loop_guard` continua sendo
//!    o que é — aviso de chamada repetida —, e não foi preciso esticá-lo.
//! 3. **Quando liga.** Junto com o resto do `remote.rs`, em `127.0.0.1` e sem
//!    Funnel. A rota é protegida pelo mesmo token das outras.

use crate::mural::{Alvo, Quem};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Versão do protocolo que este servidor fala.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Quantos itens uma busca devolve. Resposta de ferramenta vira contexto do
/// agente que perguntou: lista longa custa caro e ninguém lê até o fim.
const MAX_RESULTADOS: usize = 20;

/// O que as ferramentas precisam saber do Argus para responder.
pub struct McpCtx {
    /// Raiz aberta (onde mora `_Argus/`), quando há uma.
    pub root: Option<PathBuf>,
    /// Projetos conhecidos, na ordem em que a interface os mostra.
    pub projects: Vec<PathBuf>,
}

impl McpCtx {
    /// O contexto do processo: a raiz da memória e os projetos informados.
    pub fn new(projects: Vec<PathBuf>) -> Self {
        Self { root: crate::memory::root(), projects }
    }
}

/// Catálogo das ferramentas, no formato que o `tools/list` devolve.
fn tools() -> Value {
    json!([
        {
            "name": "memoria_buscar",
            "description": "Busca nas notas da memória do Argus (título, resumo e texto). Por padrão devolve só as notas do projeto informado; use todos_os_projetos para ir além.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "consulta": { "type": "string", "description": "Palavras a procurar. Vazio lista as notas mais recentes." },
                    "projeto": { "type": "string", "description": "Nome do projeto cujas notas interessam (como aparece em projetos_listar)." },
                    "todos_os_projetos": { "type": "boolean", "description": "Sai do escopo do projeto e busca em toda a memória. Pedido explícito, de propósito." }
                },
                "required": []
            }
        },
        {
            "name": "projetos_listar",
            "description": "Os projetos que o Argus conhece: nome e caminho.",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "mural_ver",
            "description": "O mural do Argus agora: que arquivos os agentes estão mexendo e os recados postados.",
            "inputSchema": { "type": "object", "properties": {}, "required": [] }
        },
        {
            "name": "brief_declarar",
            "description": "Declara, ANTES de começar, por quais arquivos você responde e quando se considera pronto. Se algum padrão invadir o terreno já declarado por outro agente, a declaração é RECUSADA e nada é registrado — estreite o padrão e tente de novo. Declarar de novo substitui o seu próprio brief.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "de": { "type": "string", "description": "Seu nome (ex.: 'parser')." },
                    "arquivos": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Padrões dos arquivos por que você responde. '*' não atravessa barra, '**' atravessa."
                    },
                    "criterio_de_pronto": { "type": "string", "description": "Como se sabe que você terminou." }
                },
                "required": ["de", "arquivos"]
            }
        },
        {
            "name": "mural_postar",
            "description": "Posta um recado no mural, endereçado a um agente, a uma conversa ou a todos. Não existe mensagem privada: tudo que é postado fica legível para quem abrir o mural.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "texto": { "type": "string", "description": "O recado." },
                    "de": { "type": "string", "description": "Nome de quem está falando. Sem isto, o recado sai como 'mcp'." },
                    "para": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Nomes de agentes (ex.: 'revisor') ou de conversas ('tarefa 3'). Vazio vai para todos."
                    }
                },
                "required": ["texto"]
            }
        }
    ])
}

/// Trata uma mensagem JSON-RPC. `None` quando não há resposta a dar (é uma
/// notificação: mensagem sem `id`, como `notifications/initialized`).
pub fn handle(req: &Value, ctx: &McpCtx) -> Option<Value> {
    let id = req.get("id").cloned();
    let metodo = req.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notificação: o protocolo manda não responder, nem com erro.
    if id.is_none() {
        return None;
    }
    let id = id.unwrap();

    let r = match metodo {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "argus", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Memória, projetos e mural do Argus. A memória é filtrada pelo projeto: para sair dele, peça todos_os_projetos."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => chamar(&params, ctx),
        outro => Err(Erro::metodo(outro)),
    };

    Some(match r {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": e.code, "message": e.message } }),
    })
}

struct Erro {
    code: i64,
    message: String,
}

impl Erro {
    fn metodo(m: &str) -> Self {
        Self { code: -32601, message: format!("método desconhecido: {m}") }
    }
    fn params(m: impl Into<String>) -> Self {
        Self { code: -32602, message: m.into() }
    }
}

/// Resposta de ferramenta: o MCP quer uma lista de conteúdos, não um valor solto.
fn texto(t: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": t.into() }] })
}

/// Erro *da ferramenta* (não do protocolo): vai no resultado com `isError`, que
/// é o que faz o agente ler a explicação em vez de só ver a chamada falhar.
fn falha(t: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": t.into() }], "isError": true })
}

fn chamar(params: &Value, ctx: &McpCtx) -> Result<Value, Erro> {
    let nome = params.get("name").and_then(Value::as_str).ok_or_else(|| Erro::params("falta o nome da ferramenta"))?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let s = |k: &str| args.get(k).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string();

    Ok(match nome {
        "projetos_listar" => projetos_listar(ctx),
        "memoria_buscar" => memoria_buscar(ctx, &s("consulta"), &s("projeto"), args.get("todos_os_projetos").and_then(Value::as_bool).unwrap_or(false)),
        "mural_ver" => mural_ver(),
        "mural_postar" => {
            let t = s("texto");
            if t.is_empty() {
                return Ok(falha("recado vazio: diga o que quer postar em `texto`."));
            }
            mural_postar(&t, &s("de"), args.get("para").and_then(Value::as_array))
        }
        "brief_declarar" => {
            let de = s("de");
            if de.is_empty() {
                return Ok(falha("falta `de`: um brief sem dono não endereça nada."));
            }
            let globs: Vec<String> = args
                .get("arquivos")
                .and_then(Value::as_array)
                .map(|v| v.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())
                .unwrap_or_default();
            if globs.is_empty() {
                return Ok(falha("falta `arquivos`: declare ao menos um padrão."));
            }
            brief_declarar(&de, globs, &s("criterio_de_pronto"))
        }
        outro => falha(format!("ferramenta desconhecida: {outro}")),
    })
}

fn projetos_listar(ctx: &McpCtx) -> Value {
    if ctx.projects.is_empty() {
        return texto("Nenhum projeto aberto no Argus.");
    }
    let linhas: Vec<String> = ctx
        .projects
        .iter()
        .map(|p| format!("- {} — {}", nome_do_projeto(p), p.display()))
        .collect();
    texto(linhas.join("\n"))
}

fn nome_do_projeto(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

/// Uma nota é do projeto quando o `projetos:` do frontmatter o cita. Nota sem
/// `projetos:` vale para todos: é preferência geral do usuário, e esconder isso
/// do agente seria pior do que mostrar.
fn da_memoria_do_projeto(n: &crate::memory::MemoryNote, projeto: &str) -> bool {
    n.projetos.is_empty() || n.projetos.iter().any(|p| p.eq_ignore_ascii_case(projeto))
}

fn memoria_buscar(ctx: &McpCtx, consulta: &str, projeto: &str, todos: bool) -> Value {
    let Some(root) = ctx.root.as_ref() else {
        return falha("não há raiz aberta no Argus: a memória vive em <raiz>/_Argus/Memoria.");
    };
    let notas = match crate::memory::list_notes(root) {
        Ok(n) => n,
        Err(e) => return falha(format!("não deu para ler a memória: {e}")),
    };
    let alvo: Vec<crate::memory::MemoryNote> = if todos || projeto.is_empty() {
        notas
    } else {
        notas.into_iter().filter(|n| da_memoria_do_projeto(n, projeto)).collect()
    };

    let termos: Vec<String> = consulta.split_whitespace().map(str::to_lowercase).collect();
    let mut achadas: Vec<&crate::memory::MemoryNote> = alvo
        .iter()
        .filter(|n| {
            if termos.is_empty() {
                return true;
            }
            // O texto da nota entra na busca: o resumo é uma linha só, e a
            // decisão que se procura costuma estar no corpo.
            let corpo = std::fs::read_to_string(&n.path).unwrap_or_default().to_lowercase();
            let cabeca = format!("{} {}", n.name, n.summary).to_lowercase();
            termos.iter().all(|t| cabeca.contains(t) || corpo.contains(t))
        })
        .collect();
    achadas.truncate(MAX_RESULTADOS);

    if achadas.is_empty() {
        return texto(match (termos.is_empty(), projeto.is_empty() || todos) {
            (true, _) => "A memória está vazia.".to_string(),
            (false, true) => format!("Nada na memória para \"{consulta}\"."),
            (false, false) => format!("Nada na memória do projeto {projeto} para \"{consulta}\". Para procurar em toda a memória, chame de novo com todos_os_projetos: true."),
        });
    }

    let mut linhas: Vec<String> = Vec::new();
    if todos && !projeto.is_empty() {
        linhas.push(format!("(busca em toda a memória, não só no projeto {projeto})"));
    }
    for n in &achadas {
        let quando = n.atualizado.as_deref().unwrap_or("sem data");
        let tipo = n.tipo.as_deref().unwrap_or("—");
        linhas.push(format!("- [[{}]] ({tipo}, {quando}) — {}\n  {}", n.name, n.summary, n.path.display()));
    }
    texto(linhas.join("\n"))
}

fn mural_ver() -> Value {
    let m = crate::mural::global();
    let now = crate::mural::agora();
    let claims = m.list(now);
    let recados = m.recados();
    let briefs = m.briefs();
    if claims.is_empty() && recados.is_empty() && briefs.is_empty() {
        return texto("O mural está vazio: ninguém mexendo em arquivo e nenhum recado.");
    }
    let mut partes: Vec<String> = Vec::new();
    // Os briefs vêm primeiro: dizem de quem é o quê antes de dizer o que
    // aconteceu, que é a ordem em que a informação serve.
    if !briefs.is_empty() {
        let linhas: Vec<String> = briefs
            .iter()
            .map(|b| match b.criterio.is_empty() {
                true => format!("- {} responde por {}", b.de.nome(), b.arquivos.join(", ")),
                false => format!("- {} responde por {} (pronto quando: {})", b.de.nome(), b.arquivos.join(", "), b.criterio),
            })
            .collect();
        partes.push(format!("Terreno declarado:\n{}", linhas.join("\n")));
    }
    if !claims.is_empty() {
        let linhas: Vec<String> = claims
            .iter()
            .take(MAX_RESULTADOS)
            .map(|c| format!("- {} — {} ({})", c.path, if c.write { "escrevendo" } else { "lendo" }, c.quem()))
            .collect();
        partes.push(format!("Arquivos:\n{}", linhas.join("\n")));
    }
    if !recados.is_empty() {
        let linhas: Vec<String> = recados
            .iter()
            .rev()
            .take(MAX_RESULTADOS)
            .rev()
            .map(|r| format!("- {}: {}", r.de.nome(), r.texto))
            .collect();
        partes.push(format!("Recados:\n{}", linhas.join("\n")));
    }
    texto(partes.join("\n\n"))
}

fn brief_declarar(de: &str, arquivos: Vec<String>, criterio: &str) -> Value {
    let b = crate::mural::Brief {
        de: Quem::sub(0, de),
        arquivos: arquivos.clone(),
        criterio: criterio.to_string(),
        at: crate::mural::agora(),
    };
    match crate::mural::global().declarar(b) {
        Ok(_) => texto(format!(
            "Terreno declarado para {de}: {}. O brief foi postado no mural para todos.",
            arquivos.join(", ")
        )),
        Err(choques) => {
            let linhas: Vec<String> = choques
                .iter()
                .map(|c| format!("- `{}` invade `{}`, que já é de {}", c.meu, c.dele, c.com.nome()))
                .collect();
            // Recusa é o ponto da ferramenta, então ela explica o que estreitar.
            falha(format!(
                "Declaração recusada: o terreno choca com o de outro agente.\n{}\n\nEstreite os padrões e declare de novo. Nada foi registrado.",
                linhas.join("\n")
            ))
        }
    }
}

fn mural_postar(texto_recado: &str, de: &str, para: Option<&Vec<Value>>) -> Value {
    // Quem vem de fora não está em conversa nenhuma: tarefa 0 é o "de fora".
    // O nome é de quem chamou — sem nome, fica `mcp`, que é a verdade.
    let autor = Quem::sub(0, if de.is_empty() { "mcp" } else { de });
    let alvos: Vec<Alvo> = para
        .map(|v| {
            v.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| if s.to_lowercase().starts_with("tarefa ") { Alvo::Grupo(s.to_string()) } else { Alvo::Agente(s.to_string()) })
                .collect()
        })
        .unwrap_or_default();
    let destino = if alvos.is_empty() {
        "todos".to_string()
    } else {
        alvos
            .iter()
            .map(|a| match a {
                Alvo::Agente(n) | Alvo::Grupo(n) => n.clone(),
                Alvo::Todos => "todos".to_string(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let r = crate::mural::global().postar(autor, alvos, texto_recado, crate::mural::agora());
    texto(format!(
        "Recado {} postado para {destino}. Quem for destinatário recebe no começo do próximo turno dele.",
        r.id
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> McpCtx {
        McpCtx { root: None, projects: vec![PathBuf::from("D:/Dev/Argus"), PathBuf::from("D:/Dev/Scale")] }
    }

    fn pedir(metodo: &str, params: Value) -> Value {
        handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": metodo, "params": params }), &ctx()).expect("tem resposta")
    }

    fn chamar_tool(nome: &str, args: Value) -> String {
        let r = pedir("tools/call", json!({ "name": nome, "arguments": args }));
        r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
    }

    #[test]
    fn aperto_de_mao_e_catalogo() {
        let r = pedir("initialize", json!({ "protocolVersion": PROTOCOL_VERSION }));
        assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(r["result"]["serverInfo"]["name"], "argus");

        let r = pedir("tools/list", json!({}));
        let nomes: Vec<&str> = r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(nomes, ["memoria_buscar", "projetos_listar", "mural_ver", "brief_declarar", "mural_postar"]);
        // Toda ferramenta tem esquema de entrada: sem isso o cliente não chama.
        assert!(r["result"]["tools"].as_array().unwrap().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }

    /// Notificação não tem `id` e não pode receber resposta — nem de erro.
    #[test]
    fn notificacao_nao_responde() {
        assert!(handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), &ctx()).is_none());
        let r = handle(&json!({ "jsonrpc": "2.0", "id": 7, "method": "inventado" }), &ctx()).unwrap();
        assert_eq!(r["error"]["code"], -32601);
        assert_eq!(r["id"], 7);
    }

    #[test]
    fn ferramenta_desconhecida_e_erro_da_ferramenta_nao_do_protocolo() {
        let r = pedir("tools/call", json!({ "name": "formatar_disco", "arguments": {} }));
        assert!(r.get("error").is_none(), "o protocolo não falhou: {r}");
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("desconhecida"));
    }

    #[test]
    fn lista_projetos() {
        let t = chamar_tool("projetos_listar", json!({}));
        assert!(t.contains("Argus") && t.contains("Scale"), "{t}");
    }

    /// Sem raiz aberta a memória não existe, e a ferramenta diz isso em vez de
    /// devolver lista vazia — que o agente leria como "não há nada gravado".
    #[test]
    fn memoria_sem_raiz_explica_em_vez_de_mentir() {
        let r = pedir("tools/call", json!({ "name": "memoria_buscar", "arguments": { "consulta": "x" } }));
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("raiz"));
    }

    #[test]
    fn so_nota_do_projeto_ou_sem_projeto_nenhum() {
        let nota = |projetos: Vec<&str>| crate::memory::MemoryNote {
            name: "n".into(),
            path: PathBuf::new(),
            tipo: None,
            projetos: projetos.into_iter().map(str::to_string).collect(),
            atualizado: None,
            summary: String::new(),
        };
        assert!(da_memoria_do_projeto(&nota(vec![]), "Argus"), "nota geral vale para todos");
        assert!(da_memoria_do_projeto(&nota(vec!["argus"]), "Argus"), "caixa não importa");
        assert!(!da_memoria_do_projeto(&nota(vec!["Scale"]), "Argus"));
    }

    #[test]
    fn postar_endereca_agente_e_conversa() {
        let t = chamar_tool("mural_postar", json!({ "texto": "parei no mural.rs", "de": "revisor", "para": ["tarefa 3", "parser"] }));
        assert!(t.contains("tarefa 3") && t.contains("parser"), "{t}");
        // O recado chegou mesmo ao mural do processo.
        let visto = chamar_tool("mural_ver", json!({}));
        assert!(visto.contains("revisor: parei no mural.rs"), "{visto}");
        // E chega a quem foi endereçado.
        let q = crate::mural::Quem::sub(3, "qualquer-um");
        assert!(crate::mural::global().receber(&q).iter().any(|r| r.texto == "parei no mural.rs"));
    }

    /// A recusa é o ponto da ferramenta: ela tem de dizer o que invadiu o quê,
    /// senão o agente só sabe que falhou e repete o mesmo padrão.
    #[test]
    fn brief_recusado_explica_o_que_estreitar() {
        let eu = Quem::sub(0, "mcp-dono");
        crate::mural::global().encerrar_brief(&eu);
        let t = chamar_tool("brief_declarar", json!({ "de": "mcp-dono", "arquivos": ["mcp/teste/**"], "criterio_de_pronto": "verde" }));
        assert!(t.contains("Terreno declarado"), "{t}");

        let r = pedir("tools/call", json!({ "name": "brief_declarar", "arguments": { "de": "mcp-intruso", "arquivos": ["mcp/teste/a.rs"] } }));
        assert_eq!(r["result"]["isError"], true);
        let t = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("mcp/teste/a.rs") && t.contains("mcp/teste/**") && t.contains("mcp-dono"), "{t}");
        assert!(t.contains("Nada foi registrado"), "{t}");

        // O brief aceito aparece no mural, com o critério.
        let visto = chamar_tool("mural_ver", json!({}));
        assert!(visto.contains("mcp-dono responde por mcp/teste/** (pronto quando: verde)"), "{visto}");
        crate::mural::global().encerrar_brief(&eu);
    }

    #[test]
    fn brief_sem_dono_ou_sem_arquivo_e_recusado() {
        for args in [json!({ "arquivos": ["a.rs"] }), json!({ "de": "x", "arquivos": [] })] {
            let r = pedir("tools/call", json!({ "name": "brief_declarar", "arguments": args }));
            assert_eq!(r["result"]["isError"], true, "{r}");
        }
    }

    #[test]
    fn recado_vazio_e_recusado() {
        let r = pedir("tools/call", json!({ "name": "mural_postar", "arguments": { "texto": "   " } }));
        assert_eq!(r["result"]["isError"], true);
    }
}
