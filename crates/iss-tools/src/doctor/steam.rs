//! Read-only Steam and game-folder discovery.
//!
//! The Steam install path comes from `HKCU\Software\Valve\Steam` `SteamPath`
//! via `reg.exe query`. Libraries come from `steamapps\libraryfolders.vdf`, and
//! the game folder from `appmanifest_275850.acf` (`installdir`). The Steam
//! `buildid` in that manifest is a depot build id, not the Hello Games build, so
//! it is recorded only as a diagnostic.

use std::path::{Path, PathBuf};
use std::time::Duration;

use iss_logic::vdf::{self, Node};

use super::fsread;
use super::process;
/// Steam application id of No Man's Sky.
pub const NMS_APP_ID: &str = "275850";
const REG_TIMEOUT: Duration = Duration::from_secs(10);

/// The resolved game folder and how it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLocation {
    pub dir: PathBuf,
    pub source: &'static str,
    pub steam_buildid: Option<String>,
}

/// Reads the Steam install path from the registry, if present.
#[must_use]
pub fn steam_path_from_registry() -> Option<PathBuf> {
    let args = ["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"];
    let captured = match process::run("reg.exe", &args, REG_TIMEOUT) {
        Ok(captured) if captured.success() => captured,
        _ => return None,
    };
    parse_reg_query(&captured.stdout)
}

/// Extracts the `SteamPath` value from `reg.exe query` output.
fn parse_reg_query(output: &str) -> Option<PathBuf> {
    for line in output.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else {
            continue;
        };
        if name != "SteamPath" {
            continue;
        }
        // `SteamPath    REG_SZ    d:/steam`
        if fields.next()? != "REG_SZ" {
            return None;
        }
        let value: Vec<&str> = fields.collect();
        if value.is_empty() {
            return None;
        }
        return Some(PathBuf::from(value.join(" ")));
    }
    None
}

/// Resolves the game folder with the required precedence:
/// `ISS_GAME_DIR`, then `--game-dir`, then Steam discovery.
#[must_use]
pub fn resolve_game_dir(
    iss_game_dir: Option<&Path>,
    cli_game_dir: Option<&Path>,
    steam_path: Option<&Path>,
) -> Option<GameLocation> {
    if let Some(dir) = iss_game_dir {
        return Some(GameLocation {
            steam_buildid: steam_buildid_for(dir),
            dir: dir.to_path_buf(),
            source: "ISS_GAME_DIR",
        });
    }
    if let Some(dir) = cli_game_dir {
        return Some(GameLocation {
            steam_buildid: steam_buildid_for(dir),
            dir: dir.to_path_buf(),
            source: "manual",
        });
    }
    discover_in_steam(steam_path?)
}

/// Finds NMS in a Steam installation's libraries.
#[must_use]
pub fn discover_in_steam(steam: &Path) -> Option<GameLocation> {
    let library_file = steam.join("steamapps").join("libraryfolders.vdf");
    let mut libraries: Vec<String> = fsread::read_text(&library_file)
        .ok()
        .and_then(|text| vdf::parse(text.as_bytes()).ok())
        .map_or_else(Vec::new, |node| vdf::library_paths(&node));
    // The Steam install itself is a library even when the VDF omits it.
    let steam_text = steam.to_string_lossy().into_owned();
    if !libraries.iter().any(|p| same_path(p, steam)) {
        libraries.push(steam_text);
    }

    for library in libraries {
        let library = PathBuf::from(library);
        let manifest = library
            .join("steamapps")
            .join(format!("appmanifest_{NMS_APP_ID}.acf"));
        let Ok(text) = fsread::read_text(&manifest) else {
            continue;
        };
        let Ok(node) = vdf::parse(text.as_bytes()) else {
            continue;
        };
        let Some(installdir) = app_state_value(&node, "installdir") else {
            continue;
        };
        let candidate = library.join("steamapps").join("common").join(&installdir);
        if candidate.is_dir() {
            return Some(GameLocation {
                dir: candidate,
                source: "steam-libraryfolders",
                steam_buildid: app_state_value(&node, "buildid"),
            });
        }
    }
    None
}

/// Reads the Steam depot build id for a game folder that sits under a
/// `steamapps\common\` directory. Diagnostic only.
#[must_use]
pub fn steam_buildid_for(game_dir: &Path) -> Option<String> {
    let common = game_dir.parent()?;
    let steamapps = common.parent()?;
    if !steamapps
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("steamapps"))
    {
        return None;
    }
    let manifest = steamapps.join(format!("appmanifest_{NMS_APP_ID}.acf"));
    let text = fsread::read_text(&manifest).ok()?;
    let node = vdf::parse(text.as_bytes()).ok()?;
    if let Some(installdir) = app_state_value(&node, "installdir")
        && !game_dir
            .file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(&installdir))
    {
        return None;
    }
    app_state_value(&node, "buildid")
}

/// Returns a value from the `AppState` object of an `appmanifest_*.acf` file.
#[must_use]
pub fn app_state_value(node: &Node, key: &str) -> Option<String> {
    let Node::Object(root) = node else {
        return None;
    };
    let fields = root.iter().find_map(|(k, value)| {
        if !k.eq_ignore_ascii_case("AppState") {
            return None;
        }
        match value {
            Node::Object(fields) => Some(fields),
            Node::Value(_) => None,
        }
    })?;
    fields.iter().find_map(|(k, value)| {
        if !k.eq_ignore_ascii_case(key) {
            return None;
        }
        match value {
            Node::Value(value) => Some(value.clone()),
            Node::Object(_) => None,
        }
    })
}

fn same_path(left: &str, right: &Path) -> bool {
    fn normalize(value: &str) -> String {
        value
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }
    normalize(left) == normalize(&right.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const MANIFEST: &str = r#""AppState"
{
	"appid"		"275850"
	"installdir"		"No Man's Sky"
	"buildid"		"26924890"
}
"#;

    fn write_manifest(root: &Path) {
        let steamapps = root.join("steamapps");
        fs::create_dir_all(steamapps.join("common").join("No Man's Sky")).expect("mkdir");
        fs::write(
            steamapps.join(format!("appmanifest_{NMS_APP_ID}.acf")),
            MANIFEST,
        )
        .expect("write manifest");
    }

    #[test]
    fn parses_reg_query_output() {
        let out =
            "HKEY_CURRENT_USER\\Software\\Valve\\Steam\r\n    SteamPath    REG_SZ    d:/steam\r\n";
        assert_eq!(
            parse_reg_query(out),
            Some(PathBuf::from("d:/steam")),
            "spaces are preserved"
        );
        assert_eq!(parse_reg_query("no value here"), None);
        assert_eq!(parse_reg_query("    SteamPath    REG_DWORD    1\r\n"), None);
    }

    #[test]
    fn app_state_reads_installdir_and_buildid() {
        let node = vdf::parse(MANIFEST.as_bytes()).expect("parses");
        assert_eq!(
            app_state_value(&node, "installdir").as_deref(),
            Some("No Man's Sky")
        );
        assert_eq!(
            app_state_value(&node, "buildid").as_deref(),
            Some("26924890")
        );
        assert_eq!(app_state_value(&node, "missing"), None);
    }

    #[test]
    fn discovers_game_from_libraryfolders_and_manifest() {
        let steam = tempfile::tempdir().expect("tempdir");
        let library = tempfile::tempdir().expect("tempdir");
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            library.path().to_string_lossy().replace('\\', "\\\\")
        );
        fs::create_dir_all(steam.path().join("steamapps")).expect("mkdir");
        fs::write(steam.path().join("steamapps/libraryfolders.vdf"), vdf).expect("write vdf");
        write_manifest(library.path());

        let found = discover_in_steam(steam.path()).expect("game found");
        assert_eq!(found.source, "steam-libraryfolders");
        assert_eq!(found.steam_buildid.as_deref(), Some("26924890"));
        assert_eq!(
            found.dir,
            library.path().join("steamapps/common/No Man's Sky")
        );
    }

    #[test]
    fn precedence_is_env_then_cli_then_steam() {
        let env_dir = tempfile::tempdir().expect("tempdir");
        let cli_dir = tempfile::tempdir().expect("tempdir");
        let found =
            resolve_game_dir(Some(env_dir.path()), Some(cli_dir.path()), None).expect("env wins");
        assert_eq!(found.source, "ISS_GAME_DIR");
        assert_eq!(found.dir, env_dir.path());

        let found = resolve_game_dir(None, Some(cli_dir.path()), None).expect("cli wins");
        assert_eq!(found.source, "manual");
        assert_eq!(found.dir, cli_dir.path());

        assert!(resolve_game_dir(None, None, None).is_none());
    }

    #[test]
    fn steam_buildid_is_diagnostic_for_game_dirs() {
        let library = tempfile::tempdir().expect("tempdir");
        write_manifest(library.path());
        let game = library.path().join("steamapps/common/No Man's Sky");
        assert_eq!(steam_buildid_for(&game).as_deref(), Some("26924890"));
        assert_eq!(steam_buildid_for(library.path()), None);
    }
}
