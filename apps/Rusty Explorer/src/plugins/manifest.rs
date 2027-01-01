//! `plugin.ini`: what a plugin is, read without starting it.
//!
//! ```ini
//! [plugin]
//! id=onedrive                  ; letters, digits, - and _ (the folder name too)
//! name=OneDrive
//! version=0.1.0
//! author=Rustify My Windows
//! description=OneDrive in the sidebar, with a Status column.
//! kind=dll                     ; dll (loaded into Rusty Explorer) or exe (its own process)
//! entry=onedrive.dll           ; file in the plugin folder
//! files=a.dll,b.dat            ; its other files (optional; the plugin store downloads these)
//! api=1                        ; plugin API version (docs/plugins.md)
//! glyph=E753                   ; Segoe Fluent Icons code point for lists (optional)
//! provides=sidebar,columns     ; what it may provide (optional): sidebar, columns, calendar,
//!                              ; panels (the shell keeps it running, see panels.rs).
//!                              ; Lets Rusty Explorer skip starting it where none is needed.
//!                              ; background: the shell keeps it running from the start.
//! multiple=yes                 ; exe only: the user can add more accounts (accounts.rs)
//!
//! [setting]                    ; one section per setting, in display order
//! key=client_id
//! label=Client ID
//! type=text                    ; text, secret, toggle, choice, folder, button
//! choices=a|b|c                ; choice only
//! default=
//! help=One line shown under the label.
//! suggest=%USERPROFILE%\Name   ; folder only: the one to propose
//! ask=sign_in                  ; folder only: asked before this button when there is none yet
//! ```

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Its own process, talking JSON lines over stdin/stdout.
    Exe,
    /// A DLL loaded into Rusty Explorer (faster, but a crash takes Rusty Explorer down).
    Dll,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingType {
    Text,
    /// Stored encrypted (DPAPI), shown as dots.
    Secret,
    Toggle,
    Choice(Vec<String>),
    /// A folder of its own: not the one of another account, nor inside of it.
    Folder,
    /// A button: sends `action` with the setting's key (Sign in, Sign out...).
    Button,
}

#[derive(Clone, Debug)]
pub struct SettingDef {
    pub key: String,
    pub label: String,
    pub ty: SettingType,
    pub default: String,
    pub help: String,
    /// Folders: which one to propose, and the button that needs it.
    pub suggest: String,
    pub ask: String,
}

#[derive(Clone, Debug)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// An optional guide in the plugin's source repository; checked again before it opens.
    pub guide: String,
    pub kind: Kind,
    pub entry: String,
    /// Other files it needs, for the plugin store (repos.rs).
    pub files: Vec<String>,
    pub api: u32,
    pub glyph: char,
    /// `provides=`: the capabilities it may declare (lower case). Empty: unknown, so it is
    /// started wherever any capability is needed.
    pub provides: Vec<String>,
    /// The user can add more accounts.
    pub multiple: bool,
    /// `schemes=`: besides web pages, `open_url` takes addresses of these types ("ms-phone").
    pub schemes: Vec<String>,
    pub settings: Vec<SettingDef>,
}

impl Manifest {
    /// Might the plugin provide `cap`? (Only `initialize` says for sure.)
    pub fn may_provide(&self, cap: &str) -> bool {
        self.provides.is_empty() || self.provides.iter().any(|p| p == cap)
    }
}

pub const API_VERSION: u32 = 1;

/// The addresses of an app ("ms-phone:"), and never a type that runs what is in the address.
fn valid_scheme(s: &str) -> bool {
    const NEVER: [&str; 8] = ["file", "javascript", "vbscript", "data", "shell", "ms-msdt", "search-ms", "ms-officecmd"];
    s.len() > 1 && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) && !NEVER.contains(&s)
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn parse(text: &str) -> Result<Manifest, String> {
    let mut m = Manifest {
        id: String::new(),
        name: String::new(),
        version: "0.0.0".into(),
        author: String::new(),
        description: String::new(),
        guide: String::new(),
        kind: Kind::Exe,
        entry: String::new(),
        files: vec![],
        api: 1,
        glyph: '\u{E74C}',
        provides: vec![],
        multiple: false,
        schemes: vec![],
        settings: vec![],
    };
    let mut section = String::new();
    let mut kind_seen = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            if section == "setting" {
                m.settings.push(SettingDef { key: String::new(), label: String::new(), ty: SettingType::Text, default: String::new(), help: String::new(), suggest: String::new(), ask: String::new() });
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_string());
        match section.as_str() {
            "plugin" => match k.as_str() {
                "id" => m.id = v,
                "name" => m.name = v,
                "version" => m.version = v,
                "author" => m.author = v,
                "description" => m.description = crate::i18n::of(&v),
                "guide" => m.guide = v,
                "kind" => {
                    kind_seen = true;
                    m.kind = match v.to_ascii_lowercase().as_str() {
                        "dll" => Kind::Dll,
                        "exe" => Kind::Exe,
                        other => return Err(tf!("unknown kind '{0}' (dll or exe)", other)),
                    }
                }
                "entry" => m.entry = v,
                "files" => m.files = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                "provides" => m.provides = v.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect(),
                "multiple" => m.multiple = matches!(v.to_ascii_lowercase().as_str(), "yes" | "1" | "true"),
                "schemes" => m.schemes = v.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| valid_scheme(x)).collect(),
                "api" => m.api = v.parse().unwrap_or(0),
                "glyph" => {
                    if let Some(c) = u32::from_str_radix(v.trim_start_matches("0x").trim_start_matches("U+"), 16).ok().and_then(char::from_u32) {
                        m.glyph = c;
                    }
                }
                _ => {}
            },
            "setting" => {
                let s = m.settings.last_mut().unwrap();
                match k.as_str() {
                    "key" => s.key = v,
                    "label" => s.label = crate::i18n::of(&v),
                    "default" => s.default = v,
                    "help" => s.help = crate::i18n::of(&v),
                    "suggest" => s.suggest = v,
                    "ask" => s.ask = v,
                    "choices" => s.ty = SettingType::Choice(v.split('|').map(|x| x.trim().to_string()).collect()),
                    "type" => {
                        s.ty = match v.to_ascii_lowercase().as_str() {
                            "secret" | "password" => SettingType::Secret,
                            "toggle" | "bool" => SettingType::Toggle,
                            "button" => SettingType::Button,
                            "folder" => SettingType::Folder,
                            "choice" => match &s.ty {
                                SettingType::Choice(c) => SettingType::Choice(c.clone()),
                                _ => SettingType::Choice(vec![]),
                            },
                            _ => SettingType::Text,
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if !valid_id(&m.id) {
        return Err(tf!("missing or bad id '{0}'", m.id));
    }
    if !kind_seen {
        return Err(tr!("missing kind (dll or exe)").into());
    }
    if m.entry.is_empty() || m.entry.contains(['/', '\\', ':']) {
        return Err(tr!("missing or bad entry (a file name in the plugin folder)").into());
    }
    if m.api == 0 || m.api > API_VERSION {
        return Err(tf!("needs plugin API {0} (this Rusty Explorer has {1})", m.api, API_VERSION));
    }
    if m.name.is_empty() {
        m.name = m.id.clone();
    }
    m.settings.retain(|s| !s.key.is_empty());
    for s in &mut m.settings {
        if s.label.is_empty() {
            s.label = s.key.clone();
        }
    }
    Ok(m)
}

/// Semver-ish comparison of plugin versions (pre-releases sort before the release).
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |v: &str| {
        let (core, pre) = v.trim().trim_start_matches('v').split_once('-').map(|(c, p)| (c.to_string(), Some(p.to_string()))).unwrap_or((v.trim().trim_start_matches('v').to_string(), None));
        let nums: Vec<u64> = core.split('.').map(|x| x.parse().unwrap_or(0)).collect();
        (nums, pre)
    };
    let (na, pa) = split(a);
    let (nb, pb) = split(b);
    for i in 0..na.len().max(nb.len()) {
        let (x, y) = (na.get(i).copied().unwrap_or(0), nb.get(i).copied().unwrap_or(0));
        if x != y {
            return x.cmp(&y);
        }
    }
    match (pa, pb) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(x), Some(y)) => x.cmp(&y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_manifest() {
        let m = parse(
            "[plugin]\nid=gcal\nname=Google Calendar\nversion=0.1.0\nkind=exe\nentry=gcal.exe\napi=1\nprovides=Calendar, \nglyph=E787\n\n\
             [setting]\nkey=client_id\nlabel=Client ID\n\n[setting]\nkey=client_secret\ntype=secret\n\n\
             [setting]\nkey=signin\nlabel=Sign in\ntype=button\n\n[setting]\nkey=range\ntype=choice\nchoices=1 month|3 months\n",
        )
        .unwrap();
        assert_eq!(m.id, "gcal");
        assert_eq!(m.kind, Kind::Exe);
        assert_eq!(m.glyph, '\u{E787}');
        assert!(m.may_provide("calendar") && !m.may_provide("columns"));
        assert!(parse("[plugin]\nid=x\nkind=exe\nentry=x.exe\n").unwrap().may_provide("columns"), "no provides= means maybe");
        assert_eq!(m.settings.len(), 4);
        assert_eq!(m.settings[1].ty, SettingType::Secret);
        assert_eq!(m.settings[1].label, "client_secret");
        assert_eq!(m.settings[3].ty, SettingType::Choice(vec!["1 month".into(), "3 months".into()]));
        assert!(parse("[plugin]\nid=x\nentry=x.exe\n").is_err(), "kind is required");
        assert!(parse("[plugin]\nid=../x\nkind=exe\nentry=x.exe\n").is_err());
        assert!(parse("[plugin]\nid=x\nkind=exe\nentry=..\\x.exe\n").is_err());
        assert!(parse("[plugin]\nid=x\nkind=exe\nentry=x.exe\napi=9\n").is_err());
    }

    #[test]
    fn versions() {
        use std::cmp::Ordering::*;
        assert_eq!(version_cmp("0.2.0", "0.10.0"), Less);
        assert_eq!(version_cmp("1.0.0-alpha", "1.0.0"), Less);
        assert_eq!(version_cmp("v1.2", "1.2.0"), Equal);
    }
}
