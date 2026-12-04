//! Nome da pasta de dados do Argus.
//!
//! O app instalado usa `argus`. A cópia de desenvolvimento (`npm run app:dev`
//! e qualquer build de depuração) usa `argus-dev`, para que testes e
//! recompilações nunca toquem nas sessões de verdade do usuário. O desktop
//! escolhe o perfil ao iniciar, pela variável `ARGUS_PROFILE`.

/// Variável que escolhe o perfil de dados: `dev` usa a pasta `argus-dev`.
pub const PROFILE_VAR: &str = "ARGUS_PROFILE";

/// Nome da pasta de dados (dentro de `%APPDATA%` ou `~/.config`).
pub fn dir_name() -> &'static str {
    dir_name_for(std::env::var(PROFILE_VAR).ok().as_deref())
}

/// Pasta base de configuração: `%APPDATA%` no Windows; `$XDG_CONFIG_HOME` ou
/// `~/.config` no restante. `None` quando não há pasta pessoal.
pub fn base_dir() -> Option<std::path::PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    };
    var("APPDATA")
        .or_else(|| var("XDG_CONFIG_HOME"))
        .or_else(|| var("HOME").map(|h| h.join(".config")))
}

/// Pasta de dados do Argus (`<base>/argus` ou `<base>/argus-dev`).
pub fn data_dir() -> Option<std::path::PathBuf> {
    // Nos testes do core, nada vai para a pasta de verdade: os turnos falsos
    // deixavam centenas de logs (`fake-…`, `hostfake-…`) junto dos reais.
    if cfg!(test) {
        return Some(std::env::temp_dir().join("argus-testes"));
    }
    base_dir().map(|b| b.join(dir_name()))
}

fn dir_name_for(profile: Option<&str>) -> &'static str {
    match profile.map(str::trim) {
        Some(p) if p.eq_ignore_ascii_case("dev") => "argus-dev",
        _ => "argus",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_picks_the_folder() {
        assert_eq!(dir_name_for(None), "argus");
        assert_eq!(dir_name_for(Some("")), "argus");
        assert_eq!(dir_name_for(Some("outro")), "argus");
        assert_eq!(dir_name_for(Some("dev")), "argus-dev");
        assert_eq!(dir_name_for(Some(" DEV ")), "argus-dev");
    }
}
