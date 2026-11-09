use crate::{validate_name, Game};
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct SteamInstall {
    pub game: Game,
    pub game_path: PathBuf,
    pub steam_root: PathBuf,
    pub library_root: PathBuf,
}

/// Includes the regular Linux client, Steam Deck paths and Flatpak Steam.
pub fn steam_roots() -> Vec<PathBuf> {
    let mut roots = vec![];
    if let Some(path) = std::env::var_os("STEAM_COMPAT_CLIENT_INSTALL_PATH") {
        roots.push(path.into());
    }
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Valve\\Steam") {
            if let Ok(path) = key.get_value::<String, _>("SteamPath") {
                roots.push(path.into());
            }
        }
        for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(path) = std::env::var_os(variable) {
                roots.push(PathBuf::from(path).join("Steam"));
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        roots.extend([
            home.join(".steam/steam"),
            home.join(".local/share/Steam"),
            home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        ]);
    }
    let mut seen = HashSet::new();
    roots
        .into_iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .filter(|p| p.is_dir() && seen.insert(p.clone()))
        .collect()
}

pub fn discover_steam_installations() -> Vec<SteamInstall> {
    let mut result = vec![];
    for root in steam_roots() {
        if let Ok(installs) = discover_in_steam_root(&root) {
            result.extend(installs);
        }
    }
    result
}

pub fn steam_libraries(root: &Path) -> Result<Vec<PathBuf>> {
    let mut libraries = vec![root.to_owned()];
    let vdf = root.join("steamapps/libraryfolders.vdf");
    if vdf.exists() {
        let document = parse_vdf(&fs::read_to_string(&vdf)?)?;
        if let Some(Node::Object(entries)) = find(&document, "libraryfolders") {
            for (key, value) in entries {
                if !key.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let path = match value {
                    Node::Text(path) => Some(path),
                    Node::Object(values) => text(values, "path"),
                };
                if let Some(path) = path {
                    libraries.push(PathBuf::from(path));
                }
            }
        }
    }
    let mut seen = HashSet::new();
    Ok(libraries
        .into_iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .filter(|p| p.is_dir() && seen.insert(p.clone()))
        .collect())
}

pub fn discover_in_steam_root(root: &Path) -> Result<Vec<SteamInstall>> {
    let root = fs::canonicalize(root)?;
    let mut result = vec![];
    for library in steam_libraries(&root)? {
        for game in Game::ALL {
            let manifest = library
                .join("steamapps")
                .join(format!("appmanifest_{}.acf", game.app_id()));
            let Ok(content) = fs::read_to_string(&manifest) else {
                continue;
            };
            let Ok(document) = parse_vdf(&content) else {
                continue;
            };
            let Some(Node::Object(state)) = find(&document, "AppState") else {
                continue;
            };
            let Some(folder) = text(state, "installdir") else {
                continue;
            };
            if validate_name(folder).is_err() {
                continue;
            }
            let game_path = library.join("steamapps/common").join(folder);
            if game_path.join(game.executable()).is_file() {
                result.push(SteamInstall {
                    game,
                    game_path,
                    steam_root: root.clone(),
                    library_root: library.clone(),
                });
            }
        }
    }
    Ok(result)
}

/// Select the highest numeric Proton version, with Experimental preferred.
pub fn discover_proton(root: &Path) -> Option<PathBuf> {
    let mut runners = vec![];
    for library in steam_libraries(root).ok()? {
        for folder in [
            library.join("steamapps/common"),
            library.join("compatibilitytools.d"),
        ] {
            let Ok(entries) = fs::read_dir(folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.to_ascii_lowercase().contains("proton") {
                    continue;
                }
                let path = entry.path().join("proton");
                if path.is_file() {
                    let numbers: Vec<u32> = name
                        .split(|c: char| !c.is_ascii_digit())
                        .filter_map(|n| n.parse().ok())
                        .collect();
                    runners.push((
                        name.to_ascii_lowercase().contains("experimental"),
                        numbers,
                        path,
                    ));
                }
            }
        }
    }
    runners.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    runners.pop().map(|(_, _, path)| path)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Text(String),
    Object(Vec<(String, Node)>),
}
fn find<'a>(object: &'a [(String, Node)], key: &str) -> Option<&'a Node> {
    object
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value)
}
fn text<'a>(object: &'a [(String, Node)], key: &str) -> Option<&'a String> {
    match find(object, key) {
        Some(Node::Text(value)) => Some(value),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    Open,
    Close,
}

/// Small KeyValues parser: quoted/bare strings, escaped quotes/slashes, comments,
/// nested objects and strict truncation checking. Does not mistake app IDs for paths.
pub fn parse_vdf(input: &str) -> Result<Vec<(String, Node)>> {
    ensure!(
        input.len() <= 2 * 1024 * 1024,
        "Steam VDF exceeds size limit"
    );
    let mut chars = input.trim_start_matches('\u{feff}').chars().peekable();
    let mut tokens = vec![];
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => (),
            '/' if chars.peek() == Some(&'/') => while chars.next().is_some_and(|c| c != '\n') {},
            '{' => tokens.push(Token::Open),
            '}' => tokens.push(Token::Close),
            '"' => {
                let mut value = String::new();
                let mut closed = false;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => {
                            let next = chars.next().context("Truncated VDF escape")?;
                            if next != '\\' && next != '"' {
                                value.push('\\');
                            }
                            value.push(next);
                        }
                        _ => value.push(c),
                    }
                }
                ensure!(closed, "Unclosed VDF string");
                tokens.push(Token::Word(value));
            }
            _ => {
                let mut word = String::from(c);
                while chars
                    .peek()
                    .is_some_and(|c| !c.is_whitespace() && *c != '{' && *c != '}')
                {
                    word.push(chars.next().unwrap());
                }
                tokens.push(Token::Word(word));
            }
        }
    }
    fn object(tokens: &[Token], position: &mut usize, depth: usize) -> Result<Vec<(String, Node)>> {
        ensure!(depth <= 32, "VDF nesting exceeds limit");
        let mut result = vec![];
        while *position < tokens.len() {
            if tokens[*position] == Token::Close {
                ensure!(depth > 0, "Unexpected closing VDF brace");
                *position += 1;
                return Ok(result);
            }
            let Token::Word(key) = &tokens[*position] else {
                bail!("Expected VDF key");
            };
            let key = key.clone();
            *position += 1;
            let value = match tokens.get(*position).context("Missing VDF value")? {
                Token::Word(value) => {
                    *position += 1;
                    Node::Text(value.clone())
                }
                Token::Open => {
                    *position += 1;
                    Node::Object(object(tokens, position, depth + 1)?)
                }
                Token::Close => bail!("Missing VDF value before closing brace"),
            };
            result.push((key, value));
        }
        ensure!(depth == 0, "Unclosed VDF object");
        Ok(result)
    }
    object(&tokens, &mut 0, 0)
}
