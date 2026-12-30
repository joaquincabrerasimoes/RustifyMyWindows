//! What Phone Link gives Windows' Start menu to show beside it: an Adaptive Card in a file of the app's
//! own folder. It is read, never written, and nothing in it goes to a log (names, messages).
//!
//! The card of an iPhone and the one of an Android phone differ, and may change with the app: nothing
//! here depends on where a thing is, only on what it is (a row is something with a link and a text).
use crate::json::Json;

/// The only addresses taken from the card.
const SCHEME: &str = "ms-phone:";

#[derive(Default, Debug, PartialEq)]
pub struct Card {
    pub name: String,
    /// The wallpaper, and the phone around it.
    pub picture: Option<String>,
    pub frame: Option<String>,
    /// What a click on the phone opens.
    pub url: String,
    pub signs: Vec<Sign>,
    pub sections: Vec<Section>,
}
/// Connected, Bluetooth, battery...
#[derive(Default, Debug, PartialEq)]
pub struct Sign {
    pub picture: String,
    pub text: String,
    pub tip: String,
}
#[derive(Default, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub rows: Vec<Row>,
}
#[derive(Default, Debug, PartialEq)]
pub struct Row {
    pub title: String,
    pub detail: String,
    pub picture: Option<String>,
    /// A person: a circle.
    pub round: bool,
    /// A small symbol in one color, not a picture.
    pub symbol: bool,
    pub url: String,
}

pub fn read(j: &Json) -> Card {
    let mut c = Card::default();
    walk(j.at("body"), &mut c, 0);
    c.sections.retain(|s| !s.rows.is_empty());
    c
}

fn kind(j: &Json) -> &str {
    j.str("type").unwrap_or("")
}
/// What is inside of an element.
fn inside(j: &Json) -> impl Iterator<Item = &Json> {
    ["items", "columns", "images"].into_iter().flat_map(|k| j.at(k).arr())
}
fn all<'a>(j: &'a Json, ty: &str, out: &mut Vec<&'a Json>, depth: u32) {
    if kind(j) == ty {
        out.push(j);
    }
    if depth < 24 {
        inside(j).for_each(|x| all(x, ty, out, depth + 1));
    }
}
fn text(j: &Json) -> String {
    j.str("text").unwrap_or("").trim().to_string()
}
fn data(j: &Json) -> Option<String> {
    j.str("url").filter(|u| u.starts_with("data:image/")).map(str::to_string)
}
fn is(j: &Json, key: &str, value: &str) -> bool {
    j.str(key).is_some_and(|v| v.eq_ignore_ascii_case(value))
}
/// "32px"
fn pixels(j: &Json) -> u32 {
    j.str("width").and_then(|w| w.trim_end_matches("px").parse().ok()).unwrap_or(0)
}

fn walk(j: &Json, c: &mut Card, depth: u32) {
    if depth > 24 {
        return;
    }
    for x in j.arr() {
        element(x, c, depth);
    }
}
fn element(j: &Json, c: &mut Card, depth: u32) {
    if depth > 24 {
        return;
    }
    let url = j.at("selectAction").str("url").filter(|u| u.to_ascii_lowercase().starts_with(SCHEME)).unwrap_or("");
    match kind(j) {
        "ImageSet" => {
            let mut pics = j.at("images").arr().iter().filter_map(data);
            (c.picture, c.frame) = (pics.next(), pics.next());
            return;
        }
        "TextBlock" => {
            let t = text(j);
            if t.is_empty() {
            } else if is(j, "style", "heading") {
                c.sections.push(Section { title: t, rows: vec![] });
            } else if c.name.is_empty() && is(j, "weight", "bolder") {
                c.name = t;
            } else if let Some(s) = c.signs.last_mut().filter(|s| s.text.is_empty() && c.sections.is_empty()) {
                // beside the battery: how much it has
                s.text = t;
            }
            return;
        }
        "Image" => {
            let tip = j.str("tooltip").or(j.str("altText")).unwrap_or("").trim().to_string();
            if let Some(picture) = data(j).filter(|_| c.sections.is_empty()) {
                c.signs.push(Sign { picture, text: String::new(), tip });
            }
            return;
        }
        _ => {}
    }
    if !url.is_empty() {
        let (mut sets, mut pics, mut texts) = (vec![], vec![], vec![]);
        all(j, "ImageSet", &mut sets, 0);
        if !sets.is_empty() {
            c.url = url.to_string();
        } else {
            all(j, "Image", &mut pics, 0);
            all(j, "TextBlock", &mut texts, 0);
            let mut lines = texts.into_iter().map(text).filter(|t| !t.is_empty());
            if let Some(title) = lines.next() {
                let pic = pics.first();
                if c.sections.is_empty() {
                    c.sections.push(Section::default());
                }
                let row = Row {
                    title,
                    detail: lines.collect::<Vec<_>>().join(" \u{B7} "),
                    picture: pic.and_then(|p| data(p)),
                    round: pic.is_some_and(|p| is(p, "style", "person")),
                    symbol: pic.is_some_and(|p| (1..=20).contains(&pixels(p))),
                    url: url.to_string(),
                };
                if let Some(s) = c.sections.last_mut() {
                    s.rows.push(row);
                }
                return;
            }
        }
    }
    inside(j).for_each(|x| element(x, c, depth + 1));
}
