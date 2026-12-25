//! What the file dialog proxy (this DLL, inside the app) and the picker (`rusty-explorer.exe
//! --pick`) say to each other. Shared by both crates (rusty-explorer includes this file).
//!
//! Every message is a WM_COPYDATA sent with SendMessage: `dwData` is one of the codes below and
//! the data is UTF-16 text, one record per line, fields separated by tabs (escaped with `esc`).
//! The request (what the app asked for) is the same text in a file given on the command line:
//! `rusty-explorer.exe --pick <request file> <proxy window>`.
#![allow(dead_code)]

// ---- picker -> proxy ----
/// `hwnd <picker window>`. The picker is up.
pub const READY: usize = 1;
/// The user pressed Open/Save. `path <p>` (one per selected item), `type <1-based>`,
/// `name <file name box>`, `folder <current>`. Answer 1 = close the picker, 0 = stay
/// (an OnFileOk handler refused).
pub const OK: usize = 2;
/// The user cancelled (Cancel, Escape, closing the window).
pub const CANCEL: usize = 3;
/// `folder <path>`: about to show this folder. Answer 1 = go on, 0 = an OnFolderChanging handler
/// refused. Followed by FOLDER_DONE once it is shown.
pub const FOLDER: usize = 4;
pub const FOLDER_DONE: usize = 5;
/// `path <p>`...: the selection changed.
pub const SELECTION: usize = 6;
/// `type <1-based>`: the file type changed.
pub const TYPE: usize = 7;
/// `button <ctl>` | `check <ctl> <0/1>` | `item <ctl> <item>` | `activating <ctl>` |
/// `edit <ctl> <text>`: a custom control was used.
pub const CONTROL: usize = 8;
/// `path <p>`: in save mode, this file exists. Answer 0 = default (ask if the app wants a
/// prompt), 1 = accept, 2 = refuse.
pub const OVERWRITE: usize = 9;
/// `name <text>`: the file name box changed (so GetFileName is current in callbacks).
pub const NAME: usize = 10;

// ---- proxy -> picker ----
/// `name <text>`
pub const SET_NAME: usize = 101;
/// `folder <path>`
pub const SET_FOLDER: usize = 102;
/// Close the picker; the app called IFileDialog::Close.
pub const CLOSE: usize = 103;
/// The custom controls changed: the full control list again (see `ctl`/`item` records).
pub const CONTROLS: usize = 104;
/// `type <1-based>`
pub const SET_TYPE: usize = 105;

/// Escape a field: `\` `\t` `\n` `\r`.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            _ => o.push(c),
        }
    }
    o
}

pub fn unesc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some(x) => o.push(x),
                None => {}
            }
        } else {
            o.push(c);
        }
    }
    o
}

/// Records to text.
pub fn encode(recs: &[Vec<String>]) -> String {
    recs.iter().map(|r| r.iter().map(|f| esc(f)).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n")
}

/// Text to records (empty lines skipped).
pub fn decode(s: &str) -> Vec<Vec<String>> {
    s.split('\n').filter(|l| !l.is_empty()).map(|l| l.split('\t').map(unesc).collect()).collect()
}

/// A record: `rec(&["name", "x.txt"])`.
pub fn rec(f: &[&str]) -> Vec<String> {
    f.iter().map(|s| s.to_string()).collect()
}

/// First value of the records named `key`.
pub fn get<'a>(recs: &'a [Vec<String>], key: &str) -> Option<&'a str> {
    recs.iter().find(|r| r.first().map(|k| k == key).unwrap_or(false)).and_then(|r| r.get(1)).map(|s| s.as_str())
}

/// All second fields of the records named `key`.
pub fn all<'a>(recs: &'a [Vec<String>], key: &str) -> Vec<&'a str> {
    recs.iter().filter(|r| r.first().map(|k| k == key).unwrap_or(false)).filter_map(|r| r.get(1)).map(|s| s.as_str()).collect()
}

// ---- the dialog options the picker understands (FILEOPENDIALOGOPTIONS) ----
pub const FOS_OVERWRITEPROMPT: u32 = 0x2;
pub const FOS_STRICTFILETYPES: u32 = 0x4;
pub const FOS_PICKFOLDERS: u32 = 0x20;
pub const FOS_NOVALIDATE: u32 = 0x100;
pub const FOS_ALLOWMULTISELECT: u32 = 0x200;
pub const FOS_PATHMUSTEXIST: u32 = 0x800;
pub const FOS_FILEMUSTEXIST: u32 = 0x1000;
pub const FOS_CREATEPROMPT: u32 = 0x2000;
pub const FOS_FORCESHOWHIDDEN: u32 = 0x1000_0000;

/// Custom control kinds (IFileDialogCustomize), as written in `ctl` records:
/// `ctl <id> <kind> <label> <state> <checked/text> <group label>`
/// where state is CDCS_* (1 enabled, 2 visible, 4 enabled-visible...) and
/// `item <ctl> <item> <label> <state> <selected 0/1>`.
pub const KINDS: [&str; 9] = ["menu", "push", "combo", "radio", "check", "edit", "sep", "text", "opendrop"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let recs = vec![rec(&["filter", "Text (*.txt)", "*.txt;*.log"]), rec(&["name", "a\tb\\c\nd"]), rec(&["path", ""])];
        let text = encode(&recs);
        assert!(!text.contains("\t\t") || text.contains("path\t"));
        assert_eq!(decode(&text), recs);
        assert_eq!(get(&recs, "name"), Some("a\tb\\c\nd"));
        assert_eq!(all(&recs, "filter"), vec!["Text (*.txt)"]);
    }
}
