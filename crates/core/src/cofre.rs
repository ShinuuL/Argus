//! Cofre de credenciais do Argus (KDBX 4).
//!
//! O segredo mora num arquivo KDBX 4, o mesmo formato do KeePass, para o
//! backup abrir fora do Argus (KeePassXC e afins). O SQLite do Argus não guarda
//! nada do cofre: se um índice for necessário, ele será derivado e
//! reconstruível do arquivo.
//!
//! Duas gavetas, de propósito: `ferramenta` (o agente pode pedir uma *ação*;
//! nunca o segredo) e `pessoal` (nenhum caminho de agente alcança). Esta fase
//! implementa a de ferramenta; a pessoal será outro arquivo e outro módulo.
//!
//! O cofre começa trancado, tranca sozinho por inatividade e o segredo nunca
//! entra em log, evento de auditoria, transcrição ou no processo do agente.

use crate::audit::{self, ActorType, Event, Origin};
use keepass::db::{fields, Database, GroupMut};
use keepass::DatabaseKey;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Tempo parado até o cofre trancar sozinho.
pub const OCIOSIDADE_PADRAO: Duration = Duration::from_secs(5 * 60);
/// A gaveta pessoal tranca mais rápido: é a que guarda as senhas de tudo.
pub const OCIOSIDADE_PESSOAL: Duration = Duration::from_secs(2 * 60);
/// Validade do cache opcional no keyring do sistema.
pub const CACHE_VALIDADE: Duration = Duration::from_secs(15 * 60);

/// Prefiro do cofre nos campos customizados do KDBX.
const CAMPO_SERVICO: &str = "argus.servico";
const CAMPO_TIPO: &str = "argus.tipo";
const CAMPO_PROJETO: &str = "argus.projeto";
const CAMPO_ENV: &str = "argus.env";

/// Qual gaveta. Cada uma é um arquivo (e uma senha) própria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gaveta {
    Ferramenta,
    Pessoal,
}

impl Gaveta {
    pub fn as_str(self) -> &'static str {
        match self {
            Gaveta::Ferramenta => "ferramenta",
            Gaveta::Pessoal => "pessoal",
        }
    }

    pub fn rotulo(self) -> &'static str {
        match self {
            Gaveta::Ferramenta => "Ferramenta",
            Gaveta::Pessoal => "Pessoal",
        }
    }
}

/// O que o registro guarda. `Outro` existe para o que não se encaixa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tipo {
    Token,
    UsuarioSenha,
    ParChave,
    Outro,
}

impl Tipo {
    fn as_str(self) -> &'static str {
        match self {
            Tipo::Token => "token",
            Tipo::UsuarioSenha => "usuario_senha",
            Tipo::ParChave => "par_chave",
            Tipo::Outro => "outro",
        }
    }

    fn from_str(s: &str) -> Tipo {
        match s {
            "usuario_senha" => Tipo::UsuarioSenha,
            "par_chave" => Tipo::ParChave,
            "outro" => Tipo::Outro,
            _ => Tipo::Token,
        }
    }
}

/// Entrada para criar ou atualizar um registro.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Entrada {
    pub nome: String,
    /// Serviço dono (vira grupo no KDBX): "openrouter", "github", "figma"…
    pub servico: String,
    pub tipo: Tipo,
    /// Caminho do projeto; `None` = vale em todos.
    pub projeto: Option<String>,
    pub usuario: Option<String>,
    pub url: Option<String>,
    /// Variável de ambiente que uma CLI espera (ex.: `OPENROUTER_API_KEY`).
    pub env: Option<String>,
    pub notas: Option<String>,
    pub segredo: String,
}

/// Registro sem o segredo: é o que a lista devolve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resumo {
    pub id: String,
    pub nome: String,
    pub servico: String,
    pub tipo: Tipo,
    pub projeto: Option<String>,
    pub usuario: Option<String>,
    pub url: Option<String>,
    pub env: Option<String>,
    /// Última alteração no KDBX (texto local), quando o arquivo informa.
    pub atualizado: Option<String>,
}

/// Registro completo, com o segredo. Só sai daqui por `revelar`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Registro {
    #[serde(flatten)]
    pub resumo: Resumo,
    pub notas: Option<String>,
    pub segredo: String,
}

/// `Debug` de entrada e registro nunca imprime o segredo: esses valores passam
/// por `{:?}` em mensagens de erro e de teste, e um segredo em log é vazamento.
impl std::fmt::Debug for Entrada {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entrada")
            .field("nome", &self.nome)
            .field("servico", &self.servico)
            .field("tipo", &self.tipo)
            .field("projeto", &self.projeto)
            .field("usuario", &self.usuario)
            .field("env", &self.env)
            .field("segredo", &"[removido]")
            .finish()
    }
}

impl std::fmt::Debug for Registro {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registro")
            .field("resumo", &self.resumo)
            .field("notas", &self.notas)
            .field("segredo", &"[removido]")
            .finish()
    }
}

/// Estado do cofre para a interface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Estado {
    pub gaveta: Gaveta,
    /// O arquivo existe (já foi criado alguma vez).
    pub existe: bool,
    pub aberto: bool,
    /// Caminho do arquivo KDBX, para backup.
    pub caminho: Option<String>,
    /// Segundos até o trancamento automático, quando aberto.
    pub expira_em_seg: Option<u64>,
    /// Há quantos segundos está destrancado.
    pub aberto_ha_seg: Option<u64>,
}

/// Falha do cofre. Nunca carrega o segredo na mensagem.
#[derive(Debug, thiserror::Error)]
pub enum CofreError {
    #[error("cofre indisponível: não há pasta de dados")]
    SemCaminho,
    #[error("o cofre já existe: use a senha-mestra para abrir")]
    JaExiste,
    #[error("o cofre ainda não existe: crie com uma senha-mestra")]
    NaoExiste,
    #[error("cofre trancado")]
    Trancado,
    #[error("não abriu (senha-mestra incorreta ou arquivo corrompido)")]
    NaoAbre,
    #[error("registro não encontrado")]
    NaoEncontrado,
    #[error("entrada inválida: {0}")]
    Invalido(String),
    #[error("cofre: {0}")]
    Io(#[from] std::io::Error),
    #[error("cofre: {0}")]
    Formato(String),
}

/// O cofre aberto em memória. Cai (e some da memória) ao trancar.
struct Aberto {
    db: Database,
    chave: DatabaseKey,
    desde: Instant,
    ultimo: Instant,
}

struct Interior {
    caminho: Option<PathBuf>,
    gaveta: Gaveta,
    /// Tempo parado que tranca esta gaveta (a pessoal tranca antes).
    ociosidade: Duration,
    aberto: Mutex<Option<Aberto>>,
}

/// Cofre compartilhado pelo app (barato de clonar; o estado é um só).
#[derive(Clone)]
pub struct Cofre {
    interior: Arc<Interior>,
}

impl Cofre {
    /// Cofre de ferramenta no caminho dado (`None` = sem pasta de dados).
    pub fn ferramenta(caminho: Option<PathBuf>) -> Self {
        Self::nova(Gaveta::Ferramenta, caminho, OCIOSIDADE_PADRAO)
    }

    /// Cofre pessoal: outro arquivo, outra senha e trancamento mais curto.
    pub fn pessoal(caminho: Option<PathBuf>) -> Self {
        Self::nova(Gaveta::Pessoal, caminho, OCIOSIDADE_PESSOAL)
    }

    fn nova(gaveta: Gaveta, caminho: Option<PathBuf>, ociosidade: Duration) -> Self {
        Self {
            interior: Arc::new(Interior { caminho, gaveta, ociosidade, aberto: Mutex::new(None) }),
        }
    }

    /// Quanto tempo parado tranca esta gaveta.
    pub fn ociosidade(&self) -> Duration {
        self.interior.ociosidade
    }

    fn trava(&self) -> MutexGuard<'_, Option<Aberto>> {
        // Um pânico anterior não pode derrubar o cofre para sempre.
        self.interior.aberto.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn caminho(&self) -> Result<&Path, CofreError> {
        self.interior.caminho.as_deref().ok_or(CofreError::SemCaminho)
    }

    /// Caminho do arquivo, quando há.
    pub fn arquivo(&self) -> Option<&Path> {
        self.interior.caminho.as_deref()
    }

    pub fn estado(&self) -> Estado {
        let aberto = self.trava();
        Estado {
            gaveta: self.interior.gaveta,
            existe: self.interior.caminho.as_deref().is_some_and(Path::exists),
            aberto: aberto.is_some(),
            caminho: self.interior.caminho.as_ref().map(|p| p.display().to_string()),
            expira_em_seg: aberto.as_ref().map(|a| self.interior.ociosidade.saturating_sub(a.ultimo.elapsed()).as_secs()),
            aberto_ha_seg: aberto.as_ref().map(|a| a.desde.elapsed().as_secs()),
        }
    }

    /// Cria o cofre com a senha-mestra. Falha se o arquivo já existir.
    pub fn criar(&self, senha: &str) -> Result<Estado, CofreError> {
        let caminho = self.caminho()?.to_path_buf();
        if caminho.exists() {
            return Err(CofreError::JaExiste);
        }
        if senha.is_empty() {
            return Err(CofreError::Invalido("a senha-mestra não pode ficar vazia".into()));
        }
        let senha = Zeroizing::new(senha.to_string());
        let chave = DatabaseKey::new().with_password(&senha);
        let mut db = Database::new();
        db.root_mut().edit(|g| g.name = "Argus".into());
        db.root_mut()
            .add_group()
            .edit(|g| g.name = self.interior.gaveta.as_str().into());
        gravar(&mut db, &chave, &caminho)?;
        self.registrar("cofre.criado", None, None);
        let mut aberto = self.trava();
        *aberto = Some(Aberto { db, chave, desde: Instant::now(), ultimo: Instant::now() });
        drop(aberto);
        Ok(self.estado())
    }

    /// Abre o cofre com a senha-mestra.
    pub fn destrancar(&self, senha: &str) -> Result<Estado, CofreError> {
        let caminho = self.caminho()?.to_path_buf();
        if !caminho.exists() {
            return Err(CofreError::NaoExiste);
        }
        let senha = Zeroizing::new(senha.to_string());
        let chave = DatabaseKey::new().with_password(&senha);
        let mut arquivo = std::fs::File::open(&caminho)?;
        let db = Database::open(&mut arquivo, chave.clone()).map_err(|_| CofreError::NaoAbre)?;
        self.registrar("cofre.aberto", None, None);
        let mut aberto = self.trava();
        *aberto = Some(Aberto { db, chave, desde: Instant::now(), ultimo: Instant::now() });
        drop(aberto);
        Ok(self.estado())
    }

    /// Tranca à força (botão "Trancar").
    pub fn trancar(&self) {
        let mut aberto = self.trava();
        if aberto.take().is_some() {
            drop(aberto);
            self.registrar("cofre.trancado", None, Some(("motivo", "manual")));
        }
    }

    /// Tranca se ficou parado demais. Devolve `true` se trancou agora.
    pub fn trancar_se_ocioso(&self, limite: Duration) -> bool {
        let mut aberto = self.trava();
        let ocioso = aberto.as_ref().is_some_and(|a| a.ultimo.elapsed() >= limite);
        if !ocioso {
            return false;
        }
        *aberto = None;
        drop(aberto);
        self.registrar("cofre.trancado", None, Some(("motivo", "inatividade")));
        true
    }

    /// Lista os registros, opcionalmente filtrando por texto.
    pub fn listar(&self, filtro: Option<&str>) -> Result<Vec<Resumo>, CofreError> {
        let f = filtro.unwrap_or("").trim().to_lowercase();
        let mut aberto = self.trava();
        let a = aberto.as_mut().ok_or(CofreError::Trancado)?;
        a.ultimo = Instant::now();
        let mut lista: Vec<Resumo> = a
            .db
            .iter_all_entries()
            .map(|e| resumo_de(&e))
            .filter(|r| {
                f.is_empty()
                    || r.nome.to_lowercase().contains(&f)
                    || r.servico.to_lowercase().contains(&f)
                    || r.projeto.as_deref().is_some_and(|p| p.to_lowercase().contains(&f))
                    || r.usuario.as_deref().is_some_and(|u| u.to_lowercase().contains(&f))
            })
            .collect();
        lista.sort_by(|x, y| y.atualizado.cmp(&x.atualizado).then_with(|| x.nome.cmp(&y.nome)));
        Ok(lista)
    }

    /// Devolve o registro completo, segredo incluído. Fica na auditoria.
    pub fn revelar(&self, id: &str) -> Result<Registro, CofreError> {
        let mut aberto = self.trava();
        let a = aberto.as_mut().ok_or(CofreError::Trancado)?;
        a.ultimo = Instant::now();
        let e = a.db.iter_all_entries().find(|e| id_de(e) == id).ok_or(CofreError::NaoEncontrado)?;
        let registro = registro_de(&e);        drop(aberto);
        self.registrar("cofre.registro.lido", Some(&registro.resumo), None);
        Ok(registro)
    }

    /// Cria um registro e devolve o id.
    pub fn criar_registro(&self, entrada: &Entrada) -> Result<String, CofreError> {
        let entrada = validada(entrada)?;
        let mut aberto = self.trava();
        let a = aberto.as_mut().ok_or(CofreError::Trancado)?;
        a.ultimo = Instant::now();
        let gaveta = self.interior.gaveta.as_str();
        let id = {
            let mut raiz = a.db.root_mut();
            let mut grupo = grupo_de(&mut raiz, gaveta);
            let mut grupo_servico = grupo_de(&mut grupo, &entrada.servico);
            let mut e = grupo_servico.add_entry();
            preencher(&mut e, &entrada);
            id_de(&e)
        };
        gravar(&mut a.db, &a.chave, self.caminho()?)?;
        drop(aberto);
        self.registrar("cofre.registro.criado", None, Some(("servico", entrada.servico.as_str())));
        Ok(id)
    }

    /// Atualiza um registro existente.
    pub fn atualizar(&self, id: &str, entrada: &Entrada) -> Result<(), CofreError> {
        let entrada = validada(entrada)?;
        let mut aberto = self.trava();
        let a = aberto.as_mut().ok_or(CofreError::Trancado)?;
        a.ultimo = Instant::now();
        let achado = a.db.iter_all_entries().find(|e| id_de(e) == id).ok_or(CofreError::NaoEncontrado)?;
        let entry_id = achado.id();
        drop(achado);
        // Serviço mudou: move para o grupo do serviço novo.
        let grupo_atual = a
            .db
            .iter_all_groups()
            .find(|g| g.entry_ids().any(|e| e == entry_id))
            .map(|g| g.name.clone());
        if grupo_atual.as_deref() != Some(entrada.servico.as_str()) {
            let destino = {
                let mut raiz = a.db.root_mut();
                let mut gaveta_grupo = grupo_de(&mut raiz, self.interior.gaveta.as_str());
                grupo_de(&mut gaveta_grupo, &entrada.servico).id()
            };
            if let Some(mut e) = a.db.entry_mut(entry_id) {
                e.move_to(destino).map_err(|e| CofreError::Formato(e.to_string()))?;
            }
        }
        if let Some(mut e) = a.db.entry_mut(entry_id) {
            preencher(&mut e, &entrada);
        }
        gravar(&mut a.db, &a.chave, self.caminho()?)?;
        drop(aberto);
        self.registrar("cofre.registro.alterado", None, Some(("servico", entrada.servico.as_str())));
        Ok(())
    }

    /// Apaga um registro.
    pub fn excluir(&self, id: &str) -> Result<(), CofreError> {
        let mut aberto = self.trava();
        let a = aberto.as_mut().ok_or(CofreError::Trancado)?;
        a.ultimo = Instant::now();
        let entry_id = a.db.iter_all_entries().find(|e| id_de(e) == id).map(|e| e.id()).ok_or(CofreError::NaoEncontrado)?;
        if let Some(e) = a.db.entry_mut(entry_id) {
            e.remove();
        }
        gravar(&mut a.db, &a.chave, self.caminho()?)?;
        drop(aberto);
        self.registrar("cofre.registro.excluido", None, None);
        Ok(())
    }

    /// Copia o arquivo KDBX para onde o usuário escolher (backup).
    pub fn exportar(&self, destino: &Path) -> Result<(), CofreError> {
        let origem = self.caminho()?;
        if !origem.exists() {
            return Err(CofreError::NaoExiste);
        }
        std::fs::copy(origem, destino)?;
        Ok(())
    }

    /// Linha na trilha de auditoria. Nunca leva o segredo.
    fn registrar(&self, acao: &str, resumo: Option<&Resumo>, extra: Option<(&str, &str)>) {
        let mut e = Event::new(ActorType::User, Origin::Desktop, acao).resource("cofre", self.interior.gaveta.as_str());
        if let Some(r) = resumo {
            e = e.resource("cofre.registro", r.id.clone()).detail("nome", r.nome.clone()).detail("servico", r.servico.clone());
            if let Some(p) = &r.projeto {
                e = e.project(p.clone());
            }
        }
        if let Some((k, v)) = extra {
            e = e.detail(k, v);
        }
        audit::log(e);
    }
}

fn validada(e: &Entrada) -> Result<Entrada, CofreError> {
    let mut e = e.clone();
    e.nome = e.nome.trim().to_string();
    e.servico = e.servico.trim().to_string();
    if e.nome.is_empty() {
        return Err(CofreError::Invalido("o nome não pode ficar vazio".into()));
    }
    if e.servico.is_empty() {
        e.servico = "geral".into();
    }
    if e.segredo.is_empty() {
        return Err(CofreError::Invalido("o segredo não pode ficar vazio".into()));
    }
    e.projeto = e.projeto.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    e.usuario = e.usuario.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    e.url = e.url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    e.env = e.env.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(v) = &e.env {
        // Nome de variável de ambiente: letra ou `_`, depois letra, número ou `_`.
        let mut chars = v.chars();
        let valido = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valido {
            return Err(CofreError::Invalido(format!("nome de variável de ambiente inválido: {v}")));
        }
    }
    e.notas = e.notas.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    Ok(e)
}

/// Grupo pelo nome, criado se faltar.
fn grupo_de<'a>(pai: &'a mut GroupMut<'_>, nome: &str) -> GroupMut<'a> {
    if pai.group_by_name_mut(nome).is_none() {
        pai.add_group().edit(|g| g.name = nome.to_string());
    }
    pai.group_by_name_mut(nome).expect("grupo recém-criado")
}

fn preencher(e: &mut keepass::db::EntryMut<'_>, entrada: &Entrada) {
    e.set_unprotected(fields::TITLE, &entrada.nome);
    e.set_protected(fields::PASSWORD, &entrada.segredo);
    e.set_unprotected(CAMPO_SERVICO, &entrada.servico);
    e.set_unprotected(CAMPO_TIPO, entrada.tipo.as_str());
    match &entrada.projeto {
        Some(p) => e.set_unprotected(CAMPO_PROJETO, p),
        None => {
            e.fields.remove(CAMPO_PROJETO);
        }
    }
    match &entrada.env {
        Some(v) => e.set_unprotected(CAMPO_ENV, v),
        None => {
            e.fields.remove(CAMPO_ENV);
        }
    }
    for (campo, valor) in [
        (fields::USERNAME, &entrada.usuario),
        (fields::URL, &entrada.url),
        (fields::NOTES, &entrada.notas),
    ] {
        match valor {
            Some(v) => e.set_unprotected(campo, v),
            None => {
                e.fields.remove(campo);
            }
        }
    }
}

fn id_de(e: &keepass::db::Entry) -> String {
    e.id().to_string()
}

fn resumo_de(e: &keepass::db::EntryRef<'_>) -> Resumo {
    let texto = |k| e.get(k).map(ToString::to_string);
    Resumo {
        id: id_de(&e),
        nome: e.get_title().unwrap_or("(sem nome)").to_string(),
        servico: texto(CAMPO_SERVICO).unwrap_or_else(|| "geral".into()),
        tipo: Tipo::from_str(texto(CAMPO_TIPO).as_deref().unwrap_or("")),
        projeto: texto(CAMPO_PROJETO),
        usuario: e.get_username().map(ToString::to_string),
        url: e.get_url().map(ToString::to_string),
        env: texto(CAMPO_ENV),
        atualizado: e.times.last_modification.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()),
    }
}

fn registro_de(e: &keepass::db::EntryRef<'_>) -> Registro {
    Registro {
        resumo: resumo_de(e),
        notas: e.get(fields::NOTES).map(ToString::to_string),
        segredo: e.get_password().unwrap_or("").to_string(),
    }
}

/// Grava de forma atômica: arquivo temporário ao lado, sincroniza e renomeia.
/// Uma queda no meio da gravação não deixa o cofre pela metade.
fn gravar(db: &mut Database, chave: &DatabaseKey, caminho: &Path) -> Result<(), CofreError> {
    if let Some(dir) = caminho.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = caminho.with_extension("kdbx.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        db.save(&mut f, chave.clone()).map_err(|e| CofreError::Formato(e.to_string()))?;
        f.flush()?;
        f.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, caminho)?;
    Ok(())
}

/// Cache opcional de desbloqueio no cofre do sistema operacional.
///
/// Guarda a senha-mestra por [`CACHE_VALIDADE`], com o vencimento dentro do
/// próprio valor (o keyring não tem TTL). É conveniência explícita: qualquer
/// processo do mesmo usuário consegue ler o item, por isso ele é apagado na
/// abertura do app e some ao vencer.
pub mod chave {
    use super::CACHE_VALIDADE;
    use keyring::Entry;
    use zeroize::Zeroizing;

    const SERVICO: &str = "dev.argus.app.cofre";

    fn entrada(perfil: &str) -> Result<Entry, keyring::Error> {
        Entry::new(SERVICO, perfil)
    }

    /// Guarda a senha-mestra pelo prazo curto.
    pub fn lembrar(perfil: &str, senha: &str) -> Result<(), String> {
        let expira = crate::db::now() + CACHE_VALIDADE.as_secs() as i64;
        let dado = Zeroizing::new(format!("v1|{expira}|{senha}"));
        entrada(perfil).and_then(|e| e.set_password(&dado)).map_err(|e| e.to_string())
    }

    /// Devolve a senha guardada, se ainda estiver no prazo.
    pub fn recuperar(perfil: &str) -> Option<String> {
        let e = entrada(perfil).ok()?;
        let dado = Zeroizing::new(e.get_password().ok()?);
        let (versao, resto) = dado.split_once('|')?;
        if versao != "v1" {
            return None;
        }
        let (expira, senha) = resto.split_once('|')?;
        if expira.parse::<i64>().ok()? <= crate::db::now() {
            let _ = e.delete_credential();
            return None;
        }
        Some(senha.to_string())
    }

    /// Apaga o cache (manual, vencido ou abertura do app).
    pub fn esquecer(perfil: &str) {
        if let Ok(e) = entrada(perfil) {
            let _ = e.delete_credential();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cofre(dir: &Path) -> Cofre {
        Cofre::ferramenta(Some(dir.join("ferramenta.kdbx")))
    }

    fn entrada(nome: &str, segredo: &str) -> Entrada {
        Entrada {
            nome: nome.into(),
            servico: "openrouter".into(),
            tipo: Tipo::Token,
            projeto: Some("/home/eu/Projetos/Argus".into()),
            usuario: Some("eu".into()),
            url: Some("https://openrouter.ai".into()),
            env: Some("OPENROUTER_API_KEY".into()),
            notas: Some("chave de teste".into()),
            segredo: segredo.into(),
        }
    }

    #[test]
    fn ciclo_completo() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        assert!(!c.estado().existe);
        c.criar("senha-mestra").unwrap();
        assert!(c.estado().aberto);

        let id = c.criar_registro(&entrada("OpenRouter", "sk-123")).unwrap();
        let lista = c.listar(None).unwrap();
        assert_eq!(lista.len(), 1);
        assert_eq!(lista[0].nome, "OpenRouter");
        assert_eq!(lista[0].servico, "openrouter");
        assert_eq!(lista[0].tipo, Tipo::Token);

        let r = c.revelar(&id).unwrap();
        assert_eq!(r.segredo, "sk-123");
        assert_eq!(r.resumo.projeto.as_deref(), Some("/home/eu/Projetos/Argus"));
        assert_eq!(r.resumo.env.as_deref(), Some("OPENROUTER_API_KEY"));
        assert_eq!(r.notas.as_deref(), Some("chave de teste"));

        let mut e = entrada("OpenRouter", "sk-456");
        e.tipo = Tipo::ParChave;
        e.projeto = None;
        c.atualizar(&id, &e).unwrap();
        let r = c.revelar(&id).unwrap();
        assert_eq!(r.segredo, "sk-456");
        assert_eq!(r.resumo.tipo, Tipo::ParChave);
        assert_eq!(r.resumo.projeto, None);

        c.excluir(&id).unwrap();
        assert!(c.listar(None).unwrap().is_empty());

        c.trancar();
        assert!(!c.estado().aberto);
        assert!(matches!(c.listar(None), Err(CofreError::Trancado)));
    }

    #[test]
    fn persiste_entre_instancias() {
        let dir = tempfile::tempdir().unwrap();
        let id = {
            let c = cofre(dir.path());
            c.criar("senha-mestra").unwrap();
            let id = c.criar_registro(&entrada("GitHub", "ghp_1")).unwrap();
            c.trancar();
            id
        };
        let c = cofre(dir.path());
        assert!(c.estado().existe);
        assert!(!c.estado().aberto);
        c.destrancar("senha-mestra").unwrap();
        let r = c.revelar(&id).unwrap();
        assert_eq!(r.segredo, "ghp_1");
    }

    #[test]
    fn senha_errada_nao_abre() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        c.criar("senha-mestra").unwrap();
        c.trancar();
        assert!(matches!(c.destrancar("outra"), Err(CofreError::NaoAbre)));
        assert!(!c.estado().aberto);
    }

    #[test]
    fn arquivo_adulterado_nao_abre() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        c.criar("senha-mestra").unwrap();
        c.trancar();
        let caminho = dir.path().join("ferramenta.kdbx");
        let mut bytes = std::fs::read(&caminho).unwrap();
        let meio = bytes.len() / 2;
        bytes[meio] ^= 0xFF;
        std::fs::write(&caminho, bytes).unwrap();
        assert!(c.destrancar("senha-mestra").is_err());
    }

    #[test]
    fn segredo_nao_aparece_em_texto_claro() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        c.criar("senha-mestra").unwrap();
        c.criar_registro(&entrada("OpenRouter", "sk-nao-pode-vazar-123")).unwrap();
        let bytes = std::fs::read(dir.path().join("ferramenta.kdbx")).unwrap();
        let texto = String::from_utf8_lossy(&bytes);
        assert!(!texto.contains("sk-nao-pode-vazar-123"));
        assert!(!texto.contains("senha-mestra"));
    }

    #[test]
    fn filtro_acha_por_nome_servico_e_projeto() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        c.criar("senha-mestra").unwrap();
        c.criar_registro(&entrada("OpenRouter", "a")).unwrap();
        let mut outra = entrada("Figma", "b");
        outra.servico = "figma".into();
        outra.projeto = Some("/home/eu/Projetos/Nexus".into());
        c.criar_registro(&outra).unwrap();
        assert_eq!(c.listar(Some("figma")).unwrap().len(), 1);
        assert_eq!(c.listar(Some("nexus")).unwrap().len(), 1);
        assert_eq!(c.listar(Some("open")).unwrap().len(), 1);
        assert_eq!(c.listar(Some("nada")).unwrap().len(), 0);
    }

    #[test]
    fn validacao_recusa_vazio() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        c.criar("senha-mestra").unwrap();
        assert!(matches!(c.criar_registro(&entrada(" ", "x")), Err(CofreError::Invalido(_))));
        assert!(matches!(c.criar_registro(&entrada("x", "")), Err(CofreError::Invalido(_))));
        let mut e = entrada("x", "y");
        e.env = Some("VAR COM ESPACO".into());
        assert!(matches!(c.criar_registro(&e), Err(CofreError::Invalido(_))));
        e.env = Some("1VAR".into());
        assert!(matches!(c.criar_registro(&e), Err(CofreError::Invalido(_))));
        e.env = Some("VAR_ok_2".into());
        assert!(c.criar_registro(&e).is_ok());
    }

    #[test]
    fn tranca_por_ociosidade() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        c.criar("senha-mestra").unwrap();
        assert!(!c.trancar_se_ocioso(Duration::from_secs(3600)));
        assert!(c.estado().aberto);
        assert!(c.trancar_se_ocioso(Duration::ZERO));
        assert!(!c.estado().aberto);
    }

    #[test]
    fn exporta_copia_do_arquivo() {
        let dir = tempfile::tempdir().unwrap();
        let c = cofre(dir.path());
        c.criar("senha-mestra").unwrap();
        let destino = dir.path().join("backup.kdbx");
        c.exportar(&destino).unwrap();
        let b = cofre(dir.path());
        b.destrancar("senha-mestra").unwrap();
        assert!(destino.exists());
    }

    #[test]
    fn debug_nao_mostra_segredo() {
        let e = entrada("OpenRouter", "sk-secreto-123");
        let texto = format!("{e:?}");
        assert!(!texto.contains("sk-secreto-123"));
        assert!(texto.contains("[removido]"));
    }

    #[test]
    fn gavetas_sao_independentes() {
        let dir = tempfile::tempdir().unwrap();
        let f = Cofre::ferramenta(Some(dir.path().join("ferramenta.kdbx")));
        let p = Cofre::pessoal(Some(dir.path().join("pessoal.kdbx")));
        assert_eq!(f.ociosidade(), OCIOSIDADE_PADRAO);
        assert_eq!(p.ociosidade(), OCIOSIDADE_PESSOAL);
        assert_eq!(f.estado().gaveta, Gaveta::Ferramenta);
        assert_eq!(p.estado().gaveta, Gaveta::Pessoal);

        f.criar("senha-f").unwrap();
        p.criar("senha-p").unwrap();
        f.criar_registro(&entrada("Ferramenta", "a")).unwrap();
        p.criar_registro(&entrada("Pessoal", "b")).unwrap();

        // Arquivos e senhas não se cruzam.
        f.trancar();
        assert!(f.destrancar("senha-p").is_err());
        f.destrancar("senha-f").unwrap();

        // Trancar uma gaveta não tranca a outra.
        f.trancar();
        assert!(!f.estado().aberto);
        assert!(p.estado().aberto);
        assert_eq!(p.listar(None).unwrap().len(), 1);
        assert_eq!(p.listar(None).unwrap()[0].nome, "Pessoal");
    }

    #[test]
    #[ignore = "usa o keyring real do sistema"]
    fn cache_no_keyring() {
        let perfil = "argus-teste-cofre";
        chave::esquecer(perfil);
        assert_eq!(chave::recuperar(perfil), None);
        chave::lembrar(perfil, "senha").unwrap();
        assert_eq!(chave::recuperar(perfil).as_deref(), Some("senha"));
        chave::esquecer(perfil);
        assert_eq!(chave::recuperar(perfil), None);
    }
}
