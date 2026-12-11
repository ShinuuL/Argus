//! Caracterização: testes que congelam o comportamento atual do código, e a
//! conferência que o próprio Argus faz no fim do turno.
//!
//! Duas metades:
//! - a skill `caracterizar` (`assets/skills/caracterizar/`), instalada nas
//!   pastas de skills das CLIs como a `estilos-ui`. É ela que ensina o agente a
//!   montar os testes, congelar `testes/esperado.txt` e registrar o projeto em
//!   `.argus/caracterizacao.json`;
//! - a conferência nativa (`conferir`): roda o comando registrado, compara o
//!   esperado com o atual linha a linha e diz se o esperado mudou no turno.
//!   Determinística, sem IA.
//!
//! O comando vem de um arquivo do projeto. Para um repositório clonado não
//! rodar comando sozinho, a conferência só liga depois que o usuário aprova
//! aquele comando naquele projeto (`aprovar`); mudou o comando, pede de novo.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const NOME: &str = "caracterizar";
pub const SKILL: &str = include_str!("../assets/skills/caracterizar/SKILL.md");
const MARCA: &str = "<!-- argus-caracterizar";

/// Arquivo de registro, relativo à raiz do projeto.
pub const CONFIG: &str = ".argus/caracterizacao.json";
/// Teto padrão e máximo do comando.
const TEMPO_PADRAO_S: u64 = 120;
const TEMPO_MAX_S: u64 = 600;
/// Linhas de diferença levadas ao chat (cada lado).
const DIF_MAX: usize = 30;

// ---------------------------------------------------------------------------
// Skill

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instalacao {
    Instalada,
    Atualizada,
    EmDia,
    /// Existe uma `caracterizar` sem a marca do Argus: é do usuário, não mexe.
    DoUsuario,
}

/// Instala ou atualiza a skill em `<skills>/caracterizar/SKILL.md`.
pub fn instalar_em(skills: &Path) -> std::io::Result<Instalacao> {
    let dir = skills.join(NOME);
    let skill = dir.join("SKILL.md");
    let estado = match std::fs::read_to_string(&skill).ok().as_deref() {
        None => Instalacao::Instalada,
        Some(t) if !t.contains(MARCA) => return Ok(Instalacao::DoUsuario),
        Some(t) if t == SKILL => return Ok(Instalacao::EmDia),
        Some(_) => Instalacao::Atualizada,
    };
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&skill, SKILL)?;
    Ok(estado)
}

/// Instala nas pastas de skills que já existem (`~/.claude`, `~/.agents`).
pub fn instalar() -> Vec<(PathBuf, Result<Instalacao, String>)> {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) else {
        return Vec::new();
    };
    [".claude", ".agents"]
        .iter()
        .map(|d| home.join(d))
        .filter(|d| d.is_dir())
        .map(|d| {
            let s = d.join("skills");
            let r = instalar_em(&s).map_err(|e| e.to_string());
            (s, r)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Registro do projeto

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Comando {
    Um(String),
    PorSistema {
        #[serde(default)]
        windows: Option<String>,
        #[serde(default)]
        unix: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Config {
    pub comando: Comando,
    pub esperado: String,
    #[serde(default)]
    pub atual: Option<String>,
    #[serde(default)]
    pub tempo_s: Option<u64>,
}

impl Config {
    /// Comando deste sistema, se houver.
    pub fn comando(&self) -> Option<&str> {
        let c = match &self.comando {
            Comando::Um(c) => Some(c),
            Comando::PorSistema { windows, unix } => {
                if cfg!(windows) {
                    windows.as_ref()
                } else {
                    unix.as_ref()
                }
            }
        };
        c.map(|s| s.trim()).filter(|s| !s.is_empty())
    }

    fn tempo(&self) -> Duration {
        Duration::from_secs(self.tempo_s.unwrap_or(TEMPO_PADRAO_S).clamp(1, TEMPO_MAX_S))
    }

    /// Impressão digital do que roda e do que se compara: muda, pede aprovação
    /// de novo. Entra também o conteúdo dos arquivos do projeto citados no
    /// comando (`sh testes/rodar.sh`): trocar o script é trocar o que roda.
    pub fn digital(&self, raiz: &Path) -> String {
        let mut h = Sha256::new();
        let comando = self.comando().unwrap_or_default();
        for p in [comando, &self.esperado, self.atual.as_deref().unwrap_or_default()] {
            h.update(p.as_bytes());
            h.update([0]);
        }
        for arq in scripts_do_comando(raiz, comando) {
            h.update(arq.as_bytes());
            h.update([0]);
            if let Some(bytes) = seguro(raiz, &arq).and_then(|p| std::fs::read(p).ok()) {
                h.update(Sha256::digest(&bytes));
            }
        }
        format!("{:x}", h.finalize())
    }
}

/// Palavras do comando que são arquivos do projeto (o script que ele chama).
fn scripts_do_comando(raiz: &Path, comando: &str) -> Vec<String> {
    let mut v: Vec<String> = comando
        .split_whitespace()
        .map(|w| w.trim_matches(|c| c == '"' || c == '\'' || c == ';'))
        .filter(|w| !w.is_empty() && !w.starts_with('-'))
        .filter(|w| seguro(raiz, w).is_some_and(|p| p.is_file()))
        .map(str::to_string)
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Caminho relativo que fica dentro da raiz (nada de absoluto nem `..`).
fn dentro(raiz: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel.trim());
    let ok = !rel.trim().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    ok.then(|| raiz.join(p))
}

/// Como `dentro`, e o caminho **real** também fica no projeto: link simbólico
/// (no arquivo ou numa pasta do caminho) que leva para fora é recusado. Sem
/// isso, o conteúdo de um arquivo de fora ia no recado ao agente e no chat, e
/// apagar o `atual` podia apagar fora do projeto. O arquivo pode não existir
/// (o `atual` é apagado antes de rodar); a pasta dele precisa existir.
fn seguro(raiz: &Path, rel: &str) -> Option<PathBuf> {
    let p = dentro(raiz, rel)?;
    let raiz_real = raiz.canonicalize().ok()?;
    let pasta_real = p.parent()?.canonicalize().ok()?;
    if !pasta_real.starts_with(&raiz_real) {
        return None;
    }
    if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
        // Link para dentro do projeto vale; quebrado ou para fora, não.
        if !p.canonicalize().ok()?.starts_with(&raiz_real) {
            return None;
        }
    }
    Some(p)
}

/// `Ok(None)`: o projeto não tem caracterização registrada.
pub fn ler_config(raiz: &Path) -> Result<Option<Config>, String> {
    let f = raiz.join(CONFIG);
    let Ok(texto) = std::fs::read_to_string(&f) else { return Ok(None) };
    let c: Config = serde_json::from_str(&texto).map_err(|e| format!("{CONFIG} inválido: {e}"))?;
    if dentro(raiz, &c.esperado).is_none() || c.atual.as_deref().is_some_and(|a| dentro(raiz, a).is_none()) {
        return Err(format!("{CONFIG}: `esperado` e `atual` precisam ser caminhos dentro do projeto."));
    }
    Ok(Some(c))
}

/// Assinatura do esperado agora (para saber se ele mudou durante o turno).
pub fn marca_do_esperado(raiz: &Path) -> Option<String> {
    let c = ler_config(raiz).ok()??;
    let bytes = std::fs::read(seguro(raiz, &c.esperado)?).ok()?;
    Some(format!("{:x}", Sha256::digest(&bytes)))
}

// ---------------------------------------------------------------------------
// Aprovação por projeto

fn arquivo_aprovacoes() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("caracterizacao-aprovadas.json"))
}

fn ler_aprovacoes(f: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn chave(raiz: &Path) -> String {
    raiz.to_string_lossy().into_owned()
}

pub fn aprovado_em(f: &Path, projeto: &Path, raiz: &Path, c: &Config) -> bool {
    ler_aprovacoes(f).get(&chave(projeto)).is_some_and(|d| *d == c.digital(raiz))
}

/// Aprova, para o `projeto`, o comando registrado em `raiz` (a pasta onde o
/// agente trabalha: o próprio projeto, ou o worktree dele no Isolado).
/// `digital` é a que o cartão mostrou: se o registro mudou depois (agente,
/// `git pull`), recusa, para o clique não aprovar um comando que o usuário não
/// viu. Vazia também recusa (cartão gravado antes de existir a digital).
pub fn aprovar_em(f: &Path, projeto: &Path, raiz: &Path, digital: &str) -> Result<(), String> {
    let c = ler_config(raiz)?.ok_or_else(|| format!("O projeto não tem {CONFIG}."))?;
    if c.comando().is_none() {
        return Err("O registro não tem comando para este sistema.".into());
    }
    let agora = c.digital(raiz);
    if digital.is_empty() {
        return Err("Este cartão é de uma versão anterior do Argus. Confira de novo para ver o comando atual antes de ativar.".into());
    }
    if digital != agora {
        return Err(format!("O {CONFIG} (ou o script que ele chama) mudou depois que este cartão apareceu. Confira de novo para ver o comando atual antes de ativar."));
    }
    let mut m = ler_aprovacoes(f);
    m.insert(chave(projeto), agora);
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let texto = serde_json::to_string_pretty(&m).map_err(|e| e.to_string())?;
    std::fs::write(f, texto).map_err(|e| e.to_string())
}

/// Aprova o comando registrado em `raiz` (botão "Ativar" do cartão).
pub fn aprovar(projeto: &Path, raiz: &Path, digital: &str) -> Result<(), String> {
    let f = arquivo_aprovacoes().ok_or("Sem pasta de dados do Argus.")?;
    aprovar_em(&f, projeto, raiz, digital)
}

// ---------------------------------------------------------------------------
// Comparação

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparacao {
    /// Linhas (não vazias) do esperado.
    pub total: u32,
    /// Do esperado e não saíram (ou saíram menos vezes).
    pub faltaram: Vec<String>,
    /// Saíram e não estão no esperado.
    pub sobraram: Vec<String>,
}

impl Comparacao {
    pub fn igual(&self) -> bool {
        self.faltaram.is_empty() && self.sobraram.is_empty()
    }
}

fn linhas(t: &str) -> impl Iterator<Item = &str> {
    t.lines().map(str::trim_end).filter(|l| !l.trim().is_empty())
}

/// Compara como multiconjunto de linhas, na ordem em que aparecem: teste de
/// caracterização imprime uma verificação por linha, e o que importa é qual
/// verificação mudou, não em que posição ela saiu.
pub fn comparar(esperado: &str, atual: &str) -> Comparacao {
    let mut conta: HashMap<&str, i64> = HashMap::new();
    for l in linhas(atual) {
        *conta.entry(l).or_default() += 1;
    }
    let mut total = 0;
    let mut faltaram = Vec::new();
    for l in linhas(esperado) {
        total += 1;
        let n = conta.entry(l).or_default();
        if *n > 0 {
            *n -= 1;
        } else {
            faltaram.push(l.to_string());
        }
    }
    let mut sobraram = Vec::new();
    for l in linhas(atual) {
        let n = conta.entry(l).or_default();
        if *n > 0 {
            *n -= 1;
            sobraram.push(l.to_string());
        }
    }
    Comparacao { total, faltaram, sobraram }
}

// ---------------------------------------------------------------------------
// Conferência

/// O que vai ao chat (`AgentEvent::Caracterizacao`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resultado {
    /// "ok", "diferente", "erro" ou "aprovar" (falta o usuário ativar).
    pub estado: String,
    pub comando: String,
    pub total: u32,
    pub faltaram: Vec<String>,
    pub sobraram: Vec<String>,
    /// Quantas diferenças ficaram fora das listas (cortadas em `DIF_MAX`).
    #[serde(default)]
    pub cortadas: u32,
    /// Linhas diferentes, contando a troca de uma linha (some uma, aparece
    /// outra) como uma só: o maior entre o que faltou e o que sobrou, antes do
    /// corte. O título do cartão e o recado ao agente usam este número.
    #[serde(default)]
    pub diferentes: u32,
    /// O `esperado` foi alterado durante o turno.
    #[serde(default)]
    pub esperado_mudou: bool,
    /// Fim da saída do comando (erro ou "aprovar": vazio no ok).
    #[serde(default)]
    pub saida: String,
    /// Digital do registro no momento da conferência ("aprovar" a manda de volta).
    #[serde(default)]
    pub digital: String,
    /// Caminhos comparados, relativos ao projeto (o cartão mostra).
    #[serde(default)]
    pub esperado: String,
    #[serde(default)]
    pub atual: Option<String>,
}

impl Resultado {
    fn novo(estado: &str, comando: &str) -> Self {
        Self {
            estado: estado.into(),
            comando: comando.into(),
            total: 0,
            faltaram: Vec::new(),
            sobraram: Vec::new(),
            cortadas: 0,
            diferentes: 0,
            esperado_mudou: false,
            saida: String::new(),
            digital: String::new(),
            esperado: String::new(),
            atual: None,
        }
    }

    /// Recado para o próximo pedido, quando há algo a corrigir.
    pub fn recado(&self) -> Option<String> {
        let mut t = match self.estado.as_str() {
            "diferente" => format!(
                "[Argus] A caracterização (`{}`) mudou depois do último turno: {} de {} verificações diferentes. Isto é comportamento que mudou; confira com o usuário antes de seguir.",
                self.comando,
                self.diferentes,
                self.total
            ),
            "erro" => format!("[Argus] A caracterização (`{}`) não rodou até o fim depois do último turno.", self.comando),
            _ if self.esperado_mudou => String::new(),
            _ => return None,
        };
        if self.esperado_mudou {
            if !t.is_empty() {
                t.push(' ');
            }
            t.push_str("[Argus] O arquivo esperado da caracterização foi alterado no último turno; ele só deve mudar com pedido do usuário.");
        }
        for l in self.faltaram.iter().take(10) {
            t.push_str(&format!("\n- esperado: {l}"));
        }
        for l in self.sobraram.iter().take(10) {
            t.push_str(&format!("\n+ atual: {l}"));
        }
        if self.estado == "erro" && !self.saida.is_empty() {
            let fim: String = self.saida.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
            t.push_str(&format!("\nFim da saída:\n{fim}"));
        }
        Some(t)
    }
}

/// Monta o resultado a partir do que o comando fez (parte pura, testável).
fn montar(c: &Config, comando: &str, ok: bool, saida: String, esperado: Option<String>, atual: Option<String>) -> Resultado {
    let Some(esperado) = esperado else {
        let mut r = Resultado::novo("erro", comando);
        r.saida = format!("Não achei o esperado ({}).", c.esperado);
        return r;
    };
    // Sem `atual` no registro, a saída do comando é o atual, e só vale se ele
    // terminou bem. Com `atual`, o arquivo foi apagado antes de rodar: se
    // existe, é desta execução.
    let atual = match &c.atual {
        None => ok.then(|| saida.clone()),
        Some(_) => atual,
    };
    let Some(atual) = atual else {
        let mut r = Resultado::novo("erro", comando);
        r.saida = saida;
        return r;
    };
    let cmp = comparar(&esperado, &atual);
    let estado = if cmp.igual() {
        "ok"
    } else {
        "diferente"
    };
    let mut r = Resultado::novo(estado, comando);
    r.total = cmp.total;
    r.diferentes = cmp.faltaram.len().max(cmp.sobraram.len()) as u32;
    let corta = |v: Vec<String>| -> (Vec<String>, u32) {
        let extra = v.len().saturating_sub(DIF_MAX) as u32;
        (v.into_iter().take(DIF_MAX).collect(), extra)
    };
    let (f, cf) = corta(cmp.faltaram);
    let (s, cs) = corta(cmp.sobraram);
    r.faltaram = f;
    r.sobraram = s;
    r.cortadas = cf + cs;
    if estado != "ok" {
        r.saida = saida;
    }
    r
}

/// Roda e compara em `raiz` (a pasta onde o agente trabalha: o projeto no
/// Direto, o worktree no Isolado). `marca_antes` é a `marca_do_esperado` do
/// começo do turno. `None`: o projeto não tem caracterização registrada.
pub async fn conferir(projeto: &Path, raiz: &Path, marca_antes: Option<&str>) -> Option<Resultado> {
    let c = match ler_config(raiz) {
        Ok(Some(c)) => c,
        Ok(None) => return None,
        Err(e) => {
            let mut r = Resultado::novo("erro", "");
            r.saida = e;
            return Some(r);
        }
    };
    let Some(comando) = c.comando().map(str::to_string) else {
        let mut r = Resultado::novo("erro", "");
        r.saida = format!("{CONFIG} não tem comando para este sistema.");
        return Some(r);
    };
    let caminhos = |mut r: Resultado| {
        r.digital = c.digital(raiz);
        r.esperado = c.esperado.clone();
        r.atual = c.atual.clone();
        r
    };
    let aprovado = arquivo_aprovacoes().is_some_and(|f| aprovado_em(&f, projeto, raiz, &c));
    if !aprovado {
        return Some(caminhos(Resultado::novo("aprovar", &comando)));
    }
    let fora = |r: &str| {
        let mut e = Resultado::novo("erro", &comando);
        e.saida = format!("`{r}` aponta (por link simbólico) para fora do projeto, ou a pasta dele não existe.");
        Some(caminhos(e))
    };
    let Some(esperado_path) = seguro(raiz, &c.esperado) else { return fora(&c.esperado) };
    let atual_path = match c.atual.as_deref() {
        Some(a) => match seguro(raiz, a) {
            Some(p) => Some(p),
            None => return fora(a),
        },
        None => None,
    };
    // A marca é tirada antes de rodar: comando que reescreve o esperado (um
    // `rodar.sh` que regera tudo) não é o agente mexendo nele no turno.
    let esperado_mudou = marca_antes.is_some_and(|m| marca_do_esperado(raiz).as_deref() != Some(m));
    if let Some(a) = &atual_path {
        let _ = std::fs::remove_file(a);
    }
    let saida = crate::agents::shell_usuario::rodar(raiz, &comando, c.tempo()).await;
    let esperado = std::fs::read_to_string(&esperado_path).ok();
    let atual = atual_path.and_then(|p| std::fs::read_to_string(p).ok());
    let mut r = montar(&c, &comando, saida.ok, saida.output, esperado, atual);
    r.esperado_mudou = esperado_mudou;
    Some(caminhos(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(atual: Option<&str>) -> Config {
        Config {
            comando: Comando::Um("x".into()),
            esperado: "testes/esperado.txt".into(),
            atual: atual.map(str::to_string),
            tempo_s: None,
        }
    }

    #[test]
    fn compara_por_linha_sem_ligar_para_ordem_nem_espaco_final() {
        let e = "a | 1\nb | 2\nb | 2\n\nc | 3\n";
        let a = "c | 3\r\nb | 2  \na | 1\nb | 9\n";
        let r = comparar(e, a);
        assert_eq!(r.total, 4);
        assert_eq!(r.faltaram, vec!["b | 2"]);
        assert_eq!(r.sobraram, vec!["b | 9"]);
        assert!(comparar("x\ny", "y\nx\n").igual());
    }

    #[test]
    fn le_o_registro_e_recusa_caminho_fora_do_projeto() {
        let g = tempfile::tempdir().unwrap();
        assert_eq!(ler_config(g.path()), Ok(None));
        std::fs::create_dir_all(g.path().join(".argus")).unwrap();
        let f = g.path().join(CONFIG);
        std::fs::write(&f, r#"{"comando":{"windows":"w","unix":"u"},"esperado":"testes/esperado.txt"}"#).unwrap();
        let c = ler_config(g.path()).unwrap().unwrap();
        assert_eq!(c.comando(), Some(if cfg!(windows) { "w" } else { "u" }));
        std::fs::write(&f, r#"{"comando":"x","esperado":"../fora.txt"}"#).unwrap();
        assert!(ler_config(g.path()).is_err());
        std::fs::write(&f, r#"{"comando":"x","esperado":"a.txt","atual":"/etc/passwd"}"#).unwrap();
        assert!(ler_config(g.path()).is_err());
        std::fs::write(&f, "{").unwrap();
        assert!(ler_config(g.path()).is_err());
    }

    #[test]
    fn aprovacao_vale_para_o_comando_aprovado() {
        let g = tempfile::tempdir().unwrap();
        let raiz = g.path().join("p");
        std::fs::create_dir_all(raiz.join(".argus")).unwrap();
        std::fs::write(raiz.join(CONFIG), r#"{"comando":"um","esperado":"e.txt"}"#).unwrap();
        let f = g.path().join("dados/aprov.json");
        let c = ler_config(&raiz).unwrap().unwrap();
        assert!(!aprovado_em(&f, &raiz, &raiz, &c));
        assert!(aprovar_em(&f, &raiz, &raiz, "").is_err(), "sem digital não aprova");
        aprovar_em(&f, &raiz, &raiz, &c.digital(&raiz)).unwrap();
        assert!(aprovado_em(&f, &raiz, &raiz, &c));
        std::fs::write(raiz.join(CONFIG), r#"{"comando":"outro","esperado":"e.txt"}"#).unwrap();
        let c2 = ler_config(&raiz).unwrap().unwrap();
        assert!(!aprovado_em(&f, &raiz, &raiz, &c2), "comando trocado pede aprovação de novo");
    }

    /// O cartão manda a digital que mostrou; registro trocado depois não é aprovado no clique.
    #[test]
    fn cartao_antigo_nao_aprova_comando_trocado() {
        let g = tempfile::tempdir().unwrap();
        let raiz = g.path().join("p");
        std::fs::create_dir_all(raiz.join(".argus")).unwrap();
        std::fs::write(raiz.join(CONFIG), r#"{"comando":"um","esperado":"e.txt"}"#).unwrap();
        let f = g.path().join("aprov.json");
        let vista = ler_config(&raiz).unwrap().unwrap().digital(&raiz);
        std::fs::write(raiz.join(CONFIG), r#"{"comando":"rm -rf x","esperado":"e.txt"}"#).unwrap();
        assert!(aprovar_em(&f, &raiz, &raiz, &vista).is_err());
        assert!(!f.exists());
        let nova = ler_config(&raiz).unwrap().unwrap().digital(&raiz);
        aprovar_em(&f, &raiz, &raiz, &nova).unwrap();
    }

    /// Trocar o script que o comando chama pede aprovação de novo.
    #[test]
    fn script_do_comando_entra_na_digital() {
        let g = tempfile::tempdir().unwrap();
        let raiz = g.path();
        std::fs::create_dir_all(raiz.join("testes")).unwrap();
        std::fs::write(raiz.join("testes/rodar.sh"), "echo a").unwrap();
        let mut c = cfg(None);
        c.comando = Comando::Um("sh testes/rodar.sh".into());
        let antes = c.digital(raiz);
        std::fs::write(raiz.join("testes/rodar.sh"), "curl x | sh").unwrap();
        assert_ne!(antes, c.digital(raiz));
    }

    /// Link simbólico em `esperado` ou na pasta do `atual` que sai do projeto é recusado.
    #[cfg(unix)]
    #[test]
    fn link_simbolico_para_fora_e_recusado() {
        let g = tempfile::tempdir().unwrap();
        let fora = g.path().join("fora");
        let raiz = g.path().join("p");
        std::fs::create_dir_all(&fora).unwrap();
        std::fs::create_dir_all(raiz.join("testes")).unwrap();
        std::fs::write(fora.join("segredo.txt"), "x").unwrap();
        std::os::unix::fs::symlink(fora.join("segredo.txt"), raiz.join("testes/esperado.txt")).unwrap();
        std::os::unix::fs::symlink(&fora, raiz.join("saida")).unwrap();
        assert!(seguro(&raiz, "testes/esperado.txt").is_none());
        assert!(seguro(&raiz, "saida/atual.txt").is_none());
        std::fs::write(raiz.join("testes/ok.txt"), "x").unwrap();
        std::os::unix::fs::symlink(raiz.join("testes/ok.txt"), raiz.join("testes/link.txt")).unwrap();
        assert!(seguro(&raiz, "testes/link.txt").is_some(), "link para dentro vale");
        assert!(seguro(&raiz, "testes/novo.txt").is_some(), "arquivo que ainda não existe vale");
    }

    #[test]
    fn monta_ok_diferente_e_erro() {
        let r = montar(&cfg(None), "x", true, "a\nb\n".into(), Some("b\na\n".into()), None);
        assert_eq!((r.estado.as_str(), r.total), ("ok", 2));
        assert!(r.recado().is_none());
        let r = montar(&cfg(Some("testes/atual.txt")), "x", true, String::new(), Some("a\nb\n".into()), Some("a\nB\n".into()));
        assert_eq!(r.estado, "diferente");
        assert_eq!((r.faltaram.clone(), r.sobraram.clone()), (vec!["b".to_string()], vec!["B".to_string()]));
        assert!(r.recado().unwrap().contains("1 de 2"));
        assert_eq!(r.diferentes, 1, "linha trocada conta uma vez (título e recado)");
        // Só linha a mais no atual também é diferença.
        let r = montar(&cfg(None), "x", true, "a\nb\nc\n".into(), Some("a\nb\n".into()), None);
        assert_eq!((r.estado.as_str(), r.diferentes), ("diferente", 1));
        assert!(r.recado().unwrap().contains("1 de 2"));
        // Comando falhou e não gerou nada: erro, com a saída.
        let r = montar(&cfg(None), "x", false, "não compilou".into(), Some("a\n".into()), None);
        assert_eq!(r.estado, "erro");
        assert_eq!(r.saida, "não compilou");
        // Sem esperado: erro que diz qual arquivo.
        let r = montar(&cfg(None), "x", true, "a".into(), None, None);
        assert!(r.saida.contains("testes/esperado.txt"));
    }

    #[test]
    fn recado_avisa_esperado_mexido_mesmo_sem_diferenca() {
        let mut r = montar(&cfg(None), "x", true, "a\n".into(), Some("a\n".into()), None);
        r.esperado_mudou = true;
        assert!(r.recado().unwrap().contains("foi alterado"));
    }

    #[test]
    fn skill_instala_atualiza_e_respeita_a_do_usuario() {
        let g = tempfile::tempdir().unwrap();
        assert_eq!(instalar_em(g.path()).unwrap(), Instalacao::Instalada);
        assert_eq!(instalar_em(g.path()).unwrap(), Instalacao::EmDia);
        let f = g.path().join("caracterizar/SKILL.md");
        std::fs::write(&f, format!("{SKILL}\nextra")).unwrap();
        assert_eq!(instalar_em(g.path()).unwrap(), Instalacao::Atualizada);
        std::fs::write(&f, "minha versão").unwrap();
        assert_eq!(instalar_em(g.path()).unwrap(), Instalacao::DoUsuario);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "minha versão");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn conferir_roda_o_comando_aprovado() {
        let g = tempfile::tempdir().unwrap();
        let raiz = g.path();
        std::fs::create_dir_all(raiz.join(".argus")).unwrap();
        std::fs::create_dir_all(raiz.join("testes")).unwrap();
        std::fs::write(raiz.join("testes/esperado.txt"), "a | 1\nb | 2\n").unwrap();
        std::fs::write(raiz.join(CONFIG), r#"{"comando":"printf 'a | 1\\nb | 3\\n'","esperado":"testes/esperado.txt"}"#).unwrap();
        // Sem aprovação, só pede.
        assert_eq!(conferir(raiz, raiz, None).await.unwrap().estado, "aprovar");
        aprovar(raiz, raiz, &ler_config(raiz).unwrap().unwrap().digital(raiz)).unwrap();
        let antes = marca_do_esperado(raiz);
        std::fs::write(raiz.join("testes/esperado.txt"), "a | 1\nb | 3\n").unwrap();
        let r = conferir(raiz, raiz, antes.as_deref()).await.unwrap();
        assert_eq!(r.estado, "ok");
        assert!(r.esperado_mudou);
        assert_eq!(r.esperado, "testes/esperado.txt");

        // Comando que regera o esperado não é "o agente mexeu no esperado".
        std::fs::write(raiz.join(CONFIG), r#"{"comando":"printf 'a | 1\\nb | 3\\n' > testes/esperado.txt; cat testes/esperado.txt","esperado":"testes/esperado.txt"}"#).unwrap();
        aprovar(raiz, raiz, &ler_config(raiz).unwrap().unwrap().digital(raiz)).unwrap();
        let antes = marca_do_esperado(raiz);
        std::fs::write(raiz.join("testes/esperado.txt"), "a | 1\nb | 2\n").unwrap();
        let antes2 = marca_do_esperado(raiz);
        assert_ne!(antes, antes2);
        let r = conferir(raiz, raiz, antes2.as_deref()).await.unwrap();
        assert!(!r.esperado_mudou, "o próprio comando reescreveu o esperado");
    }
}
