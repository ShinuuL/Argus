//! Pontos de retorno por turno ("Voltar a este ponto").
//!
//! Antes de cada turno de uma tarefa, o Argus tira um retrato da pasta de
//! trabalho (a do projeto no modo Direto, o worktree no Isolado) e guarda num
//! ref do git: `refs/argus/t<tarefa>/<n>`, onde `n` é o número do pedido na
//! conversa (1 = o primeiro). O retrato inclui os arquivos não versionados (o
//! que o `.gitignore` não exclui) e não mexe no índice, no stash nem na branch:
//! é feito com um índice temporário (`GIT_INDEX_FILE`), `write-tree` e
//! `commit-tree`.
//!
//! Voltar restaura só a pasta de trabalho: os arquivos ficam como no retrato e
//! os que surgiram depois (fora do `.gitignore`) são apagados. O índice e os
//! commits não mudam.
use std::path::Path;
use std::process::Command;

fn ref_name(task: u64, n: u32) -> String {
    format!("refs/argus/t{task}/{n}")
}

fn git_raw(dir: &Path, args: &[&str], index: Option<&Path>) -> Option<Vec<u8>> {
    git_stdin(dir, args, index, None)
}

/// Como `git_raw`, mas com a entrada escrita no stdin do git (para `--stdin`).
fn git_stdin(dir: &Path, args: &[&str], index: Option<&Path>, input: Option<&[u8]>) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut cmd = Command::new(crate::agents::orchestrator::resolve_program("git"));
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(args)
        .current_dir(dir)
        .stdin(if input.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    if let Some(i) = index {
        cmd.env("GIT_INDEX_FILE", i);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Some(input) = input else {
        let out = cmd.output().ok()?;
        return out.status.success().then_some(out.stdout);
    };
    let mut child = cmd.spawn().ok()?;
    child.stdin.take()?.write_all(input).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn git(dir: &Path, args: &[&str], index: Option<&Path>) -> Option<String> {
    git_raw(dir, args, index).map(|b| String::from_utf8_lossy(&b).trim().to_string())
}

/// Arquivo novo (fora do git e do `.gitignore`) maior que isto fica fora do
/// retrato: ler e calcular o hash dele a cada turno é o que fazia a conversa
/// esperar segundos (minutos, no Windows) antes de mandar o pedido.
const MAX_NOVO_BYTES: u64 = 20 * 1024 * 1024;
/// Teto dos arquivos novos que entram num retrato, em tamanho somado...
const MAX_NOVOS_BYTES: u64 = 200 * 1024 * 1024;
/// ...e em quantidade. Uma pasta de build fora do `.gitignore` estoura os dois.
const MAX_NOVOS: usize = 5000;
/// Marca, na mensagem do commit do retrato, de cada caminho que ficou de fora.
const PULADO: &str = "pulado: ";

/// O que ficou de fora de um retrato parcial.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Pulados {
    pub arquivos: usize,
    pub bytes: u64,
    /// Caminhos protegidos no `restore`: o arquivo, até dois níveis de pasta,
    /// ou a pasta de dois níveis que o contém (`src-tauri/target/`).
    pub prefixos: std::collections::BTreeSet<String>,
}

/// Resultado de um retrato: o commit e o que ficou de fora dele.
#[derive(Debug, Clone, PartialEq)]
pub struct Retrato {
    pub commit: String,
    pub pulados: Pulados,
}

/// Prefixo que protege um caminho pulado: o próprio caminho quando tem até
/// dois níveis, senão a pasta dos dois primeiros níveis. Agrupar mantém a
/// mensagem do commit pequena mesmo com milhares de arquivos de build.
fn prefixo_protegido(path: &str) -> String {
    let partes: Vec<&str> = path.split('/').collect();
    if partes.len() <= 2 {
        path.to_string()
    } else {
        format!("{}/{}/", partes[0], partes[1])
    }
}

/// Separa os arquivos novos entre os que entram no retrato e os que ficam de
/// fora: grandes demais, ou além do teto de quantidade e tamanho. A ordem é a
/// do `BTreeSet` (alfabética), então o mesmo estado da pasta dá o mesmo corte.
fn filtrar_novos(dir: &Path, novos: std::collections::BTreeSet<String>) -> (std::collections::BTreeSet<String>, Pulados) {
    let mut entram = std::collections::BTreeSet::new();
    let mut pulados = Pulados::default();
    let mut total = 0u64;
    for p in novos {
        // Sem metadados (link quebrado, arquivo que sumiu): o git decide.
        let tam = std::fs::symlink_metadata(dir.join(&p)).map(|m| m.len()).unwrap_or(0);
        // Nome com quebra de linha não cabe na lista da mensagem do commit:
        // sem proteção no `restore`, ele entra no retrato de qualquer jeito.
        let cabe = p.contains('\n')
            || (tam <= MAX_NOVO_BYTES && entram.len() < MAX_NOVOS && total + tam <= MAX_NOVOS_BYTES);
        if cabe {
            total += tam;
            entram.insert(p);
        } else {
            pulados.arquivos += 1;
            pulados.bytes += tam;
            pulados.prefixos.insert(prefixo_protegido(&p));
        }
    }
    (entram, pulados)
}

/// Caminhos que diferem do HEAD, incluindo os não versionados. `diff-index`
/// compara o HEAD com a pasta de trabalho; `ls-files --others` completa com o
/// que ainda não entrou no git. `-z` preserva nomes com espaços e acentos.
/// Qualquer falha do git aborta o retrato: uma lista parcial geraria um ponto
/// de retorno que não contém as mudanças do usuário. Os arquivos novos passam
/// pelo limite de [`filtrar_novos`]; os versionados alterados entram sempre.
fn changed_paths(dir: &Path, has_head: bool) -> Option<(std::collections::BTreeSet<String>, Pulados)> {
    let lista = |args: &[&str]| -> Option<std::collections::BTreeSet<String>> {
        let bytes = git_raw(dir, args, None)?;
        Some(
            bytes
                .split(|b| *b == 0)
                .filter(|p| !p.is_empty())
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect(),
        )
    };
    // Repositório sem commit não tem HEAD para comparar: o `ls-files` abaixo
    // já devolve todos os arquivos fora do .gitignore.
    let mut out = if has_head {
        lista(&["diff-index", "--no-renames", "--name-only", "-z", "HEAD", "--"])?
    } else {
        std::collections::BTreeSet::new()
    };
    let novos = lista(&["ls-files", "--others", "--exclude-standard", "-z"])?;
    let (entram, pulados) = filtrar_novos(dir, novos);
    out.extend(entram);
    Some((out, pulados))
}

/// Caminhos protegidos que o retrato guardou na mensagem do commit.
fn prefixos_pulados(dir: &Path, commit: &str) -> Vec<String> {
    git(dir, &["log", "-1", "--format=%B", commit], None)
        .map(|m| m.lines().filter_map(|l| l.strip_prefix(PULADO)).map(String::from).collect())
        .unwrap_or_default()
}

fn protegido(path: &str, prefixos: &[String]) -> bool {
    prefixos.iter().any(|p| path == p || (p.ends_with('/') && path.starts_with(p.as_str())))
}

/// Reescreve no índice temporário só os caminhos que mudaram. O índice já veio
/// do HEAD (`read-tree`), então os arquivos intactos não são relidos nem
/// rehasheados — no `git add -A` original todo o repositório era percorrido a
/// cada turno, o que dominava `prepare_ms` em pastas grandes.
fn apply_changes(dir: &Path, index: &Path, paths: &std::collections::BTreeSet<String>) -> Option<()> {
    if paths.is_empty() {
        return Some(());
    }
    // Uma chamada só, com os caminhos pelo stdin. Um `update-index` por arquivo
    // custava um processo por arquivo: numa pasta com algumas dezenas de
    // mudanças isso sozinho era a maior parte do `snapshot_ms` de cada turno.
    // `--add --remove` cobre os dois casos: entra o que existe, sai do índice o
    // que foi apagado. `-z` preserva nomes com espaço e acento.
    let mut input = Vec::new();
    for p in paths {
        input.extend_from_slice(p.as_bytes());
        input.push(0);
    }
    git_stdin(dir, &["update-index", "--add", "--remove", "-z", "--stdin"], Some(index), Some(&input))?;
    Some(())
}

struct Cleanup(std::path::PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Tira o retrato de `dir` antes do pedido `n` da tarefa. None se não for git.
/// Arquivos novos grandes ou além do teto ficam de fora ([`Retrato::pulados`])
/// e são listados na mensagem do commit, para o `restore` não apagá-los.
pub fn snapshot(dir: &Path, task: u64, n: u32) -> Option<Retrato> {
    if !crate::isolation::is_git_repo(dir) {
        return None;
    }
    // Índice temporário próprio (apagado no fim), fora do repositório.
    let index_path = std::env::temp_dir().join(format!("argus-ponto-{}-{task}-{n}.idx", std::process::id()));
    let _cleanup = Cleanup(index_path.clone());
    let index = index_path.as_path();
    // Índice temporário a partir do HEAD (repositório sem commit: vazio).
    let head = git(dir, &["rev-parse", "--verify", "-q", "HEAD"], None);
    if head.is_some() {
        git(dir, &["read-tree", "HEAD"], Some(index))?;
    }
    let (paths, pulados) = changed_paths(dir, head.is_some())?;
    apply_changes(dir, index, &paths)?;
    let tree = git(dir, &["write-tree"], Some(index))?;
    let mut msg = String::from("argus: ponto de retorno");
    if pulados.arquivos > 0 {
        msg.push_str(&format!("\n\nparcial: {} arquivos novos fora do retrato ({} bytes)\n", pulados.arquivos, pulados.bytes));
        for p in &pulados.prefixos {
            msg.push_str(PULADO);
            msg.push_str(p);
            msg.push('\n');
        }
    }
    let mut args = vec!["-c", "user.name=Argus", "-c", "user.email=argus@localhost", "commit-tree", tree.as_str(), "-m", msg.as_str()];
    if let Some(h) = head.as_deref() {
        args.extend(["-p", h]);
    }
    let commit = git(dir, &args, None)?;
    git(dir, &["update-ref", &ref_name(task, n), &commit], None)?;
    Some(Retrato { commit, pulados })
}

/// Pedidos da tarefa que têm ponto de retorno, em ordem.
pub fn list(dir: &Path, task: u64) -> Vec<u32> {
    let prefix = format!("refs/argus/t{task}/");
    let Some(out) = git(dir, &["for-each-ref", "--format=%(refname)", &prefix], None) else { return Vec::new() };
    let mut v: Vec<u32> = out.lines().filter_map(|l| l.strip_prefix(&prefix)?.parse().ok()).collect();
    v.sort_unstable();
    v
}

/// Arquivos da pasta de trabalho fora do `.gitignore` (versionados ou não).
fn files_now(dir: &Path) -> Vec<String> {
    git(dir, &["ls-files", "-co", "--exclude-standard", "-z"], None)
        .map(|s| s.split('\0').filter(|f| !f.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

/// Volta a pasta de trabalho ao retrato do pedido `n`. Devolve quantos arquivos
/// foram apagados (os que surgiram depois do retrato).
pub fn restore(dir: &Path, task: u64, n: u32) -> Result<usize, String> {
    let commit = git(dir, &["rev-parse", "--verify", "-q", &ref_name(task, n)], None).ok_or("Esse ponto de retorno não existe mais.")?;
    let in_snap: std::collections::HashSet<String> = git(dir, &["ls-tree", "-r", "--name-only", "-z", &commit], None)
        .map(|s| s.split('\0').filter(|f| !f.is_empty()).map(String::from).collect())
        .unwrap_or_default();
    // O que o retrato pulou já existia antes do pedido: não é "arquivo que
    // surgiu depois" e não pode ser apagado.
    let pulados = prefixos_pulados(dir, &commit);
    let mut removed = 0;
    for f in files_now(dir) {
        if !in_snap.contains(&f) && !protegido(&f, &pulados) && std::fs::remove_file(dir.join(&f)).is_ok() {
            removed += 1;
        }
    }
    git(dir, &["restore", &format!("--source={commit}"), "--worktree", "--", "."], None).ok_or("O git não conseguiu restaurar os arquivos.")?;
    Ok(removed)
}

/// Apaga os pontos de retorno da tarefa (ao excluir, aplicar ou descartar).
pub fn forget(dir: &Path, task: u64) {
    for n in list(dir, task) {
        let _ = git(dir, &["update-ref", "-d", &ref_name(task, n)], None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success());
    }

    #[test]
    fn snapshot_and_restore_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        sh(p, &["init", "-q"]);
        std::fs::write(p.join("a.txt"), "1").unwrap();
        std::fs::write(p.join(".gitignore"), "ign/\n").unwrap();
        sh(p, &["add", "-A"]);
        sh(p, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]);
        // Alteração não commitada e arquivo novo antes do retrato: entram nele.
        std::fs::write(p.join("a.txt"), "2").unwrap();
        std::fs::write(p.join("novo.txt"), "n").unwrap();
        assert!(snapshot(p, 7, 1).is_some());
        assert_eq!(list(p, 7), vec![1]);
        // O índice e o status não mudaram.
        let st = git(p, &["status", "--porcelain"], None).unwrap();
        assert!(st.contains("M a.txt") && st.contains("?? novo.txt") && !st.contains("A  novo.txt"), "{st}");
        // O agente mexe: edita, apaga e cria; o ignorado fica.
        std::fs::write(p.join("a.txt"), "3").unwrap();
        std::fs::remove_file(p.join("novo.txt")).unwrap();
        std::fs::write(p.join("depois.txt"), "d").unwrap();
        std::fs::create_dir(p.join("ign")).unwrap();
        std::fs::write(p.join("ign/x"), "x").unwrap();
        assert_eq!(restore(p, 7, 1).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(p.join("a.txt")).unwrap(), "2");
        assert_eq!(std::fs::read_to_string(p.join("novo.txt")).unwrap(), "n");
        assert!(!p.join("depois.txt").exists() && p.join("ign/x").exists());
        forget(p, 7);
        assert!(list(p, 7).is_empty());
    }

    #[test]
    fn not_git_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert!(snapshot(d.path(), 1, 1).is_none());
    }

    /// O retrato incremental tem de produzir exatamente a mesma árvore do
    /// `git add -A` de antes: editar, apagar, criar com espaço no nome e deixar
    /// o ignorado de fora. Sem esta prova, a otimização mudaria o "Voltar".
    #[test]
    fn incremental_snapshot_matches_full_add() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        sh(p, &["init", "-q"]);
        std::fs::write(p.join("a.txt"), "1").unwrap();
        std::fs::write(p.join("b.txt"), "2").unwrap();
        std::fs::write(p.join(".gitignore"), "ign/\n").unwrap();
        sh(p, &["add", "-A"]);
        sh(p, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]);
        std::fs::write(p.join("a.txt"), "3").unwrap();
        std::fs::remove_file(p.join("b.txt")).unwrap();
        std::fs::write(p.join("novo arquivo.txt"), "n").unwrap();
        std::fs::create_dir(p.join("ign")).unwrap();
        std::fs::write(p.join("ign/x.txt"), "x").unwrap();

        let commit = snapshot(p, 9, 1).unwrap().commit;
        let tree = git(p, &["rev-parse", &format!("{commit}^{{tree}}")], None).unwrap();

        let index = std::env::temp_dir().join(format!("argus-ponto-teste-{}-9-1.idx", std::process::id()));
        let _cleanup = Cleanup(index.clone());
        git(p, &["read-tree", "HEAD"], Some(&index)).unwrap();
        git(p, &["add", "-A", "."], Some(&index)).unwrap();
        let full = git(p, &["write-tree"], Some(&index)).unwrap();
        assert_eq!(tree, full);
    }

    /// Pasta git sem nenhum commit ainda: não há HEAD para `diff-index`, mas o
    /// retrato precisa capturar os arquivos como antes.
    #[test]
    fn snapshot_without_commit_still_captures_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        sh(p, &["init", "-q"]);
        std::fs::write(p.join("a.txt"), "1").unwrap();
        let commit = snapshot(p, 10, 1).unwrap().commit;
        let tree = git(p, &["rev-parse", &format!("{commit}^{{tree}}")], None).unwrap();
        assert_eq!(git(p, &["ls-tree", "--name-only", &tree], None).unwrap(), "a.txt");
    }

    /// Pasta de build fora do `.gitignore`: o arquivo grande fica fora do
    /// retrato (era ele que fazia cada turno esperar), a pasta vai para a
    /// mensagem do commit e desfazer o pedido não o apaga.
    #[test]
    fn arquivo_novo_grande_fica_fora_e_sobrevive_ao_restore() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        sh(p, &["init", "-q"]);
        std::fs::write(p.join("a.txt"), "1").unwrap();
        sh(p, &["add", "-A"]);
        sh(p, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]);
        std::fs::create_dir_all(p.join("build/out")).unwrap();
        // Esparso: 21 MB de tamanho sem escrever os dados.
        let grande = std::fs::File::create(p.join("build/out/app.bin")).unwrap();
        grande.set_len(MAX_NOVO_BYTES + 1024 * 1024).unwrap();
        drop(grande);
        std::fs::write(p.join("pequeno.txt"), "p").unwrap();

        let r = snapshot(p, 11, 1).unwrap();
        assert_eq!(r.pulados.arquivos, 1);
        assert_eq!(r.pulados.prefixos.iter().cloned().collect::<Vec<_>>(), vec!["build/out/".to_string()]);
        let tree = git(p, &["ls-tree", "-r", "--name-only", &r.commit], None).unwrap();
        assert!(tree.contains("pequeno.txt") && !tree.contains("app.bin"), "{tree}");
        assert_eq!(prefixos_pulados(p, &r.commit), vec!["build/out/".to_string()]);

        // O agente cria um arquivo; desfazer apaga esse e preserva o grande.
        std::fs::write(p.join("do-agente.txt"), "x").unwrap();
        restore(p, 11, 1).unwrap();
        assert!(!p.join("do-agente.txt").exists());
        assert!(p.join("build/out/app.bin").exists());
        assert!(p.join("pequeno.txt").exists());
    }

    #[test]
    fn prefixo_agrupa_em_dois_niveis() {
        assert_eq!(prefixo_protegido("x.iso"), "x.iso");
        assert_eq!(prefixo_protegido("dados/x.iso"), "dados/x.iso");
        assert_eq!(prefixo_protegido("src-tauri/target/debug/a.o"), "src-tauri/target/");
        let pre = vec!["src-tauri/target/".to_string(), "x.iso".to_string()];
        assert!(protegido("src-tauri/target/debug/a.o", &pre));
        assert!(protegido("x.iso", &pre));
        assert!(!protegido("x.iso.bak", &pre));
        assert!(!protegido("src-tauri/src/main.rs", &pre));
    }
}
