//! Live notifications of a plugin (docs/live-notifications.md): a card that stays on the screen while
//! something is going on.
//!
//! ```ignore
//! host.live(Live::new("backup", "Backing up").text("Photos").progress(0.4).button("stop", "Stop"));
//! host.live_end("backup");
//! ```
//! What the user does comes as the notification `live.event`: read it with [`LiveEvent::read`].
#![allow(dead_code)]

use crate::json::Json;
use crate::rpc::Host;

pub struct Live {
    head: Json,
    buttons: Vec<Json>,
}
impl Live {
    /// Showing one with the same id again changes it.
    pub fn new(id: &str, title: &str) -> Live {
        Live { head: Json::obj(vec![("id", id.into()), ("title", title.into())]), buttons: vec![] }
    }
    fn with(mut self, key: &str, v: Json) -> Live {
        self.head.set(key, v);
        self
    }
    /// Cards of one kind share the place the user gave one of them (else it is the id).
    pub fn kind(self, kind: &str) -> Live {
        self.with("kind", kind.into())
    }
    pub fn text(self, text: &str) -> Live {
        self.with("text", text.into())
    }
    /// Large, at the right: "42%".
    pub fn value(self, text: &str) -> Live {
        self.with("value", text.into())
    }
    /// Count down these seconds, instead of a value.
    pub fn until(self, secs: f64) -> Live {
        self.with("until", secs.into())
    }
    /// Count up, from these seconds.
    pub fn since(self, secs: f64) -> Live {
        self.with("since", secs.into())
    }
    /// Code point in Segoe Fluent Icons ("E896").
    pub fn glyph(self, hex: &str) -> Live {
        self.with("glyph", hex.into())
    }
    /// A PNG or JPEG as "data:image/png;base64,...", instead of the glyph.
    pub fn picture(self, data: &str) -> Live {
        self.with("picture", data.into())
    }
    /// Of the icon and the bar: "#RRGGBB".
    pub fn color(self, rgb: &str) -> Live {
        self.with("color", rgb.into())
    }
    /// 0 to 1.
    pub fn progress(self, v: f64) -> Live {
        self.with("progress", v.into())
    }
    /// It is going on, nobody knows for how long.
    pub fn busy(self) -> Live {
        self.with("busy", true.into())
    }
    /// Up to three.
    pub fn button(mut self, id: &str, label: &str) -> Live {
        self.buttons.push(Json::obj(vec![("id", id.into()), ("label", label.into())]));
        self
    }
    /// A web page that a click on the card opens.
    pub fn open(self, url: &str) -> Live {
        self.with("open", url.into())
    }
    /// It goes away by itself after these minutes, unless it is shown again.
    pub fn minutes(self, n: f64) -> Live {
        self.with("minutes", n.into())
    }
    fn json(mut self) -> Json {
        self.head.set("buttons", Json::Arr(self.buttons));
        self.head
    }
}

/// What the user did with a card.
#[derive(Clone, Debug)]
pub enum LiveEvent {
    Click(String),
    /// The card, and the button.
    Button(String, String),
    /// It isn't shown again until it has ended.
    Dismiss(String),
}
impl LiveEvent {
    pub fn read(p: &Json) -> Option<LiveEvent> {
        let id = p.str("id")?.to_string();
        Some(match p.str("event")? {
            "click" => LiveEvent::Click(id),
            "button" => LiveEvent::Button(id, p.str("button")?.to_string()),
            "dismiss" => LiveEvent::Dismiss(id),
            _ => return None,
        })
    }
}

impl Host {
    /// Show a live notification, or change the one with its id.
    pub fn live(&self, l: Live) {
        self.notify("live.show", l.json());
    }
    pub fn live_end(&self, id: &str) {
        self.notify("live.end", Json::obj(vec![("id", id.into())]));
    }
}
