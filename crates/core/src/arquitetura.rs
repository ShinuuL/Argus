//! Varredura determinística da arquitetura de pastas e documentos.
//!
//! Não é IA: são convenções do vault (`_Argus`), do projeto e das skills.
//! Olha o que falta (documentos básicos, `SKILL.md`, nota do projeto no
//! cofre, frontmatter das notas de memória) e o que está quebrado no índice
//! da memória. O resultado entra no mapa de qualidade (`Mapa::arquitetura`).
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::agentdefs::parse_front;
use crate::checklist;
use crate::memory;

/// Pastas que não entram na procura de skills/diagnóstico do projeto.
const PULADAS: &[&str] = &[
    ".git", ".hg", ".svn", "node_modules", "target", "dist", "build", "out", ".venv", "venv", ".next", ".nuxt",
    ".svelte-kit", "__pycache__", ".mypy_cache", ".pytest_cache", "coverage", ".gradle", ".idea", ".vscode", ".argus",
    "_Argus",
];

/// Pastas das CLIs que podem guardar skills locais.
const DIRS_CLI: &[&str] = &[".claude", ".agents", ".opencode", ".ai"];

/// Identificadores estáveis de categoria (a interface traduz para o rótulo).
pub const CAT_DOCUMENTO: &str = "documento";
pub const CAT_SKILL: &str = "skill";
pub const CAT_FRONTMATTER: &str = "frontmatter";
pub const CAT_MEMORIA: &str = "memoria";
pub const CAT_PROJETO: &str = "projeto";

/// `falta` = arquivo/campo obrigatório ausente; `aviso` = convém arrumar.
pub const NIVEL_FALTA: &str = "falta";
pub const NIVEL_AVISO: &str = "aviso";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Achado {
    pub categoria: String,
    pub nivel: String,
    /// Caminho relativo à raiz varrida (`../Argus.md` quando é a nota irmã).
    pub caminho: String,
    pub mensagem: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ResumoArquitetura {
    pub achados: usize,
    pub faltas: usize,
    pub avisos: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Arquitetura {
    pub pasta: String,
    pub achados: Vec<Achado>,
    pub resumo: ResumoArquitetura,
}

/// Varre `raiz`. Se for um vault (tem `_Argus`), confere o vault e cada
/// projeto filho; se for um projeto dentro do vault, confere o projeto, a
/// nota dele e as notas de memória relacionadas; senão confere só o projeto.
pub fn varrer(raiz: &Path) -> Arquitetura {
    let mut achados = Vec::new();
    let vault = achar_vault(raiz);
    match vault.as_deref() {
        Some(v) if mesmo_caminho(v, raiz) => {
            conf_ferir_vault(v, &mut achados);
            for (nome, dir) in projetos_do_vault(v) {
                conf_ferir_projeto(&dir, &nome, Some(v), v, false, &mut achados);
            }
        }
        Some(v) => {
            let base = raiz;
            conf_ferir_projeto(raiz, "", Some(v), base, true, &mut achados);
        }
        None => conf_ferir_projeto(raiz, "", None, raiz, false, &mut achados),
    }
    achados.sort_by(|a, b| (&a.categoria, &a.caminho, &a.mensagem).cmp(&(&b.categoria, &b.caminho, &b.mensagem)));
    achados.dedup();
    let faltas = achados.iter().filter(|a| a.nivel == NIVEL_FALTA).count();
    let avisos = achados.iter().filter(|a| a.nivel == NIVEL_AVISO).count();
    Arquitetura {
        pasta: raiz.to_string_lossy().into_owned(),
        resumo: ResumoArquitetura { achados: achados.len(), faltas, avisos },
        achados,
    }
}

fn mesmo_caminho(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn achar_vault(raiz: &Path) -> Option<PathBuf> {
    if raiz.join(memory::DIR).is_dir() {
        return Some(raiz.to_path_buf());
    }
    let pai = raiz.parent()?;
    pai.join(memory::DIR).is_dir().then(|| pai.to_path_buf())
}

/// Pastas filhas que o workspace trata como projeto (mesma regra de `workspace::scan`).
fn projetos_do_vault(vault: &Path) -> Vec<(String, PathBuf)> {
    let Ok(ler) = std::fs::read_dir(vault) else { return Vec::new() };
    let mut itens: Vec<_> = ler.flatten().collect();
    itens.sort_by_key(|e| e.file_name());
    let mut out = Vec::new();
    for e in itens {
        let nome = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if !path.is_dir() || nome.starts_with('.') || nome == "node_modules" || nome == memory::DIR {
            continue;
        }
        out.push((nome, path));
    }
    out
}

fn falta(out: &mut Vec<Achado>, categoria: &str, caminho: String, mensagem: impl Into<String>) {
    out.push(Achado {
        categoria: categoria.into(),
        nivel: NIVEL_FALTA.into(),
        caminho,
        mensagem: mensagem.into(),
    });
}

fn aviso(out: &mut Vec<Achado>, categoria: &str, caminho: String, mensagem: impl Into<String>) {
    out.push(Achado {
        categoria: categoria.into(),
        nivel: NIVEL_AVISO.into(),
        caminho,
        mensagem: mensagem.into(),
    });
}

/// Caminho para mostrar: relativo à base; se for irmão (nota do projeto), `../nome`.
fn exibir(base: &Path, p: &Path) -> String {
    if let Ok(r) = p.strip_prefix(base) {
        return r.to_string_lossy().replace('\\', "/");
    }
    if p.parent() == base.parent() {
        if let Some(n) = p.file_name() {
            return format!("../{}", n.to_string_lossy());
        }
    }
    p.to_string_lossy().replace('\\', "/")
}

fn juntar(prefixo: &str, rel: &str) -> String {
    if prefixo.is_empty() {
        rel.replace('\\', "/")
    } else {
        format!("{}/{}", prefixo.trim_end_matches('/'), rel.replace('\\', "/"))
    }
}

fn conf_ferir_vault(vault: &Path, out: &mut Vec<Achado>) {
    let dir = vault.join(memory::DIR);
    let prefs = dir.join(memory::PREFS);
    let index = dir.join(memory::INDEX);
    let notas = dir.join(memory::NOTES);

    if !prefs.is_file() {
        falta(out, CAT_DOCUMENTO, exibir(vault, &prefs), format!("Falta {} (preferências globais)", memory::PREFS));
    } else if let Ok(texto) = std::fs::read_to_string(&prefs) {
        conferir_campos_front(&texto, &prefs, vault, &["tipo", "atualizado"], out);
    }

    let links = if !index.is_file() {
        falta(out, CAT_DOCUMENTO, exibir(vault, &index), format!("Falta o índice da memória ({})", memory::INDEX));
        BTreeSet::new()
    } else {
        let texto = std::fs::read_to_string(&index).unwrap_or_default();
        links_wiki(&texto)
    };

    if !notas.is_dir() {
        falta(out, CAT_MEMORIA, exibir(vault, &notas), "Falta a pasta de notas da memória");
        return;
    }
    let mut nomes = BTreeSet::new();
    let mut arquivos = arquivos_md(&notas);
    for p in arquivos.drain(..) {
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        nomes.insert(stem);
        let rel = exibir(vault, &p);
        conferir_nota_memoria(&p, &rel, Some(&links), out);
    }
    for link in &links {
        if !nomes.contains(link) {
            falta(
                out,
                CAT_MEMORIA,
                exibir(vault, &notas.join(format!("{link}.md"))),
                format!("O índice aponta para [[{link}]], mas a nota não existe"),
            );
        }
    }
}

fn conf_ferir_projeto(dir: &Path, prefixo: &str, vault: Option<&Path>, base: &Path, checar_memoria: bool, out: &mut Vec<Achado>) {
    let tem = |nome: &str| dir.join(nome).is_file();

    if !tem("README.md") {
        falta(out, CAT_DOCUMENTO, juntar(prefixo, "README.md"), "Falta o README.md do projeto");
    }
    if !tem("AGENTS.md") && !tem("CLAUDE.md") {
        falta(out, CAT_DOCUMENTO, juntar(prefixo, "AGENTS.md"), "Falta AGENTS.md ou CLAUDE.md com as regras para agentes");
    }
    if checklist::find_file(dir).is_none() {
        aviso(
            out,
            CAT_DOCUMENTO,
            juntar(prefixo, "PENDENCIAS.md"),
            "Falta PENDENCIAS.md ou PROXIMOS_PASSOS.md para acompanhar o que está aberto",
        );
    }
    if dir.join(".git").exists() && !dir.join(".gitignore").is_file() {
        aviso(out, CAT_DOCUMENTO, juntar(prefixo, ".gitignore"), "O projeto tem .git e está sem .gitignore");
    }

    conferir_skills(dir, prefixo, base, out);

    if let Some(vault) = vault {
        if dir.parent().map(|p| mesmo_caminho(p, vault)).unwrap_or(false) {
            if let Some(nome) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) {
                let nota = vault.join(format!("{nome}.md"));
                if !nota.is_file() {
                    falta(
                        out,
                        CAT_PROJETO,
                        juntar(prefixo, &exibir(base, &nota)),
                        format!("Falta a nota do projeto (mapa do projeto) no cofre: {nome}.md"),
                    );
                } else if std::fs::metadata(&nota).map(|m| m.len() == 0).unwrap_or(false) {
                    aviso(out, CAT_PROJETO, juntar(prefixo, &exibir(base, &nota)), "A nota do projeto no cofre está vazia");
                }
                if checar_memoria {
                    conferir_memoria_do_projeto(vault, &nome, base, prefixo, out);
                }
            }
        }
    }
}

fn conferir_skills(dir: &Path, prefixo: &str, base: &Path, out: &mut Vec<Achado>) {
    let mut dirs = Vec::new();
    achar_dirs_skills(dir, 0, &mut dirs);
    dirs.sort();
    let mut achou = 0usize;
    for skills in dirs {
        let Ok(ler) = std::fs::read_dir(&skills) else { continue };
        let mut itens: Vec<_> = ler.flatten().collect();
        itens.sort_by_key(|e| e.file_name());
        for e in itens {
            let Ok(ft) = e.file_type() else { continue };
            if !ft.is_dir() {
                continue;
            }
            achou += 1;
            let nome = e.file_name().to_string_lossy().into_owned();
            let md = e.path().join("SKILL.md");
            let rel = juntar(prefixo, &exibir(base, &md));
            if !md.is_file() {
                falta(out, CAT_SKILL, rel, format!("Skill \"{nome}\" sem SKILL.md"));
                continue;
            }
            let texto = std::fs::read_to_string(&md).unwrap_or_default();
            conferir_front_skill(&texto, &rel, out);
        }
    }
    if achou == 0 {
        aviso(
            out,
            CAT_SKILL,
            juntar(prefixo, ".claude/skills"),
            "Nenhuma skill local encontrada (.claude/skills, .agents/skills ou .opencode/skills)",
        );
    }
}

fn achar_dirs_skills(dir: &Path, nivel: usize, out: &mut Vec<PathBuf>) {
    if nivel > 5 {
        return;
    }
    let Ok(ler) = std::fs::read_dir(dir) else { return };
    let mut itens: Vec<_> = ler.flatten().collect();
    itens.sort_by_key(|e| e.file_name());
    for e in itens {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let nome = e.file_name().to_string_lossy().into_owned();
        if DIRS_CLI.contains(&nome.as_str()) {
            let skills = e.path().join("skills");
            if skills.is_dir() {
                out.push(skills);
            }
            continue;
        }
        if nome.starts_with('.') || PULADAS.contains(&nome.as_str()) {
            continue;
        }
        achar_dirs_skills(&e.path(), nivel + 1, out);
    }
}

fn tem_frontmatter(texto: &str) -> bool {
    texto
        .strip_prefix('\u{feff}')
        .unwrap_or(texto)
        .lines()
        .next()
        .map(|l| l.trim() == "---")
        .unwrap_or(false)
}

fn conferir_front_skill(texto: &str, rel: &str, out: &mut Vec<Achado>) {
    if !tem_frontmatter(texto) {
        falta(out, CAT_FRONTMATTER, rel.to_string(), "SKILL.md sem frontmatter (name e description)");
        return;
    }
    let front = parse_front(texto);
    let faltam: Vec<&str> = ["name", "description"]
        .into_iter()
        .filter(|k| front.fields.get(*k).map(|v| v.trim().is_empty()).unwrap_or(true))
        .collect();
    if !faltam.is_empty() {
        falta(out, CAT_FRONTMATTER, rel.to_string(), format!("Frontmatter de SKILL.md sem campo(s): {}", faltam.join(", ")));
    }
}

fn conferir_campos_front(texto: &str, p: &Path, base: &Path, campos: &[&str], out: &mut Vec<Achado>) {
    let rel = exibir(base, p);
    if !tem_frontmatter(texto) {
        falta(out, CAT_FRONTMATTER, rel, "Arquivo sem frontmatter");
        return;
    }
    let front = parse_front(texto);
    let faltam: Vec<&str> = campos
        .iter()
        .copied()
        .filter(|k| {
            let v = front.fields.get(*k).map(String::as_str).unwrap_or("");
            // `projetos: []` é válido; os demais exigem valor.
            !front.fields.contains_key(*k) || (*k != "projetos" && v.trim().is_empty())
        })
        .collect();
    if !faltam.is_empty() {
        falta(out, CAT_FRONTMATTER, rel, format!("Frontmatter sem campo(s): {}", faltam.join(", ")));
    }
    if let Some(data) = front.fields.get("atualizado") {
        if !data.trim().is_empty() && !data_valida(data.trim()) {
            aviso(out, CAT_FRONTMATTER, exibir(base, p), format!("Data de atualização inválida (use AAAA-MM-DD): {data}"));
        }
    }
}

fn conferir_nota_memoria(p: &Path, rel: &str, links: Option<&BTreeSet<String>>, out: &mut Vec<Achado>) {
    let texto = std::fs::read_to_string(p).unwrap_or_default();
    if !tem_frontmatter(&texto) {
        falta(out, CAT_FRONTMATTER, rel.to_string(), "Nota de memória sem frontmatter");
    } else {
        let front = parse_front(&texto);
        let faltam: Vec<&str> = ["tipo", "projetos", "atualizado"]
            .into_iter()
            .filter(|k| {
                let v = front.fields.get(*k).map(String::as_str).unwrap_or("");
                !front.fields.contains_key(*k) || (*k != "projetos" && v.trim().is_empty())
            })
            .collect();
        if !faltam.is_empty() {
            falta(out, CAT_FRONTMATTER, rel.to_string(), format!("Frontmatter sem campo(s): {}", faltam.join(", ")));
        }
        if let Some(data) = front.fields.get("atualizado") {
            if !data.trim().is_empty() && !data_valida(data.trim()) {
                aviso(out, CAT_FRONTMATTER, rel.to_string(), format!("Data de atualização inválida (use AAAA-MM-DD): {data}"));
            }
        }
    }
    if let Some(links) = links {
        if links.is_empty() {
            return;
        }
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if !links.contains(&stem) {
            aviso(out, CAT_MEMORIA, rel.to_string(), format!("Nota não está no índice {}: [[{stem}]]", memory::INDEX));
        }
    }
}

fn dados_projeto(front: &crate::agentdefs::Front) -> Vec<String> {
    front
        .fields
        .get("projetos")
        .map(|v| v.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

fn conferir_memoria_do_projeto(vault: &Path, nome: &str, base: &Path, prefixo: &str, out: &mut Vec<Achado>) {
    let dir = vault.join(memory::DIR);
    let notas = dir.join(memory::NOTES);
    if !notas.is_dir() {
        return;
    }
    let links = std::fs::read_to_string(dir.join(memory::INDEX)).map(|t| links_wiki(&t)).ok();
    let proj = nome.to_lowercase();
    let slug = slug(&proj);
    for p in arquivos_md(&notas) {
        let texto = std::fs::read_to_string(&p).unwrap_or_default();
        let front = parse_front(&texto);
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        let por_campo = dados_projeto(&front).iter().any(|x| *x == proj);
        let por_nome = !slug.is_empty() && (stem.starts_with(&format!("{slug}-")) || stem == slug);
        if !por_campo && !por_nome {
            continue;
        }
        let rel = juntar(prefixo, &exibir(base, &p));
        conferir_nota_memoria(&p, &rel, links.as_ref(), out);
    }
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn data_valida(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    if !b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()) {
        return false;
    }
    let mes: u32 = s[5..7].parse().unwrap_or(0);
    let dia: u32 = s[8..10].parse().unwrap_or(0);
    (1..=12).contains(&mes) && (1..=31).contains(&dia)
}

fn arquivos_md(dir: &Path) -> Vec<PathBuf> {
    let Ok(ler) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = ler
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().map(|x| x.eq_ignore_ascii_case("md")).unwrap_or(false))
        .collect();
    v.sort();
    v
}

fn links_wiki(texto: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut resto = texto;
    while let Some(i) = resto.find("[[") {
        let depois = &resto[i + 2..];
        let Some(fim) = depois.find("]]") else { break };
        let bruto = &depois[..fim];
        let alvo = bruto.split('|').next().unwrap_or(bruto).split('#').next().unwrap_or(bruto).trim();
        if !alvo.is_empty() {
            out.insert(alvo.to_string());
        }
        resto = &depois[fim + 2..];
    }
    out
}

#[cfg(test)]
mod testes {
    use super::*;

    fn pasta(nome: &str) -> tempfile::TempDir {
        tempfile::Builder::new().prefix(&format!("argus-arq-{nome}-")).tempdir().unwrap()
    }

    fn achar<'a>(a: &'a Arquitetura, categoria: &str, trecho_caminho: &str, trecho_msg: &str) -> bool {
        a.achados.iter().any(|x| x.categoria == categoria && x.caminho.contains(trecho_caminho) && x.mensagem.contains(trecho_msg))
    }

    #[test]
    fn projeto_completo_nao_tem_achados() {
        let g = pasta("ok");
        let raiz = g.path();
        let vault = raiz.join("Cofre");
        let proj = vault.join("Loja");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("README.md"), "# Loja\n").unwrap();
        std::fs::write(proj.join("AGENTS.md"), "# Regras\n").unwrap();
        std::fs::write(proj.join("PENDENCIAS.md"), "- [ ] nada\n").unwrap();
        std::fs::create_dir_all(proj.join(".claude/skills/publicar")).unwrap();
        std::fs::write(
            proj.join(".claude/skills/publicar/SKILL.md"),
            "---\nname: publicar\ndescription: Publica a loja\n---\n# Publicar\n",
        )
        .unwrap();
        std::fs::create_dir_all(vault.join("_Argus/Memoria")).unwrap();
        std::fs::write(
            vault.join("_Argus/Preferencias.md"),
            "---\ntipo: preferencias\natualizado: 2026-12-17\n---\n# Preferências\n",
        )
        .unwrap();
        std::fs::write(vault.join("_Argus/Memoria.md"), "# Memória\n\n- [[loja-precos]]: preços\n").unwrap();
        std::fs::write(
            vault.join("_Argus/Memoria/loja-precos.md"),
            "---\ntipo: decisao\nprojetos: [Loja]\natualizado: 2026-12-17\n---\n# Preços\n",
        )
        .unwrap();
        std::fs::write(vault.join("Loja.md"), "# Loja\n\nMapa do projeto.\n").unwrap();

        let a = varrer(&proj);
        assert!(a.achados.is_empty(), "{:#?}", a.achados);
        assert_eq!(a.resumo.achados, 0);
    }

    #[test]
    fn acha_faltas_do_projeto_e_da_memoria() {
        let g = pasta("faltas");
        let raiz = g.path();
        let vault = raiz.join("Cofre");
        let proj = vault.join("Loja");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::create_dir_all(proj.join(".claude/skills/quebrada")).unwrap();
        std::fs::create_dir_all(proj.join(".claude/skills/sem-campos")).unwrap();
        std::fs::write(proj.join(".claude/skills/sem-campos/SKILL.md"), "---\nname: sem-campos\n---\n# Sem descrição\n").unwrap();
        std::fs::create_dir_all(vault.join("_Argus/Memoria")).unwrap();
        std::fs::write(vault.join("_Argus/Memoria.md"), "# Memória\n\n- [[loja-sem-front]]: resumo\n- [[nao-existe]]: fantasma\n").unwrap();
        std::fs::write(vault.join("_Argus/Memoria/loja-sem-front.md"), "# Sem frontmatter\n").unwrap();
        std::fs::write(
            vault.join("_Argus/Memoria/loja-data-ruim.md"),
            "---\ntipo: decisao\nprojetos: [Loja]\natualizado: 17/12/2026\n---\n# Data\n",
        )
        .unwrap();

        let a = varrer(&proj);
        assert!(achar(&a, CAT_DOCUMENTO, "README.md", "Falta o README.md"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_DOCUMENTO, "AGENTS.md", "AGENTS.md ou CLAUDE.md"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_SKILL, "quebrada/SKILL.md", "sem SKILL.md"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_FRONTMATTER, "sem-campos/SKILL.md", "description"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_PROJETO, "../Loja.md", "nota do projeto"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_FRONTMATTER, "loja-sem-front.md", "sem frontmatter"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_FRONTMATTER, "loja-data-ruim.md", "Data de atualização inválida"), "{:#?}", a.achados);
        assert!(a.achados.iter().any(|x| x.categoria == CAT_MEMORIA && x.mensagem.contains("não está no índice")), "{:#?}", a.achados);
    }

    #[test]
    fn vault_confere_indice_e_notas_de_todos_os_projetos() {
        let g = pasta("vault");
        let vault = g.path();
        std::fs::create_dir_all(vault.join("_Argus/Memoria")).unwrap();
        std::fs::create_dir_all(vault.join("Loja")).unwrap();
        std::fs::create_dir_all(vault.join("Outro")).unwrap();
        std::fs::write(vault.join("_Argus/Memoria.md"), "# Memória\n\n- [[nota-solida]]: ok\n- [[fantasma]]: sumiu\n").unwrap();
        std::fs::write(
            vault.join("_Argus/Memoria/nota-solida.md"),
            "---\ntipo: decisao\nprojetos: [Loja]\natualizado: 2026-12-01\n---\n# Ok\n",
        )
        .unwrap();
        std::fs::write(vault.join("_Argus/Memoria/nota-solida-2.md"), "---\ntipo: fato\nprojetos: []\natualizado: 2026-13-40\n---\n# Data ruim\n").unwrap();

        let a = varrer(vault);
        assert!(achar(&a, CAT_DOCUMENTO, "_Argus/Preferencias.md", "preferências globais"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_MEMORIA, "fantasma.md", "não existe"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_FRONTMATTER, "nota-solida-2.md", "inválida"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_DOCUMENTO, "Loja/README.md", "README.md"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_DOCUMENTO, "Outro/README.md", "README.md"), "{:#?}", a.achados);
        assert!(achar(&a, CAT_PROJETO, "Loja.md", "nota do projeto"), "{:#?}", a.achados);
    }
}
