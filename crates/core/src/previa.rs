//! Plugin Vite do modo "Apontar" na aba Prévia (`assets/preview/argus-apontar.mjs`).
//!
//! O `iframe` da Prévia é de outra origem: o Argus não lê o DOM do app do
//! usuário. Quem lê é um plugin de desenvolvimento rodando **dentro** do app,
//! que conversa com a aba por `postMessage`. Este módulo só põe o arquivo no
//! projeto e diz se o `vite.config` já o liga.
//!
//! O Argus **não edita o `vite.config`** do usuário: o arquivo de configuração
//! é código dele, com formatos demais para uma edição automática segura. Em
//! vez disso grava, ao lado do plugin, uma configuração própria
//! (`.argus/vite.argus.config.mjs`) que carrega a do projeto e acrescenta o
//! plugin. Quando o Argus sobe o servidor de dev de um script `vite` simples,
//! passa `--config` com ela ([`config_do_servidor`]). Quem prefere deixar fixo
//! no projeto ainda pode colar as duas linhas no `vite.config`.
//!
//! A mesma aba mostra os **mockups** que um agente grava em `.argus/mockups/`
//! (skill `estilos-ui`): HTML de arquivo único, exibido num `iframe` com
//! `srcdoc` e `sandbox` sem `allow-same-origin`, isto é, numa origem opaca que
//! não alcança o Tauri. Não precisa de servidor no ar.

use serde::Serialize;
use std::path::{Path, PathBuf};

/// O plugin, embutido no executável.
pub const PLUGIN: &str = include_str!("../assets/preview/argus-apontar.mjs");

/// Onde o plugin fica no projeto, relativo à raiz.
pub const DESTINO: &str = ".argus/argus-apontar.mjs";

/// A configuração que liga o plugin sem tocar no `vite.config` do projeto.
pub const CONFIG_ARGUS: &str = include_str!("../assets/preview/vite.argus.config.mjs");

/// Onde ela fica no projeto, relativo à raiz.
pub const DESTINO_CONFIG: &str = ".argus/vite.argus.config.mjs";

/// Nomes de configuração do Vite, na ordem em que o próprio Vite procura.
const CONFIGS: [&str; 6] = ["vite.config.js", "vite.config.mjs", "vite.config.ts", "vite.config.cjs", "vite.config.mts", "vite.config.cts"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EstadoPlugin {
    /// `.argus/argus-apontar.mjs` existe.
    pub instalado: bool,
    /// O arquivo é igual ao desta versão do Argus.
    pub atualizado: bool,
    /// Arquivo de configuração do Vite encontrado, relativo ao projeto.
    pub config: Option<String>,
    /// A configuração menciona o plugin (importa e, presumivelmente, usa).
    pub ligado: bool,
    /// Linhas a acrescentar no `vite.config`.
    pub trecho: String,
    /// Plugin e `.argus/vite.argus.config.mjs` desta versão estão no projeto:
    /// o servidor que o Argus subir já vem com o Apontar.
    pub automatico: bool,
    /// O projeto tem um script de dev que roda o `vite` direto, e por isso
    /// aceita a configuração do Argus (`tauri dev` e afins não aceitam).
    pub vite_dev: bool,
    /// Nomes desses scripts (ex.: `dev:web` quando o `dev` serve o build por
    /// outro servidor). A Prévia sobe um deles quando o servidor no ar não é
    /// o Vite em modo dev.
    pub scripts_vite: Vec<String>,
    /// Portas locais para onde o `server.proxy` do vite.config repassa (ex.:
    /// `/api` → 8788 do wrangler). A Prévia sobe o servidor delas junto com o
    /// Vite, senão o app abre e as chamadas dão 502.
    pub portas_proxy: Vec<u16>,
}

/// Linhas que ligam o plugin, para a tela mostrar e copiar.
pub fn trecho() -> String {
    format!("import argusApontar from \"./{DESTINO}\";\n\n// em plugins:\nargusApontar(),")
}

fn config_de(project: &Path) -> Option<PathBuf> {
    CONFIGS.iter().map(|n| project.join(n)).find(|p| p.is_file())
}

pub fn estado(project: &Path) -> EstadoPlugin {
    let arquivo = project.join(DESTINO);
    let atual = std::fs::read_to_string(&arquivo).ok();
    let config = config_de(project);
    let ligado = config
        .as_ref()
        .and_then(|c| std::fs::read_to_string(c).ok())
        .is_some_and(|t| t.contains("argus-apontar"));
    let atualizado = atual.as_deref() == Some(PLUGIN);
    let config_ok = std::fs::read_to_string(project.join(DESTINO_CONFIG)).ok().as_deref() == Some(CONFIG_ARGUS);
    EstadoPlugin {
        instalado: atual.is_some(),
        atualizado,
        automatico: atualizado && config_ok,
        vite_dev: scripts_vite(project).next().is_some(),
        scripts_vite: scripts_vite(project).collect(),
        portas_proxy: config_de(project).and_then(|c| std::fs::read_to_string(c).ok()).map(|t| portas_do_proxy(&t)).unwrap_or_default(),
        config: config.and_then(|c| c.file_name().map(|n| n.to_string_lossy().into_owned())),
        ligado,
        trecho: trecho(),
    }
}

/// Grava (ou atualiza) o plugin e a configuração do Argus em `.argus/` do
/// projeto. Não toca em mais nada.
pub fn instalar(project: &Path) -> std::io::Result<PathBuf> {
    if !project.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "pasta do projeto não encontrada"));
    }
    for (rel, conteudo) in [(DESTINO_CONFIG, CONFIG_ARGUS), (DESTINO, PLUGIN)] {
        let destino = project.join(rel);
        if std::fs::read_to_string(&destino).ok().as_deref() != Some(conteudo) {
            if let Some(pai) = destino.parent() {
                std::fs::create_dir_all(pai)?;
            }
            std::fs::write(&destino, conteudo)?;
        }
    }
    Ok(project.join(DESTINO))
}

/// O script roda o servidor de dev do Vite direto: `vite`, `vite dev`,
/// `vite --host`. Fica de fora o que já escolhe outra configuração ou não é o
/// servidor (`vite build`, `vite preview`, `tauri dev`).
fn script_e_vite_dev(script: &str) -> bool {
    let s = script.to_ascii_lowercase();
    let tem_vite = s
        .split(|c: char| c.is_whitespace() || c == '&' || c == ';' || c == '|')
        .any(|x| x == "vite" || x.ends_with("/vite") || x.ends_with("\\vite"));
    tem_vite && !s.contains("vite build") && !s.contains("vite preview") && !s.contains("--config") && !s.contains(" -c ")
}

/// Portas de `localhost`/`127.0.0.1` citadas depois de `proxy` no vite.config,
/// lido como texto, sem repetição e na ordem em que aparecem.
fn portas_do_proxy(texto: &str) -> Vec<u16> {
    let Some(i) = texto.find("proxy") else { return Vec::new() };
    let resto = &texto[i..];
    let mut out = Vec::new();
    for host in ["localhost:", "127.0.0.1:", "[::1]:"] {
        let mut j = 0;
        while let Some(k) = resto[j..].find(host) {
            j += k + host.len();
            let d: String = resto[j..].chars().take_while(char::is_ascii_digit).collect();
            if let Ok(p) = d.parse::<u16>() {
                out.push((j, p));
            }
        }
    }
    out.sort_by_key(|(pos, _)| *pos);
    let mut portas: Vec<u16> = Vec::new();
    for (_, p) in out {
        if !portas.contains(&p) {
            portas.push(p);
        }
    }
    portas
}

/// Nomes dos scripts do `package.json` que rodam o servidor de dev do Vite.
fn scripts_vite(project: &Path) -> impl Iterator<Item = String> {
    let pkg = std::fs::read_to_string(project.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let nomes: Vec<String> = pkg
        .as_ref()
        .and_then(|p| p.get("scripts"))
        .and_then(|s| s.as_object())
        .map(|m| m.iter().filter(|(_, v)| v.as_str().is_some_and(script_e_vite_dev)).map(|(k, _)| k.clone()).collect())
        .unwrap_or_default();
    nomes.into_iter()
}

/// A configuração do Argus para o servidor de dev do script `script`, se ele
/// roda o Vite direto e o plugin desta versão está no projeto. Quem sobe o
/// servidor acrescenta `--config` com o caminho devolvido.
pub fn config_do_servidor(project: &Path, script: &str) -> Option<&'static str> {
    if !scripts_vite(project).any(|n| n == script) || !estado(project).automatico {
        return None;
    }
    Some(DESTINO_CONFIG)
}

/// Só o cliente do plugin (a função `cliente`), sem a parte que roda no Vite.
fn cliente_do_plugin() -> &'static str {
    let i = PLUGIN.find("function cliente(versao)").expect("o plugin tem a função cliente");
    &PLUGIN[i..]
}

/// O mockup com o cliente do Apontar no fim. É o mesmo cliente do plugin: o
/// mockup roda num `iframe` com `srcdoc`, e o Argus põe o script direto, sem
/// servidor nem plugin. Fora de um iframe o cliente não faz nada.
pub fn mockup_apontavel(html: &str) -> String {
    let script = format!("<script>({})(1);</script>", cliente_do_plugin().trim_end());
    match html.to_ascii_lowercase().rfind("</body>") {
        Some(i) => format!("{}{}{}", &html[..i], script, &html[i..]),
        None => format!("{html}{script}"),
    }
}

/// Pasta dos mockups no projeto, relativa à raiz.
pub const MOCKUPS: &str = ".argus/mockups";
/// Teto de um mockup: é uma tela de exemplo, não um app inteiro.
const MOCKUP_MAX: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mockup {
    /// Nome do arquivo (`tela-inicial.html`).
    pub nome: String,
    /// Última modificação, em milissegundos desde 1970 (a aba recarrega quando muda).
    pub alterado: u64,
    pub bytes: u64,
}

fn nome_de_mockup_valido(nome: &str) -> bool {
    !nome.is_empty()
        && nome.len() <= 120
        && nome.ends_with(".html")
        && !nome.starts_with('.')
        && !nome.contains(['/', '\\', ':'])
        && !nome.contains("..")
}

/// Mockups do projeto, do mais recente para o mais antigo.
pub fn mockups(project: &Path) -> Vec<Mockup> {
    let Ok(dir) = std::fs::read_dir(project.join(MOCKUPS)) else { return Vec::new() };
    let mut lista: Vec<Mockup> = dir
        .flatten()
        .filter_map(|e| {
            let nome = e.file_name().to_string_lossy().into_owned();
            let meta = e.metadata().ok()?;
            if !meta.is_file() || !nome_de_mockup_valido(&nome) {
                return None;
            }
            let alterado = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            Some(Mockup { nome, alterado, bytes: meta.len() })
        })
        .collect();
    lista.sort_by(|a, b| b.alterado.cmp(&a.alterado).then_with(|| a.nome.cmp(&b.nome)));
    lista.truncate(60);
    lista
}

/// Conteúdo de um mockup. Só nome simples dentro de `.argus/mockups/`.
pub fn ler_mockup(project: &Path, nome: &str) -> Result<String, String> {
    if !nome_de_mockup_valido(nome) {
        return Err("nome de mockup inválido".into());
    }
    let caminho = project.join(MOCKUPS).join(nome);
    let meta = std::fs::metadata(&caminho).map_err(|_| format!("mockup não encontrado: {nome}"))?;
    if meta.len() > MOCKUP_MAX {
        return Err(format!("o mockup {nome} passa de 2 MB; deixe imagens fora ou reduza o arquivo"));
    }
    std::fs::read_to_string(&caminho).map_err(|e| format!("não consegui ler {nome}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("argus-previa-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn instala_e_reconhece_o_config() {
        let d = pasta("instala");
        let e = estado(&d);
        assert!(!e.instalado && !e.ligado && e.config.is_none());

        instalar(&d).unwrap();
        std::fs::write(d.join("vite.config.ts"), "export default {}").unwrap();
        let e = estado(&d);
        assert!(e.instalado && e.atualizado && !e.ligado);
        assert_eq!(e.config.as_deref(), Some("vite.config.ts"));

        std::fs::write(d.join("vite.config.ts"), format!("{}\nexport default {{ plugins: [argusApontar()] }}", trecho())).unwrap();
        assert!(estado(&d).ligado);

        // Arquivo antigo é reconhecido como desatualizado e regravado.
        std::fs::write(d.join(DESTINO), "velho").unwrap();
        assert!(!estado(&d).atualizado);
        instalar(&d).unwrap();
        assert!(estado(&d).atualizado);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn dev_que_serve_o_build_aponta_para_o_script_vite() {
        let d = pasta("build-servido");
        std::fs::write(
            d.join("package.json"),
            r#"{"scripts":{"dev":"vite build && wrangler pages dev dist --port 8788","dev:web":"vite"}}"#,
        )
        .unwrap();
        instalar(&d).unwrap();
        // O `dev` não recebe --config (iria para o wrangler); o `dev:web` sim.
        assert_eq!(config_do_servidor(&d, "dev"), None);
        assert_eq!(config_do_servidor(&d, "dev:web"), Some(DESTINO_CONFIG));
        assert_eq!(estado(&d).scripts_vite, ["dev:web"]);
        std::fs::write(
            d.join("vite.config.ts"),
            "export default defineConfig({\n  server: { proxy: { \"/api\": \"http://127.0.0.1:8788\", \"/ws\": { target: \"ws://localhost:9000\" } } },\n});\n",
        )
        .unwrap();
        assert_eq!(estado(&d).portas_proxy, [8788, 9000]);
        assert!(portas_do_proxy("export default { server: { port: 5173 } }").is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn servidor_vite_recebe_a_configuracao_do_argus() {
        let d = pasta("servidor");
        std::fs::write(
            d.join("package.json"),
            r#"{"scripts":{"dev":"vite","build":"tsc && vite build","preview":"vite preview","tauri":"tauri dev","outro":"vite --config x.mjs"}}"#,
        )
        .unwrap();
        // Sem o plugin no projeto, nada muda no comando.
        assert_eq!(config_do_servidor(&d, "dev"), None);
        assert!(estado(&d).vite_dev && !estado(&d).automatico);
        assert_eq!(estado(&d).scripts_vite, ["dev"]);
        instalar(&d).unwrap();
        assert!(estado(&d).automatico);
        assert_eq!(config_do_servidor(&d, "dev"), Some(DESTINO_CONFIG));
        for outro in ["build", "preview", "tauri", "outro", "inexistente"] {
            assert_eq!(config_do_servidor(&d, outro), None, "{outro}");
        }
        assert_eq!(std::fs::read_to_string(d.join(DESTINO_CONFIG)).unwrap(), CONFIG_ARGUS);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn mockup_ganha_o_cliente_antes_do_fim_do_body() {
        let html = mockup_apontavel("<html><body><p>a</p></BODY></html>");
        let i = html.find("<script>(function cliente(versao)").unwrap();
        assert!(i < html.find("</BODY>").unwrap());
        assert!(html.contains("e.source !== window.parent"));
        // O cliente não leva a parte do Vite (transform, sourcemap).
        assert!(!html.contains("transformIndexHtml") && !html.contains("export default"));
        assert!(mockup_apontavel("<p>sem body</p>").ends_with("(1);</script>"));
    }

    #[test]
    fn pasta_inexistente_falha() {
        assert!(instalar(Path::new("/caminho/que/nao/existe/argus")).is_err());
    }

    #[test]
    fn plugin_so_age_em_dev() {
        assert!(PLUGIN.contains("apply: \"serve\""));
        assert!(PLUGIN.contains("e.source !== window.parent"), "o cliente só aceita ordem da janela-mãe");
    }
    #[test]
    fn lista_e_le_mockups_sem_sair_da_pasta() {
        let d = pasta("mockups");
        assert!(mockups(&d).is_empty());
        let m = d.join(MOCKUPS);
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join("a.html"), "<p>a</p>").unwrap();
        std::fs::write(m.join("notas.txt"), "x").unwrap();
        std::fs::write(m.join(".oculto.html"), "x").unwrap();
        let l = mockups(&d);
        assert_eq!(l.iter().map(|x| x.nome.as_str()).collect::<Vec<_>>(), vec!["a.html"]);
        assert_eq!(ler_mockup(&d, "a.html").unwrap(), "<p>a</p>");
        for ruim in ["../a.html", "x/a.html", "a.txt", "", "..\\a.html", "C:a.html"] {
            assert!(ler_mockup(&d, ruim).is_err(), "{ruim}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
