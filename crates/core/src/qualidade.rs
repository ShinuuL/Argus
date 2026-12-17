//! Mapa de qualidade do código: varredura determinística da pasta do projeto.
//!
//! Mesmo código, mesmo mapa: nada aqui pergunta a uma IA. Para cada arquivo de
//! código a varredura acha as rotinas (função, método, procedure), mede o
//! tamanho, a complexidade (decisões) e o aninhamento de cada uma, e procura
//! problemas que se acham pelo texto: SQL montado com texto, erro engolido,
//! senha ou chave escrita no código, marcas TODO/FIXME e arquivo grande.
//!
//! O resultado tem o formato que o visualizador do mapa lê em `window.MAPA`
//! (`resumo` + `units`, cada unidade com `rotinas`, `problemas` e `usa`).
//! O valor de uma senha achada nunca entra no resultado: só a linha.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Teto de arquivos lidos numa varredura.
pub const MAX_ARQUIVOS: usize = 4000;
/// Arquivo maior que isto é ignorado (gerado, minificado ou dado).
const MAX_BYTES: u64 = 600 * 1024;

/// Pastas que nunca são varridas: dependências, saída de build e metadados.
const PULAR: &[&str] = &[
    ".git", ".hg", ".svn", "node_modules", "target", "dist", "build", "out", "bin", "obj", "lib", "vendor", ".argus",
    ".next", ".nuxt", ".svelte-kit", ".venv", "venv", "env", "__pycache__", ".mypy_cache", ".pytest_cache", "coverage",
    "gen", ".gradle", ".idea", ".vscode", "backup", "__history", "__recovery",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ling {
    Pascal,
    Chaves,
    Python,
}

fn linguagem(p: &Path) -> Option<Ling> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    // Arquivo minificado ou de tipos gerados não é código de gente.
    let nome = p.file_name()?.to_str()?.to_ascii_lowercase();
    if nome.ends_with(".min.js") || nome.ends_with(".d.ts") {
        return None;
    }
    Some(match ext.as_str() {
        "pas" | "pp" | "lpr" | "dpr" => Ling::Pascal,
        "py" => Ling::Python,
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "java" | "cs" | "go" | "c" | "h" | "cpp" | "hpp" | "cc" | "kt"
        | "kts" | "swift" | "php" | "dart" | "scala" => Ling::Chaves,
        _ => return None,
    })
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Rotina {
    pub nome: String,
    /// Linha onde começa (1 = primeira).
    pub linha: usize,
    pub linhas: usize,
    /// Decisões + 1 (complexidade ciclomática aproximada).
    pub complexidade: usize,
    pub aninhamento: usize,
    /// 0 a 100: quanto há de ruim (20+ atenção, 50+ grave).
    pub ruim: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Unidade {
    /// Nome do arquivo; o caminho relativo quando o nome se repete.
    pub nome: String,
    /// Pasta relativa à raiz ("." na raiz).
    pub pasta: String,
    pub caminho: String,
    pub linhas: usize,
    /// 0 a 100 (menos de 50 ruim, menos de 80 atenção).
    pub nota: u32,
    pub problemas: Vec<String>,
    /// Opiniões de agentes: a varredura não preenche (fica para quem quiser somar).
    pub opinioes: Vec<String>,
    pub rotinas: Vec<Rotina>,
    /// Outras unidades do projeto que esta importa.
    pub usa: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Resumo {
    pub nota: u32,
    pub vermelhas: usize,
    pub amarelas: usize,
    pub verdes: usize,
    pub arquivos: usize,
    pub linhas: usize,
    /// Arquivos que ficaram de fora pelo teto de [`MAX_ARQUIVOS`].
    pub ignorados: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Mapa {
    pub raiz: String,
    pub resumo: Resumo,
    pub units: Vec<Unidade>,
    /// Faltas e avisos da arquitetura de pastas e documentos (ver `arquitetura`).
    pub arquitetura: crate::arquitetura::Arquitetura,
}

// ------------------------------------------------------------------ varredura

/// Varre `raiz` e monta o mapa. Determinística: arquivos em ordem de caminho.
pub fn varrer(raiz: &Path) -> Mapa {
    let mut arquivos = Vec::new();
    let mut ignorados = 0;
    listar(raiz, &mut arquivos, &mut ignorados);
    arquivos.sort();

    let mut cruas: Vec<(PathBuf, Ling, String)> = Vec::new();
    for p in arquivos {
        let Some(ling) = linguagem(&p) else { continue };
        let Ok(bytes) = std::fs::read(&p) else { continue };
        // Pascal antigo costuma estar em Latin-1: perde só os acentos.
        let texto = String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect());
        cruas.push((p, ling, texto));
    }

    // Nome curto quando é único; caminho relativo quando repete.
    let rel = |p: &Path| p.strip_prefix(raiz).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let mut vezes: HashMap<String, usize> = HashMap::new();
    for (p, _, _) in &cruas {
        *vezes.entry(nome_de(p)).or_default() += 1;
    }
    // Para achar dependências: radical do arquivo (minúsculo) → nomes.
    let mut por_radical: HashMap<String, Vec<String>> = HashMap::new();
    let nomes: Vec<String> = cruas
        .iter()
        .map(|(p, _, _)| {
            let n = nome_de(p);
            let nome = if vezes[&n] > 1 { rel(p) } else { n };
            por_radical.entry(radical(p)).or_default().push(nome.clone());
            nome
        })
        .collect();

    let mut units = Vec::new();
    for ((p, ling, texto), nome) in cruas.iter().zip(nomes) {
        let codigo = limpar_com(texto, *ling, aspas_atravessam_linha(p), eh_rust(p));
        // Testes do Rust (`#[cfg(test)] mod … { }`) ficam fora: não são o
        // código do arquivo, e a senha falsa de um teste não é vazamento.
        let testes = if eh_rust(p) { trechos_de_teste(&codigo) } else { Vec::new() };
        let codigo = apagar_linhas(&codigo, &testes);
        let texto_sem = apagar_linhas(texto, &testes);
        let texto = &texto_sem;
        let rotinas = rotinas(&codigo, *ling);
        let problemas = problemas(texto, &codigo, *ling, &rotinas);
        let proprio = radical(p);
        let mut deps = importa(&codigo, *ling);
        if *ling == Ling::Chaves {
            deps.extend(importa_js(texto));
        }
        let mut usa: Vec<String> = deps
            .into_iter()
            .filter(|r| *r != proprio)
            .filter_map(|r| por_radical.get(&r).and_then(|v| v.first().cloned()))
            .collect();
        usa.sort();
        usa.dedup();
        let linhas = texto.lines().filter(|l| !l.trim().is_empty()).count();
        let pasta = p.parent().map(|d| rel(d)).filter(|d| !d.is_empty()).unwrap_or_else(|| ".".into());
        let nota = nota(&rotinas, &problemas);
        units.push(Unidade { nome, pasta, caminho: rel(p), linhas, nota, problemas: problemas.into_iter().map(|p| p.texto).collect(), opinioes: vec![], rotinas, usa });
    }

    let linhas: usize = units.iter().map(|u| u.linhas).sum();
    let nota_geral = if linhas == 0 {
        100
    } else {
        (units.iter().map(|u| u.nota as f64 * u.linhas as f64).sum::<f64>() / linhas as f64).round() as u32
    };
    Mapa {
        raiz: raiz.to_string_lossy().into_owned(),
        resumo: Resumo {
            nota: nota_geral,
            vermelhas: units.iter().filter(|u| u.nota < 50).count(),
            amarelas: units.iter().filter(|u| (50..80).contains(&u.nota)).count(),
            verdes: units.iter().filter(|u| u.nota >= 80).count(),
            arquivos: units.len(),
            linhas,
            ignorados,
        },
        units,
        arquitetura: crate::arquitetura::varrer(raiz),
    }
}

fn nome_de(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn radical(p: &Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn listar(dir: &Path, out: &mut Vec<PathBuf>, ignorados: &mut usize) {
    let Ok(ler) = std::fs::read_dir(dir) else { return };
    let mut itens: Vec<_> = ler.flatten().collect();
    itens.sort_by_key(|e| e.file_name());
    for e in itens {
        let Ok(tipo) = e.file_type() else { continue };
        // Link simbólico pode apontar para fora ou fazer laço: não segue.
        if tipo.is_symlink() {
            continue;
        }
        let p = e.path();
        if tipo.is_dir() {
            let nome = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !PULAR.contains(&nome.as_str()) && !nome.starts_with('.') {
                listar(&p, out, ignorados);
            }
        } else if linguagem(&p).is_some() && e.metadata().is_ok_and(|m| m.len() <= MAX_BYTES) {
            if out.len() >= MAX_ARQUIVOS {
                *ignorados += 1;
            } else {
                out.push(p);
            }
        }
    }
}

// ------------------------------------------------------------------ limpeza

/// Troca comentários por espaço e o conteúdo de strings por `s`, mantendo as
/// quebras de linha: as contas de chaves, palavras e linhas não se enganam.
#[cfg(test)]
fn limpar(texto: &str, ling: Ling) -> String {
    limpar_com(texto, ling, false, false)
}

fn eh_rust(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("rs"))
}

/// Linhas (início, fim) dos blocos `#[cfg(test)]` seguidos de `mod … {`, no
/// código já limpo (strings e comentários não confundem as chaves).
fn trechos_de_teste(codigo: &str) -> Vec<(usize, usize)> {
    let linhas: Vec<&str> = codigo.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < linhas.len() {
        if linhas[i].trim() == "#[cfg(test)]" {
            // O item seguinte, pulando outros atributos e linhas vazias.
            let mut k = i + 1;
            while k < linhas.len() && (linhas[k].trim().is_empty() || linhas[k].trim().starts_with("#[")) {
                k += 1;
            }
            let item = linhas.get(k).map(|l| l.trim()).unwrap_or("");
            let eh_mod = item.starts_with("mod ") || item.starts_with("pub mod ") || item.starts_with("pub(crate) mod ");
            if eh_mod && item.ends_with('{') {
                let fim = fecha_chave(&linhas, k);
                out.push((i, fim));
                i = fim + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Troca as linhas dos trechos por linhas vazias, mantendo a numeração.
fn apagar_linhas(texto: &str, trechos: &[(usize, usize)]) -> String {
    if trechos.is_empty() {
        return texto.to_string();
    }
    texto
        .split('\n')
        .enumerate()
        .map(|(n, l)| if trechos.iter().any(|(a, b)| (*a..=*b).contains(&n)) { "" } else { l })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Linguagens em que a string de aspas duplas pode atravessar linhas sem
/// barra no fim (Rust, PHP). Nas outras de chaves, a quebra encerra a string
/// (é erro de sintaxe, e tratar assim evita que um erro engula o arquivo).
fn aspas_atravessam_linha(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(), Some("rs" | "php"))
}

/// `limpar`, dizendo se `"` pode atravessar linhas. Sem isso, um
/// `format!("{a}⏎⏎{b}")` do Rust abria uma string na linha seguinte e engolia a
/// `}` do bloco: no `orchestrator.rs`, `with_todos` aparecia com 1.927 linhas.
fn limpar_com(texto: &str, ling: Ling, multilinha: bool, rust: bool) -> String {
    let mut l = Limpador { c: texto.chars().collect(), out: String::with_capacity(texto.len()), i: 0, ling, multilinha, rust };
    while l.i < l.c.len() {
        if l.comentario_bloco() || l.raw_string() || l.comentario_linha() || l.string() {
            continue;
        }
        l.out.push(l.c[l.i]);
        l.i += 1;
    }
    l.out
}

/// Estado da limpeza: o texto em caracteres, a saída e a posição. Cada etapa
/// consome o trecho que reconhece em `i` e diz se consumiu.
struct Limpador {
    c: Vec<char>,
    out: String,
    i: usize,
    ling: Ling,
    multilinha: bool,
    rust: bool,
}

impl Limpador {
    fn em(&self, i: usize, s: &str) -> bool {
        s.chars().enumerate().all(|(k, ch)| self.c.get(i + k) == Some(&ch))
    }

    /// Copia até `fim` trocando o conteúdo por `troca` e mantendo as quebras.
    fn ate(&mut self, fim: &str, troca: char) {
        while self.i < self.c.len() && !self.em(self.i, fim) {
            self.out.push(if self.c[self.i] == '\n' { '\n' } else { troca });
            self.i += 1;
        }
        self.i = (self.i + fim.chars().count()).min(self.c.len());
    }

    /// `(* … *)` e `{ … }` no Pascal, `/* … */` nas de chaves: viram espaço.
    fn comentario_bloco(&mut self) -> bool {
        let ch = self.c[self.i];
        let (fim, abre_len) = match self.ling {
            Ling::Pascal if self.em(self.i, "(*") => ("*)", 2),
            Ling::Pascal if ch == '{' => ("}", 1),
            Ling::Chaves if self.em(self.i, "/*") => ("*/", 2),
            _ => return false,
        };
        self.i += abre_len;
        self.ate(fim, ' ');
        true
    }

    /// Raw string do Rust (r"...", r#"..."#, e com prefixo de bytes ou de C:
    /// br"...", cr#"..."#): aspas de dentro não fecham.
    fn raw_string(&mut self) -> bool {
        let (c, i) = (&self.c, self.i);
        let pre = usize::from((c[i] == 'b' || c[i] == 'c') && c.get(i + 1) == Some(&'r'));
        let comeca = self.ling == Ling::Chaves
            && c[i + pre] == 'r'
            && (self.em(i + pre, "r\"") || self.em(i + pre, "r#"))
            && (i == 0 || !(c[i - 1].is_alphanumeric() || c[i - 1] == '_'));
        if !comeca {
            return false;
        }
        let hashes = c[i + pre + 1..].iter().take_while(|x| **x == '#').count();
        if c.get(i + pre + 1 + hashes) != Some(&'"') {
            return false;
        }
        let fim = format!("\"{}", "#".repeat(hashes));
        self.out.push('"');
        self.i += pre + 2 + hashes;
        while self.i < self.c.len() && !self.em(self.i, &fim) {
            self.out.push(if self.c[self.i] == '\n' { '\n' } else { 's' });
            self.i += 1;
        }
        self.out.push('"');
        self.i = (self.i + fim.chars().count()).min(self.c.len());
        true
    }

    /// `//` (ou `#` no Python) até o fim da linha: some, a quebra fica.
    fn comentario_linha(&mut self) -> bool {
        let abre = match self.ling {
            Ling::Pascal | Ling::Chaves => self.em(self.i, "//"),
            Ling::Python => self.c[self.i] == '#',
        };
        if !abre {
            return false;
        }
        while self.i < self.c.len() && self.c[self.i] != '\n' {
            self.i += 1;
        }
        true
    }

    /// A aspa em `i` abre uma string? Em Rust, 'a' é caractere mas 'a (tempo
    /// de vida) não fecha. No Rust só conta como caractere o formato de
    /// caractere ('x' ou '\…'): um `&'static str = "don't"` achava o apóstrofo
    /// do texto e engolia as rotinas seguintes. Nas outras linguagens de chaves,
    /// aspas simples são string quando fecham na mesma linha.
    fn abre_string(&self) -> bool {
        let ch = self.c[self.i];
        let aspas = match self.ling {
            Ling::Pascal => ch == '\'',
            Ling::Chaves | Ling::Python => ch == '"' || ch == '\'' || ch == '`',
        };
        let simples_nao_abre = ch == '\''
            && self.ling == Ling::Chaves
            && if self.rust { !eh_caractere_rust(&self.c, self.i) } else { !fecha_na_linha(&self.c, self.i) };
        aspas && !simples_nao_abre
    }

    /// O caractere em `i` encerra a string aberta com `ch`.
    fn fecha_string(&self, ch: char, tripla: bool) -> bool {
        let atual = self.c[self.i];
        if tripla {
            return self.em(self.i, &ch.to_string().repeat(3));
        }
        atual == ch || (atual == '\n' && ch != '`' && !(self.multilinha && ch == '"'))
    }

    /// String: as aspas ficam, o conteúdo vira `s` e as quebras ficam.
    fn string(&mut self) -> bool {
        if !self.abre_string() {
            return false;
        }
        let ch = self.c[self.i];
        let n = self.c.len();
        let tripla = self.ling == Ling::Python && self.em(self.i, &ch.to_string().repeat(3));
        let passo = if tripla { 3 } else { 1 };
        self.out.push(ch);
        self.i += passo;
        while self.i < n && !self.fecha_string(ch, tripla) {
            if self.c[self.i] == '\\' && self.ling != Ling::Pascal && self.i + 1 < n {
                // `\` no fim da linha continua a string na seguinte: a quebra
                // fica, senão as linhas de baixo sobem uma posição.
                self.out.push('s');
                if self.c[self.i + 1] == '\n' {
                    self.out.push('\n');
                }
                self.i += 2;
                continue;
            }
            self.out.push(if self.c[self.i] == '\n' { '\n' } else { 's' });
            self.i += 1;
        }
        if self.i < n && self.c[self.i] != '\n' {
            self.out.push(ch);
            self.i += passo;
        }
        true
    }
}

/// Literal de caractere do Rust começando em `c[i]` (`'x'`, `'\n'`, `'\u{41}'`).
fn eh_caractere_rust(c: &[char], i: usize) -> bool {
    match c.get(i + 1) {
        Some('\\') => fecha_na_linha(c, i),
        Some('\'') | Some('\n') | None => false,
        Some(_) => c.get(i + 2) == Some(&'\''),
    }
}

fn fecha_na_linha(c: &[char], i: usize) -> bool {
    let mut k = i + 1;
    let mut esc = false;
    while k < c.len() && c[k] != '\n' {
        if esc {
            esc = false;
        } else if c[k] == '\\' {
            esc = true;
        } else if c[k] == '\'' {
            return true;
        }
        k += 1;
    }
    false
}

/// Palavras (letras, dígitos e `_`) de uma linha, em minúsculas.
fn palavras(linha: &str) -> Vec<String> {
    linha
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

// ------------------------------------------------------------------ rotinas

fn rotinas(codigo: &str, ling: Ling) -> Vec<Rotina> {
    let linhas: Vec<&str> = codigo.lines().collect();
    let spans = match ling {
        Ling::Pascal => spans_pascal(&linhas),
        Ling::Chaves => spans_chaves(&linhas),
        Ling::Python => spans_python(&linhas),
    };
    spans
        .into_iter()
        .map(|(nome, ini, fim)| {
            let corpo = &linhas[ini..=fim.min(linhas.len().saturating_sub(1))];
            let n = corpo.iter().filter(|l| !l.trim().is_empty()).count();
            let complexidade = 1 + corpo.iter().map(|l| decisoes(l, ling)).sum::<usize>();
            let aninhamento = aninhamento(corpo, ling);
            let params = parametros(corpo);
            let ruim = ruim(n, complexidade, aninhamento, params);
            Rotina { nome, linha: ini + 1, linhas: n, complexidade, aninhamento, ruim }
        })
        .collect()
}

/// Rotina de Pascal: do cabeçalho até o próximo cabeçalho ou o fim da unit.
/// Só conta a parte `implementation` (na interface só há declarações).
fn spans_pascal(linhas: &[&str]) -> Vec<(String, usize, usize)> {
    let tem_impl = linhas.iter().any(|l| palavras(l).first().is_some_and(|w| w == "implementation"));
    let mut dentro = !tem_impl;
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    let mut aberta: Option<(String, usize)> = None;
    let mut ultima_com_codigo = 0;
    for (i, l) in linhas.iter().enumerate() {
        let w = palavras(l);
        let primeira = w.first().map(String::as_str).unwrap_or("");
        if primeira == "implementation" {
            dentro = true;
            continue;
        }
        if !dentro {
            continue;
        }
        let fim_unit = matches!(primeira, "initialization" | "finalization") || l.trim().eq_ignore_ascii_case("end.");
        let k = if primeira == "class" { 1 } else { 0 };
        let cab = matches!(w.get(k).map(String::as_str), Some("procedure" | "function" | "constructor" | "destructor" | "operator"));
        // `procedure of object` e tipos procedurais não são rotinas.
        let tipo_proc = l.contains('=') && !l.contains(":=");
        if (cab && !tipo_proc) || fim_unit {
            if let Some((nome, ini)) = aberta.take() {
                out.push((nome, ini, ultima_com_codigo.max(ini)));
            }
            if fim_unit {
                break;
            }
            // Declaração adiantada (`forward`) não tem corpo.
            if w.iter().any(|x| x == "forward" || x == "external") {
                continue;
            }
            let nome = w.get(k + 1..).map(|r| r.iter().take_while(|x| !x.is_empty()).take(2).cloned().collect::<Vec<_>>()).unwrap_or_default();
            // "TCliente.Salvar" vira ["tcliente","salvar"]: guarda a grafia original.
            let original = l.trim()[l.trim().find(char::is_whitespace).unwrap_or(0)..].trim();
            let original = original.strip_prefix("procedure").or_else(|| original.strip_prefix("function")).unwrap_or(original).trim();
            let fim_nome = original.find(['(', ';', ':']).unwrap_or(original.len());
            let nome_ok = original[..fim_nome].trim().to_string();
            aberta = Some((if nome_ok.is_empty() { nome.join(".") } else { nome_ok }, i));
        }
        if !l.trim().is_empty() {
            ultima_com_codigo = i;
        }
    }
    if let Some((nome, ini)) = aberta {
        out.push((nome, ini, ultima_com_codigo.max(ini)));
    }
    out
}

const CONTROLE: &[&str] = &[
    "if", "for", "while", "switch", "catch", "else", "do", "try", "return", "match", "loop", "unsafe", "finally", "synchronized",
    "foreach", "using", "lock", "with", "when", "case", "new", "throw", "await", "yield", "sizeof", "typeof", "select", "defer",
];

/// Nome de uma rotina num cabeçalho de linguagem de chaves, ou None.
fn nome_chaves(cab: &str) -> Option<String> {
    let w: Vec<&str> = cab.split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$')).filter(|x| !x.is_empty()).collect();
    // Palavras que anunciam a rotina: o nome vem logo depois.
    for chave in ["fn", "func", "function", "def", "fun"] {
        if let Some(k) = w.iter().position(|x| *x == chave) {
            // Go: func (r *T) Nome(...)
            if chave == "func" && cab.trim_start().starts_with("func (") {
                let depois = &cab[cab.find(')')? + 1..];
                return nome_chaves(&format!("func {depois}"));
            }
            return w.get(k + 1).map(|s| s.to_string()).filter(|s| !CONTROLE.contains(&s.as_str()));
        }
    }
    // Arrow: const nome = (...) => {   ou   nome: async (x) => {
    if cab.contains("=>") {
        let antes = cab.split("=>").next()?;
        let alvo = antes.split(['=', ':']).next()?;
        let nome = alvo.split_whitespace().last()?;
        let ok = nome.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$') && !CONTROLE.contains(&nome);
        return ok.then(|| nome.to_string());
    }
    // Método: identificador logo antes do primeiro "(".
    let p = cab.find('(')?;
    let antes = cab[..p].trim_end();
    let nome: String = antes.chars().rev().take_while(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == '$').collect::<String>().chars().rev().collect();
    let primeira = antes.split_whitespace().next().unwrap_or("");
    if nome.is_empty() || CONTROLE.contains(&nome.as_str()) || CONTROLE.contains(&primeira) || nome.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    // "x = foo(" e "return foo(" são chamadas, não declarações.
    if antes.ends_with('=') || antes.contains(" = ") && !cab.contains("=>") {
        return None;
    }
    Some(nome)
}

/// Rotinas em linguagem de chaves: cabeçalho com "(" e a "{" que abre o corpo
/// (na mesma linha ou na seguinte); o fim é a "}" que fecha essa chave.
fn spans_chaves(linhas: &[&str]) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < linhas.len() {
        let l = linhas[i].trim();
        let abre_aqui = l.ends_with('{');
        let abre_depois = !abre_aqui && l.ends_with(')') && linhas.get(i + 1).is_some_and(|x| x.trim() == "{");
        if (abre_aqui || abre_depois) && (l.contains('(') || l.contains("=>")) {
            if let Some(nome) = nome_chaves(l) {
                let ini_chave = if abre_aqui { i } else { i + 1 };
                let fim = fecha_chave(linhas, ini_chave);
                out.push((nome, i, fim));
                // Rotinas dentro de rotinas contam na de fora.
                i = fim + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Linha da "}" que fecha a última "{" da linha `ini`.
fn fecha_chave(linhas: &[&str], ini: usize) -> usize {
    let mut prof: i64 = 0;
    for (k, l) in linhas.iter().enumerate().skip(ini) {
        for ch in l.chars() {
            match ch {
                '{' => prof += 1,
                '}' => {
                    prof -= 1;
                    if prof <= 0 {
                        return k;
                    }
                }
                _ => {}
            }
        }
    }
    linhas.len().saturating_sub(1)
}

fn recuo(l: &str) -> usize {
    l.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

fn spans_python(linhas: &[&str]) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < linhas.len() {
        let t = linhas[i].trim_start();
        let def = t.strip_prefix("async def ").or_else(|| t.strip_prefix("def "));
        if let Some(resto) = def {
            let nome = resto.split(['(', ':']).next().unwrap_or("").trim().to_string();
            let base = recuo(linhas[i]);
            let mut fim = i;
            let mut k = i + 1;
            while k < linhas.len() {
                let x = linhas[k];
                if !x.trim().is_empty() {
                    if recuo(x) <= base {
                        break;
                    }
                    fim = k;
                }
                k += 1;
            }
            out.push((nome, i, fim));
            i = fim + 1;
            continue;
        }
        i += 1;
    }
    out
}

fn decisoes(linha: &str, ling: Ling) -> usize {
    let w = palavras(linha);
    let chaves: &[&str] = match ling {
        Ling::Pascal => &["if", "for", "while", "repeat", "case", "except", "and", "or"],
        Ling::Python => &["if", "elif", "for", "while", "except", "and", "or", "case"],
        Ling::Chaves => &["if", "for", "while", "case", "catch", "foreach"],
    };
    let mut n = w.iter().filter(|x| chaves.contains(&x.as_str())).count();
    if ling == Ling::Chaves {
        n += linha.matches("&&").count() + linha.matches("||").count();
    }
    n
}

fn aninhamento(corpo: &[&str], ling: Ling) -> usize {
    match ling {
        Ling::Chaves => {
            let (mut prof, mut max) = (0i64, 0i64);
            for l in corpo {
                for ch in l.chars() {
                    if ch == '{' {
                        prof += 1;
                        max = max.max(prof);
                    } else if ch == '}' {
                        prof -= 1;
                    }
                }
            }
            // A chave do próprio corpo não conta.
            (max - 1).max(0) as usize
        }
        Ling::Pascal => {
            let (mut prof, mut max) = (0i64, 0i64);
            for l in corpo {
                for w in palavras(l) {
                    match w.as_str() {
                        "begin" | "case" | "try" | "repeat" | "asm" => {
                            prof += 1;
                            max = max.max(prof);
                        }
                        "end" | "until" => prof -= 1,
                        _ => {}
                    }
                }
            }
            (max - 1).max(0) as usize
        }
        Ling::Python => {
            let base = corpo.first().map(|l| recuo(l)).unwrap_or(0);
            let max = corpo.iter().filter(|l| !l.trim().is_empty()).map(|l| recuo(l).saturating_sub(base)).max().unwrap_or(0);
            (max / 4).saturating_sub(1)
        }
    }
}

/// Parâmetros do cabeçalho (separados por vírgula ou ";" dentro do primeiro parêntese).
fn parametros(corpo: &[&str]) -> usize {
    let cab: String = corpo.iter().take(4).copied().collect::<Vec<_>>().join(" ");
    let Some(a) = cab.find('(') else { return 0 };
    let mut prof = 0;
    let mut n = 0;
    let mut algo = false;
    for ch in cab[a..].chars() {
        match ch {
            '(' | '<' | '[' => prof += 1,
            ')' | '>' | ']' => {
                prof -= 1;
                if prof == 0 {
                    break;
                }
            }
            ',' | ';' if prof == 1 => n += 1,
            c if prof == 1 && !c.is_whitespace() => algo = true,
            _ => {}
        }
    }
    if algo {
        n + 1
    } else {
        0
    }
}

/// 0 a 100. Tamanho acima de 30 linhas, mais de 8 decisões, mais de 3 níveis
/// e mais de 5 parâmetros puxam para cima; 50+ é grave.
pub fn ruim(linhas: usize, complexidade: usize, aninhamento: usize, params: usize) -> u32 {
    let tam = (linhas.saturating_sub(30) as f64 * 0.8).min(45.0);
    let cx = (complexidade.saturating_sub(8) as f64 * 4.0).min(40.0);
    let ni = (aninhamento.saturating_sub(3) as f64 * 10.0).min(30.0);
    let pa = (params.saturating_sub(5) as f64 * 5.0).min(15.0);
    (tam + cx + ni + pa).round().min(100.0) as u32
}

// ------------------------------------------------------------------ problemas

struct Problema {
    texto: String,
    peso: f64,
}

fn lista_linhas(v: &[usize]) -> String {
    let mostrar: Vec<String> = v.iter().take(6).map(|n| n.to_string()).collect();
    let resto = if v.len() > 6 { format!(" e mais {}", v.len() - 6) } else { String::new() };
    format!("{} {}{resto}", if v.len() == 1 { "linha" } else { "linhas" }, mostrar.join(", "))
}

fn problemas(texto: &str, codigo: &str, ling: Ling, rotinas: &[Rotina]) -> Vec<Problema> {
    let orig: Vec<&str> = texto.lines().collect();
    let limpo: Vec<&str> = codigo.lines().collect();
    let mut out = Vec::new();
    out.extend(sql_montado(&orig));
    out.extend(erros_engolidos(&orig, &limpo, ling));
    out.extend(segredos(&orig));
    out.extend(marcas_todo(&orig));
    let n = orig.iter().filter(|l| !l.trim().is_empty()).count();
    if n > 800 {
        out.push(Problema { texto: format!("Arquivo grande: {n} linhas"), peso: 10.0 });
    }
    out.extend(rotinas_destacadas(rotinas));
    out
}

/// SQL montado com texto: palavra de SQL dentro de string e concatenação
/// ou interpolação na mesma linha. Abre a porta para injeção.
fn sql_montado(orig: &[&str]) -> Option<Problema> {
    let mut sql = Vec::new();
    for (i, l) in orig.iter().enumerate() {
        let u = l.to_ascii_uppercase();
        let tem_sql = (u.contains("SELECT ") && u.contains(" FROM "))
            || u.contains("INSERT INTO")
            || (u.contains("UPDATE ") && u.contains(" SET "))
            || u.contains("DELETE FROM")
            || u.contains(" WHERE ");
        if !tem_sql {
            continue;
        }
        let junta = concatena_texto(l) || l.contains("${") || l.contains("f\"") || l.contains("f'") || l.to_ascii_lowercase().contains("format(");
        // Parâmetro (`:id`, `?`, `@p`, `$1`) na mesma linha costuma ser o jeito certo.
        if junta && !parametrizado(l) {
            sql.push(i + 1);
        }
    }
    (!sql.is_empty()).then(|| Problema { texto: format!("SQL montado com texto ({})", lista_linhas(&sql)), peso: (sql.len() as f64 * 20.0).min(40.0) })
}

/// Linha onde o tratamento de erro aberto em `i` fecha, quando ele é vazio.
fn fim_do_tratamento_vazio(limpo: &[&str], i: usize, ling: Ling) -> Option<usize> {
    let prox = |i: usize| limpo.iter().enumerate().skip(i + 1).find(|(_, l)| !l.trim().is_empty()).map(|(k, l)| (k, l.trim().to_ascii_lowercase()));
    let t = limpo[i].trim().to_ascii_lowercase();
    match ling {
        Ling::Python if t.starts_with("except") => {
            if t.ends_with(": pass") { Some(i) } else { prox(i).filter(|(_, n)| n == "pass").map(|(k, _)| k) }
        }
        Ling::Pascal if t == "except" || t.ends_with(" except") => prox(i).filter(|(_, n)| n.starts_with("end")).map(|(k, _)| k),
        Ling::Chaves => {
            let compacto: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            if !compacto.contains("catch") {
                None
            } else if compacto.ends_with("{}") {
                Some(i)
            } else if compacto.ends_with('{') {
                prox(i).filter(|(_, n)| n.starts_with('}')).map(|(k, _)| k)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Erro engolido: tratamento vazio.
fn erros_engolidos(orig: &[&str], limpo: &[&str], ling: Ling) -> Option<Problema> {
    let mut engolido = Vec::new();
    for i in 0..limpo.len() {
        // Vazio com um comentário dizendo por quê ("sem armazenamento: vale só
        // nesta abertura") é decisão, não erro engolido. Os comentários somem
        // na limpeza, então a conferência é no texto original.
        if let Some(fim) = fim_do_tratamento_vazio(limpo, i, ling) {
            if !orig.get(i..=fim).is_some_and(|ls| ls.iter().any(|l| tem_comentario(l, ling))) {
                engolido.push(i + 1);
            }
        }
    }
    (!engolido.is_empty()).then(|| Problema {
        texto: format!("Erro engolido: tratamento vazio ({})", lista_linhas(&engolido)),
        peso: (engolido.len() as f64 * 10.0).min(30.0),
    })
}

/// Senha ou chave escrita no código (o valor não sai daqui): variável com
/// nome de segredo recebendo direto um texto sem espaço (mensagem de tela tem espaço).
fn segredos(orig: &[&str]) -> Option<Problema> {
    let segredo: Vec<usize> = orig.iter().enumerate().filter(|(_, l)| atribui_segredo(l)).map(|(i, _)| i + 1).collect();
    (!segredo.is_empty()).then(|| Problema {
        texto: format!("Senha ou chave escrita no código ({})", lista_linhas(&segredo)),
        peso: (segredo.len() as f64 * 25.0).min(40.0),
    })
}

/// Só marca em comentário (a regra do auto-work): `TODO.md` e "TODO/FIXME"
/// em texto não são pendência.
fn marcas_todo(orig: &[&str]) -> Option<Problema> {
    let todo = orig.iter().filter(|l| crate::autowork::find_marker(l).is_some()).count();
    (todo > 0).then(|| Problema { texto: format!("{todo} {} TODO/FIXME", if todo == 1 { "marca" } else { "marcas" }), peso: (todo as f64 * 2.0).min(6.0) })
}

/// Rotinas longas e com muitas decisões, só para leitura (peso 0).
fn rotinas_destacadas(rotinas: &[Rotina]) -> Vec<Problema> {
    let mut out = Vec::new();
    let longas: Vec<&Rotina> = rotinas.iter().filter(|r| r.linhas > 80).collect();
    if !longas.is_empty() {
        let nomes: Vec<String> = longas.iter().take(3).map(|r| format!("{} ({})", r.nome, r.linhas)).collect();
        out.push(Problema { texto: format!("Rotinas com mais de 80 linhas: {}", nomes.join(", ")), peso: 0.0 });
    }
    let complexas: Vec<&Rotina> = rotinas.iter().filter(|r| r.complexidade > 15).collect();
    if !complexas.is_empty() {
        let nomes: Vec<String> = complexas.iter().take(3).map(|r| format!("{} ({} decisões)", r.nome, r.complexidade - 1)).collect();
        out.push(Problema { texto: format!("Rotinas com muitas decisões: {}", nomes.join(", ")), peso: 0.0 });
    }
    out
}

/// Texto colado com `+` ou `||` ao lado de uma aspa: `'... ' + Nome`, `"..." || x`.
/// O `||` solto entre expressões é o "ou" lógico e não conta.
fn concatena_texto(l: &str) -> bool {
    let c: Vec<char> = l.chars().filter(|x| !x.is_whitespace()).collect();
    c.windows(2).any(|w| matches!(w, ['\'' | '"', '+'] | ['+', '\'' | '"']))
        || c.windows(3).any(|w| matches!(w, ['\'' | '"', '|', '|'] | ['|', '|', '\'' | '"']))
}

/// A linha usa parâmetro de consulta (`:id`, `?`, `@p`, `$1`): o jeito certo.
/// O `:=` do Pascal não conta.
fn parametrizado(l: &str) -> bool {
    let c: Vec<char> = l.chars().collect();
    let dois_pontos = c.windows(2).enumerate().any(|(i, w)| {
        w[0] == ':' && w[1].is_alphabetic() && (i == 0 || matches!(c[i - 1], ' ' | '=' | '(' | ',' | '\''))
    });
    dois_pontos || l.contains(" ?") || l.contains("(?") || l.contains("=?") || l.contains(" @") || l.contains("$1")
}

const NOMES_SEGREDO: &[&str] = &["senha", "password", "passwd", "pwd", "secret", "segredo", "apikey", "api_key", "key", "token", "chave"];
/// Nomes que são sempre de senha, onde quer que apareçam no identificador (`secret_key`).
const NOMES_SENHA: &[&str] = &["senha", "password", "passwd", "pwd", "secret", "segredo"];

/// `nome = "valor"`, `nome := 'valor'` ou `nome: "valor"`, com o nome terminando
/// numa palavra de segredo (`smtpSenha`, `API_KEY`, `accessToken`) e o valor
/// sem espaço e com 4 caracteres ou mais.
fn atribui_segredo(l: &str) -> bool {
    let c: Vec<char> = l.chars().collect();
    for (k, &ch) in c.iter().enumerate() {
        if !matches!(ch, '=' | ':') {
            continue;
        }
        // Comparação (==, !=, <=, >=) e => não são atribuição.
        let prev = if k > 0 { c[k - 1] } else { ' ' };
        let next = c.get(k + 1).copied().unwrap_or(' ');
        if matches!(prev, '=' | '!' | '<' | '>') || (ch == '=' && matches!(next, '=' | '>')) || (ch == ':' && next == ':') {
            continue;
        }
        let depois = if ch == ':' && next == '=' { k + 2 } else { k + 1 };
        let ident: String = c[..k].iter().rev().skip_while(|x| x.is_whitespace()).take_while(|x| x.is_alphanumeric() || **x == '_' || **x == '"' || **x == '\'').collect::<String>().chars().rev().collect();
        let ident = ident.trim_matches(|x| x == '"' || x == '\'').to_ascii_lowercase();
        if !NOMES_SEGREDO.iter().any(|n| ident.ends_with(n)) {
            continue;
        }
        let resto: String = c[depois..].iter().collect();
        let mut resto = resto.trim_start();
        // `API_KEY: &str = "…"`: o que vem depois do `:` é o tipo; o valor está depois do `=`.
        if ch == ':' && next != '=' && !resto.starts_with(['"', '\'', '`']) {
            let Some(eq) = resto.char_indices().find(|&(k, x)| {
                x == '=' && !matches!(resto[k + 1..].chars().next(), Some('=' | '>')) && !matches!(resto[..k].chars().last(), Some('=' | '!' | '<' | '>'))
            }) else {
                continue;
            };
            resto = resto[eq.0 + 1..].trim_start();
        }
        let Some(q) = resto.chars().next().filter(|q| matches!(q, '"' | '\'' | '`')) else { continue };
        let valor: String = resto[1..].chars().take_while(|x| *x != q).collect();
        if valor.chars().count() >= 4 && !valor.contains(char::is_whitespace) && !valor.contains("${") && parece_segredo(&ident, &valor) {
            return true;
        }
    }
    false
}

/// Nome de "chave" ou "token" também é nome de chave de armazenamento
/// (`CHAVE = "argus.cenario"`) e de campo (`token: "comment"`). Para esses, o
/// valor precisa ter cara de segredo: misturar letras e números, ou ser longo.
/// Senha (`senha`, `password`, `secret`…) vale sempre: `masterkey` é senha.
fn parece_segredo(ident: &str, valor: &str) -> bool {
    if NOMES_SENHA.iter().any(|n| ident.contains(n)) {
        return true;
    }
    let nome_de_chave = valor.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-' | ':' | '/'))
        && valor.chars().any(|c| matches!(c, '.' | ':' | '/'));
    if nome_de_chave {
        return false;
    }
    let letras = valor.chars().any(|c| c.is_alphabetic());
    let digitos = valor.chars().any(|c| c.is_ascii_digit());
    (letras && digitos) || valor.chars().count() >= 20
}

/// A linha tem comentário da linguagem (no texto original).
fn tem_comentario(l: &str, ling: Ling) -> bool {
    match ling {
        Ling::Chaves => l.contains("//") || l.contains("/*"),
        Ling::Python => l.contains('#'),
        Ling::Pascal => l.contains("//") || l.contains('{') || l.contains("(*"),
    }
}


/// 100 menos o peso das rotinas ruins (média pelo tamanho) e dos problemas.
fn nota(rotinas: &[Rotina], problemas: &[Problema]) -> u32 {
    let total: usize = rotinas.iter().map(|r| r.linhas.max(1)).sum();
    let media = if total == 0 { 0.0 } else { rotinas.iter().map(|r| r.ruim as f64 * r.linhas.max(1) as f64).sum::<f64>() / total as f64 };
    let pior = rotinas.iter().map(|r| r.ruim).max().unwrap_or(0) as f64;
    let peso: f64 = problemas.iter().map(|p| p.peso).sum();
    (100.0 - media * 0.5 - pior * 0.2 - peso).clamp(0.0, 100.0).round() as u32
}

// ------------------------------------------------------------------ dependências

/// Radicais (minúsculos) que o arquivo importa.
fn importa(codigo: &str, ling: Ling) -> Vec<String> {
    match ling {
        Ling::Pascal => importa_pascal(codigo),
        Ling::Chaves | Ling::Python => codigo.lines().flat_map(|l| importa_linha(l.trim())).collect(),
    }
}

/// `uses A, B in 'x.pas', C;` (pode ocupar várias linhas).
fn importa_pascal(codigo: &str) -> Vec<String> {
    let mut out = Vec::new();
    let low = codigo.to_ascii_lowercase();
    let mut resto = low.as_str();
    while let Some(p) = resto.find("uses") {
        let antes_ok = p == 0 || !resto.as_bytes()[p - 1].is_ascii_alphanumeric();
        let depois = &resto[p + 4..];
        let depois_ok = depois.starts_with(|c: char| c.is_whitespace());
        if !(antes_ok && depois_ok) {
            resto = depois;
            continue;
        }
        let fim = depois.find(';').unwrap_or(depois.len());
        for item in depois[..fim].split(',') {
            if let Some(nome) = item.split_whitespace().next() {
                out.push(nome.rsplit('.').next().unwrap_or(nome).to_string());
            }
        }
        resto = &depois[fim..];
    }
    out
}

/// Módulos importados numa linha de Rust (`use crate::`, `mod`) ou Python
/// (`from .x import`, `import a, b`). Os caminhos do JS/TS vêm de `importa_js`,
/// que lê o texto original (a limpeza troca o conteúdo das strings).
fn importa_linha(t: &str) -> Vec<String> {
    if let Some(r) = t.strip_prefix("use crate::").or_else(|| t.strip_prefix("use super::")) {
        return r.split([':', ';', '{', ' ']).next().map(|m| vec![m.to_ascii_lowercase()]).unwrap_or_default();
    }
    if let Some(r) = t.strip_prefix("mod ") {
        return vec![r.trim_end_matches(';').trim().to_ascii_lowercase()];
    }
    if let Some(r) = t.strip_prefix("from ") {
        // Python: from .x.y import z
        return r
            .split_whitespace()
            .next()
            .and_then(|m| m.trim_start_matches('.').rsplit('.').next())
            .map(|ult| vec![ult.to_ascii_lowercase()])
            .unwrap_or_default();
    }
    if let Some(r) = t.strip_prefix("import ") {
        if !r.contains(" from ") && !r.starts_with('{') {
            return r
                .split(',')
                .filter_map(|m| m.split_whitespace().next().and_then(|x| x.rsplit('.').next()))
                .map(|ult| ult.to_ascii_lowercase())
                .collect();
        }
    }
    Vec::new()
}

/// Caminhos de módulos em `import ... from "x"` e `require("x")` (lidos do texto
/// original, porque a limpeza troca o conteúdo das strings).
fn importa_js(texto: &str) -> Vec<String> {
    let mut out = Vec::new();
    for l in texto.lines() {
        let t = l.trim();
        if !(t.starts_with("import ") || t.starts_with("export ") || t.contains("require(") || t.contains("import(")) {
            continue;
        }
        for q in ['"', '\''] {
            let partes: Vec<&str> = t.split(q).collect();
            if partes.len() >= 3 {
                let alvo = partes[partes.len() - 2];
                if alvo.starts_with('.') || alvo.starts_with('@') || alvo.starts_with('/') {
                    let ult = alvo.rsplit('/').next().unwrap_or(alvo);
                    let ult = ult.split('.').next().unwrap_or(ult);
                    if !ult.is_empty() {
                        out.push(ult.to_ascii_lowercase());
                    }
                }
                break;
            }
        }
    }
    out
}

/// Agrupa por pasta: (pasta, quantidade, nota média). Usado em testes e na tela.
pub fn por_pasta(m: &Mapa) -> BTreeMap<String, (usize, u32)> {
    let mut acc: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for u in &m.units {
        let e = acc.entry(u.pasta.clone()).or_default();
        e.0 += 1;
        e.1 += u.nota as u64;
    }
    acc.into_iter().map(|(k, (n, s))| (k, (n, (s / n.max(1) as u64) as u32))).collect()
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Pasta temporária que some quando o guarda sai de escopo.
    fn pasta(nome: &str) -> tempfile::TempDir {
        tempfile::Builder::new().prefix(&format!("argus-qualidade-{nome}-")).tempdir().unwrap()
    }

    const PASCAL: &str = r#"unit uCliente;

interface

uses SysUtils, uConexao;

procedure Salvar(const Nome: string);

implementation

uses uLog;

procedure Salvar(const Nome: string);
var
  Sql: string;
begin
  Sql := 'SELECT * FROM cliente WHERE nome = ''' + Nome + '''';
  try
    Executar(Sql);
  except
  end;
end;

function Soma(A, B: Integer): Integer;
begin
  Result := A + B;
end;

end.
"#;

    #[test]
    fn pascal_rotinas_problemas_e_dependencias() {
        let g = pasta("pascal");
        let d = g.path();
        std::fs::create_dir_all(d.join("src/cadastros")).unwrap();
        std::fs::create_dir_all(d.join("src/comum")).unwrap();
        std::fs::write(d.join("src/cadastros/uCliente.pas"), PASCAL).unwrap();
        std::fs::write(d.join("src/comum/uConexao.pas"), "unit uConexao;\ninterface\nimplementation\nend.\n").unwrap();
        let m = varrer(&d);
        assert_eq!(m.resumo.arquivos, 2);
        let u = m.units.iter().find(|u| u.nome == "uCliente.pas").unwrap();
        assert_eq!(u.pasta, "src/cadastros");
        let nomes: Vec<&str> = u.rotinas.iter().map(|r| r.nome.as_str()).collect();
        assert_eq!(nomes, ["Salvar", "Soma"]);
        assert!(u.problemas.iter().any(|p| p.starts_with("SQL montado com texto (linha 17)")), "{:?}", u.problemas);
        assert!(u.problemas.iter().any(|p| p.starts_with("Erro engolido")), "{:?}", u.problemas);
        assert_eq!(u.usa, ["uConexao.pas"]);
        assert!(u.nota < 80);
        // Mesma pasta, mesmo resultado.
        assert_eq!(varrer(&d), m);
    }

    #[test]
    fn chaves_e_python() {
        let g = pasta("chaves");
        let d = g.path();
        let ts = "import { x } from \"./util\";\nexport function grande(a: number, b: number) {\n  if (a && b) {\n    return 1;\n  }\n  try { x(); } catch (e) {}\n  return 0;\n}\nconst seta = (v: number) => {\n  return v * 2;\n};\nclass C {\n  metodo(x) {\n    for (const i of x) { if (i) { console.log(i); } }\n  }\n}\n";
        std::fs::write(d.join("app.ts"), ts).unwrap();
        std::fs::write(d.join("util.ts"), "export function x() {\n  return 1;\n}\n").unwrap();
        std::fs::write(d.join("conf.py"), "SENHA = \"segredo123\"\n\ndef ler(caminho):\n    try:\n        return open(caminho).read()\n    except Exception:\n        pass\n").unwrap();
        let m = varrer(&d);
        let app = m.units.iter().find(|u| u.nome == "app.ts").unwrap();
        let nomes: Vec<&str> = app.rotinas.iter().map(|r| r.nome.as_str()).collect();
        assert_eq!(nomes, ["grande", "seta", "metodo"]);
        assert_eq!(app.rotinas[0].complexidade, 4, "if + && + catch + 1");
        assert!(app.problemas.iter().any(|p| p.starts_with("Erro engolido")), "{:?}", app.problemas);
        assert_eq!(app.usa, ["util.ts"]);
        let py = m.units.iter().find(|u| u.nome == "conf.py").unwrap();
        assert_eq!(py.rotinas.len(), 1);
        assert!(py.problemas.iter().any(|p| p == "Senha ou chave escrita no código (linha 1)"), "{:?}", py.problemas);
        // O valor da senha nunca sai.
        assert!(!serde_json::to_string(&m).unwrap().contains("segredo123"));
        assert!(por_pasta(&m).contains_key("."));
    }

    #[test]
    fn string_do_rust_que_atravessa_linhas_nao_engole_a_rotina() {
        let rs = "fn a(x: &str) -> String {\n    if x.is_empty() { x.to_string() } else { format!(\"{x}\n\n{x}\") }\n}\n\nfn b() {\n    let _ = 1;\n}\n";
        let achadas = rotinas(&limpar_com(rs, Ling::Chaves, true, true), Ling::Chaves);
        let tam: Vec<(String, usize)> = achadas.iter().map(|r| (r.nome.clone(), r.linhas)).collect();
        // `linhas` não conta a linha em branco de dentro da string.
        assert_eq!(tam, vec![("a".to_string(), 4), ("b".to_string(), 3)]);
        // Em JS a quebra encerra a string: o arquivo não é engolido.
        let js = "function a() {\n  const s = \"aberta\n  return 1;\n}\n";
        assert_eq!(rotinas(&limpar(js, Ling::Chaves), Ling::Chaves).len(), 1);
    }

    /// Achados da validação de 10/12/2026 (arquivo de teste).
    #[test]
    fn importa_rust_e_python() {
        let rs = "use crate::agents::x;\nuse super::util;\nmod caracterizacao;\nuse std::fs;\n";
        assert_eq!(importa(rs, Ling::Chaves), ["agents", "util", "caracterizacao"]);
        let py = "from .pacote.modulo import f\nimport os, sys.path\nimport { x } from y\n";
        assert_eq!(importa(py, Ling::Python), ["modulo", "os", "path"]);
    }

    #[test]
    fn achados_da_validacao_do_mapa() {
        // Tipo depois do `:` e nomes terminados em `key`.
        assert!(atribui_segredo(r#"const API_KEY: &str = "sk9a8f7d6s5a4";"#));
        assert!(atribui_segredo(r#"secret_key = "Ab12cd34""#));
        assert!(!atribui_segredo(r#"let sort_key: &str = "nome";"#));
        assert!(!atribui_segredo(r#"const STORAGE_KEY: &str = "argus.layout";"#));
        // Tempo de vida com apóstrofo no texto não engole as rotinas seguintes.
        let rs = "fn a() {\n    let s: &'static str = \"don't\";\n}\nfn b() {\n    x();\n}\nfn c(ch: char) -> bool {\n    ch == '\\'' || ch == 'x'\n}\n";
        let achadas = rotinas(&limpar_com(rs, Ling::Chaves, true, true), Ling::Chaves);
        assert_eq!(achadas.iter().map(|r| r.nome.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        // `\` no fim da linha dentro de string mantém a numeração das linhas.
        let rs = "fn a() {\n    let s = \"um \\\n  dois\";\n}\nfn b() {\n}\n";
        let limpo = limpar_com(rs, Ling::Chaves, true, true);
        assert_eq!(limpo.lines().count(), rs.lines().count());
        let b = rotinas(&limpo, Ling::Chaves).into_iter().find(|r| r.nome == "b").unwrap();
        assert_eq!(b.linha, 5);
        // br#"…"# e cr"…" são raw strings: a aspa de dentro não fecha.
        let rs = "fn a() {\n    let x = br#\"a\"b {\"#;\n    let y = cr\"c{\";\n}\nfn b() {\n}\n";
        let achadas = rotinas(&limpar_com(rs, Ling::Chaves, true, true), Ling::Chaves);
        assert_eq!(achadas.iter().map(|r| r.nome.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn falsos_alarmes_do_mapa_do_argus() {
        let g = pasta("falsos");
        let d = g.path();
        let ts = "export function salvar(v: string) {\n  try {\n    localStorage.setItem(\"k\", v);\n  } catch {\n    // sem armazenamento: vale só nesta abertura\n  }\n  try { x(); } catch {}\n}\nconst CHAVE = \"argus.melhorias.rascunho\";\nconst tema = { token: \"comment\" };\nconst apiKey = \"sk4f9a8b7c6d\";\n/** Lê PENDENCIAS.md ou TODO.md. */\n// TODO: tratar\n";
        std::fs::write(d.join("a.ts"), ts).unwrap();
        let u = varrer(d).units.remove(0);
        // Só o catch vazio sem comentário, a chave com cara de segredo e o TODO de comentário.
        assert!(u.problemas.iter().any(|p| p == "Erro engolido: tratamento vazio (linha 7)"), "{:?}", u.problemas);
        assert!(u.problemas.iter().any(|p| p == "Senha ou chave escrita no código (linha 11)"), "{:?}", u.problemas);
        assert!(u.problemas.iter().any(|p| p == "1 marca TODO/FIXME"), "{:?}", u.problemas);
        // Senha de verdade continua valendo, mesmo só com letras.
        assert!(atribui_segredo("Senha := 'masterkey';"));
    }

    #[test]
    fn testes_do_rust_ficam_fora_do_mapa() {
        let g = pasta("testes-rs");
        let d = g.path();
        let rs = "pub fn soma(a: i32) -> i32 {\n    a + 1\n}\n\n#[cfg(test)]\nmod tests {\n    const SENHA: &str = \"segredo123\";\n    #[test]\n    fn soma_funciona() {\n        assert_eq!(super::soma(1), 2);\n    }\n}\n";
        std::fs::write(d.join("lib.rs"), rs).unwrap();
        let m = varrer(d);
        let u = &m.units[0];
        assert_eq!(u.rotinas.iter().map(|r| r.nome.as_str()).collect::<Vec<_>>(), vec!["soma"]);
        assert_eq!(u.linhas, 3);
        assert!(u.problemas.is_empty(), "{:?}", u.problemas);
    }

    #[test]
    fn pula_dependencias_e_rotina_grande_pesa() {
        let g = pasta("pula");
        let d = g.path();
        std::fs::create_dir_all(d.join("node_modules/x")).unwrap();
        std::fs::write(d.join("node_modules/x/i.js"), "function a() {\n}\n").unwrap();
        assert_eq!(varrer(&d).resumo.arquivos, 0);
        assert_eq!(ruim(10, 3, 1, 2), 0);
        assert!(ruim(120, 20, 6, 8) >= 50);
    }

    /// Conferência manual: `ARGUS_QUALIDADE_DIR=<pasta> cargo test -p argus-core qualidade::testes::pasta_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn pasta_real() {
        let Some(d) = std::env::var_os("ARGUS_QUALIDADE_DIR") else { return };
        let t = std::time::Instant::now();
        let m = varrer(Path::new(&d));
        println!("{:?} em {:?}", m.resumo, t.elapsed());
        // Com ARGUS_QUALIDADE_JSON, grava o mapa (é o que o visualizador lê).
        if let Some(saida) = std::env::var_os("ARGUS_QUALIDADE_JSON") {
            std::fs::write(saida, serde_json::to_string(&m).unwrap()).unwrap();
        }
        let mut piores: Vec<&Unidade> = m.units.iter().collect();
        piores.sort_by_key(|u| u.nota);
        for u in piores.iter().take(12) {
            let pior = u.rotinas.iter().max_by_key(|r| r.ruim);
            println!("{:>3} {} | {:?} | pior rotina: {:?}", u.nota, u.caminho, u.problemas, pior.map(|r| (&r.nome, r.linhas, r.complexidade, r.ruim)));
        }
    }

}
