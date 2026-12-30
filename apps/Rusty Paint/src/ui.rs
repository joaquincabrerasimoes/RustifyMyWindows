//! The window: tools, commands and files. draw.rs paints it.

use crate::dialog::*;
use crate::doc::*;
use crate::files::{self, Format, Loaded, Recovery, Stamp};
use crate::gui::*;
use crate::ops::Turn;
use crate::pix::*;
use crate::shape::{self, Nib, Shape, Stroke, Style};
use crate::text::{Edit, TextDraft};
use crate::view::{handles, View};
use crate::wic::{self, Source};
use crate::win::{self, Clip};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const CLASS: &str = "RustyPaint";
pub const DATA: &str = "RustyPaint";
const BLACK: Px = [0, 0, 0, 255];
const TIMER_SAVE: usize = 1;
static RELEASING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Lasso,
    Pencil,
    Brush,
    Eraser,
    Fill,
    Picker,
    Text,
    Hand,
    Line,
    Arrow,
    Curve,
    Rect,
    RoundRect,
    Ellipse,
    Polygon,
}

/// Name and what it does, shown in the status bar.
pub const TOOLS: &[(Tool, &str, &str)] = &[
    (Tool::Select, "Select", "Drag to select a rectangle. Drag inside it to move it, with Ctrl to leave a copy"),
    (Tool::Lasso, "Free-form select", "Draw around what you want to select"),
    (Tool::Pencil, "Pencil", "Hard edges. The right button draws with color 2"),
    (Tool::Brush, "Brush", "Smooth edges. A pen's pressure changes the width"),
    (Tool::Eraser, "Eraser", "Erases to transparent, or to color 2 on a background without transparency"),
    (Tool::Fill, "Fill", "Fills the area of similar color under the mouse"),
    (Tool::Picker, "Color picker", "Takes a color from the picture"),
    (Tool::Text, "Text", "Click where the text starts. Esc or a click outside places it"),
    (Tool::Hand, "Zoom and pan", "Click to zoom in, right click to zoom out, drag to move around"),
    (Tool::Line, "Line", "Drag from end to end. Shift keeps it straight"),
    (Tool::Arrow, "Arrow", "Drag to where it points"),
    (Tool::Curve, "Curve", "Drag a line, then drag twice to bend it"),
    (Tool::Rect, "Rectangle", "Shift makes a square"),
    (Tool::RoundRect, "Rounded rectangle", "Shift makes a square"),
    (Tool::Ellipse, "Ellipse", "Shift makes a circle"),
    (Tool::Polygon, "Polygon", "Drag the first side, then click the corners. Double-click or Enter closes it"),
];

impl Tool {
    pub fn shape(self) -> Option<Shape> {
        Some(match self {
            Tool::Line => Shape::Line,
            Tool::Arrow => Shape::Arrow,
            Tool::Curve => Shape::Curve,
            Tool::Rect => Shape::Rect,
            Tool::RoundRect => Shape::RoundRect,
            Tool::Ellipse => Shape::Ellipse,
            Tool::Polygon => Shape::Polygon,
            _ => return None,
        })
    }
    pub fn selects(self) -> bool {
        matches!(self, Tool::Select | Tool::Lasso)
    }
    /// Which of the kept sizes it uses.
    pub fn size_slot(self) -> Option<usize> {
        match self {
            Tool::Pencil => Some(0),
            Tool::Brush => Some(1),
            Tool::Eraser => Some(2),
            Tool::Text => Some(4),
            t => t.shape().map(|_| 3),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    New,
    Open,
    Save,
    SaveAs,
    Print,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    Deselect,
    Crop,
    Resize,
    Canvas,
    TurnRight,
    TurnLeft,
    TurnHalf,
    FlipH,
    FlipV,
    Invert,
    AddLayer,
    Duplicate,
    DeleteLayer,
    LayerUp,
    LayerDown,
    MergeDown,
    Flatten,
    Rename,
    Background,
    ShowLayer,
    ZoomIn,
    ZoomOut,
    Zoom100,
    ZoomFit,
    Rulers,
    Grid,
    LayerPanel,
    FullScreen,
    About,
}

/// The menus: name, and (command, label, shortcut) rows; None is a line between groups.
type Row = Option<(Cmd, &'static str, &'static str)>;
pub const MENUS: &[(&str, &[Row])] = &[
    (
        "File",
        &[
            Some((Cmd::New, "New...", "Ctrl+N")),
            Some((Cmd::Open, "Open...", "Ctrl+O")),
            Some((Cmd::Save, "Save", "Ctrl+S")),
            Some((Cmd::SaveAs, "Save as...", "Ctrl+Shift+S")),
            None,
            Some((Cmd::Print, "Print...", "Ctrl+P")),
            None,
            Some((Cmd::About, "About Rusty Paint", "")),
            Some((Cmd::Exit, "Exit", "Alt+F4")),
        ],
    ),
    (
        "Edit",
        &[
            Some((Cmd::Undo, "Undo", "Ctrl+Z")),
            Some((Cmd::Redo, "Redo", "Ctrl+Y")),
            None,
            Some((Cmd::Cut, "Cut", "Ctrl+X")),
            Some((Cmd::Copy, "Copy", "Ctrl+C")),
            Some((Cmd::Paste, "Paste", "Ctrl+V")),
            Some((Cmd::Delete, "Delete", "Del")),
            None,
            Some((Cmd::SelectAll, "Select all", "Ctrl+A")),
            Some((Cmd::Deselect, "Deselect", "Esc")),
        ],
    ),
    (
        "Picture",
        &[
            Some((Cmd::Crop, "Crop to selection", "Ctrl+Shift+X")),
            Some((Cmd::Resize, "Resize and skew...", "Ctrl+W")),
            Some((Cmd::Canvas, "Canvas size...", "Ctrl+E")),
            None,
            Some((Cmd::TurnRight, "Rotate right", "Ctrl+Right")),
            Some((Cmd::TurnLeft, "Rotate left", "Ctrl+Left")),
            Some((Cmd::TurnHalf, "Rotate 180\u{b0}", "")),
            Some((Cmd::FlipH, "Flip horizontally", "")),
            Some((Cmd::FlipV, "Flip vertically", "")),
            None,
            Some((Cmd::Invert, "Invert colors of this layer", "Ctrl+Shift+I")),
        ],
    ),
    (
        "Layer",
        &[
            Some((Cmd::AddLayer, "Add layer", "Ctrl+Shift+N")),
            Some((Cmd::Duplicate, "Duplicate layer", "Ctrl+J")),
            Some((Cmd::DeleteLayer, "Delete layer", "")),
            Some((Cmd::Rename, "Rename...", "F2")),
            Some((Cmd::ShowLayer, "Show", "")),
            None,
            Some((Cmd::LayerUp, "Move up", "Alt+Up")),
            Some((Cmd::LayerDown, "Move down", "Alt+Down")),
            None,
            Some((Cmd::MergeDown, "Merge with the one below", "Ctrl+M")),
            Some((Cmd::Flatten, "Merge all layers", "")),
            None,
            Some((Cmd::Background, "Allow transparency", "")),
        ],
    ),
    (
        "View",
        &[
            Some((Cmd::ZoomIn, "Zoom in", "Ctrl+Page Up")),
            Some((Cmd::ZoomOut, "Zoom out", "Ctrl+Page Down")),
            Some((Cmd::Zoom100, "100%", "Ctrl+0")),
            Some((Cmd::ZoomFit, "Fit the window", "Ctrl+9")),
            None,
            Some((Cmd::Rulers, "Rulers", "Ctrl+R")),
            Some((Cmd::Grid, "Gridlines", "Ctrl+G")),
            Some((Cmd::LayerPanel, "Layers", "Ctrl+L")),
            Some((Cmd::FullScreen, "Full screen", "F11")),
        ],
    ),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Opt {
    Outline,
    Fill,
    Transparent,
    Bold,
    Italic,
    TextBack,
}

/// A clickable part of the window.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Menu(usize),
    Cmd(Cmd),
    Tool(Tool),
    /// Colour 1 or 2.
    Slot(usize),
    Palette(usize),
    Recent(usize),
    EditColor,
    Size,
    Tolerance,
    Check(Opt),
    Font,
    Layer(usize),
    Eye(usize),
    LayerList,
    Opacity,
    BlendMode,
    Zoom,
    ScrollV,
    ScrollH,
    Canvas,
    /// Dragging changes the canvas size: 0 right, 1 bottom, 2 corner.
    Edge(usize),
    PopItem(usize),
    PopBack,
    Button(usize),
    Field(usize),
    DlgCheck(usize),
    Shade,
    Hue,
    Alpha,
    DlgBack,
}

#[derive(Clone)]
pub enum Pick {
    Cmd(Cmd),
    Font(String),
    Blend(Blend),
}
pub struct Item {
    pub label: String,
    pub keys: &'static str,
    pub on: bool,
    pub checked: bool,
    /// None: a line between groups.
    pub pick: Option<Pick>,
}
pub struct Popup {
    pub x: i32,
    pub y: i32,
    pub items: Vec<Item>,
    pub scroll: usize,
    /// The menu it belongs to.
    pub menu: Option<usize>,
}

/// What the mouse is doing while a button is held.
pub enum Drag {
    None,
    Press(Hit),
    Slider(Hit),
    Stroke(Box<Stroke>),
    Shape { kind: Shape, from: (f32, f32), style: Style },
    /// The bend of a curve, or the next corner of a polygon.
    Point(Vec<(f32, f32)>),
    Marquee((i32, i32)),
    Lasso(Vec<(f32, f32)>),
    Move { grab: (i32, i32), from: Rect, copy: bool, moved: bool },
    SizeSel { handle: usize, from: Rect },
    /// Side, the new size, and how far from the edge it was grabbed.
    Edge(usize, (i32, i32), (i32, i32)),
    Pan { grab: (i32, i32), scroll: (i32, i32), moved: bool, button: usize },
    Bar { vertical: bool, grab: i32, from: i32 },
    Layer { from: usize, to: usize, y: i32 },
    TextSelect,
    TextMove((i32, i32), (i32, i32)),
}

pub enum Done {
    Opened(PathBuf, Result<Loaded, String>),
    Picked(Result<Option<PathBuf>, String>),
    PickedSave(Result<Option<(PathBuf, usize)>, String>),
    Saved { path: PathBuf, format: Format, rev: u64, flat: bool, r: Result<Stamp, String> },
    Pasted(Result<Bitmap, String>),
    Print(bool),
}

pub const PALETTE: [Px; 20] = {
    const fn c(v: u32) -> Px {
        [v as u8, (v >> 8) as u8, (v >> 16) as u8, 255]
    }
    [
        c(0x000000), c(0x7F7F7F), c(0x880015), c(0xED1C24), c(0xFF7F27), c(0xFFF200), c(0x22B14C), c(0x00A2E8), c(0x3F48CC), c(0xA349A4),
        c(0xFFFFFF), c(0xC3C3C3), c(0xB97A57), c(0xFFAEC9), c(0xFFC90E), c(0xEFE4B0), c(0xB5E61D), c(0x99D9EA), c(0x7092BE), c(0xC8BFE7),
    ]
};

pub struct TextStyle {
    pub face: String,
    pub bold: bool,
    pub italic: bool,
    pub back: bool,
}

pub struct Ui {
    pub look: Look,
    pub hwnd: HWND,
    pub ed: Editor,
    pub view: View,
    pub path: Option<PathBuf>,
    pub format: Option<Format>,
    /// What saving over the open file would lose (asked once).
    lost: Vec<String>,
    stamp: Stamp,
    /// The content that was saved without its layers.
    flat_rev: Option<u64>,
    /// Formats whose limits were accepted for this picture.
    accepted: Vec<Format>,

    pub tool: Tool,
    before_picker: Tool,
    pub colors: [Px; 2],
    pub slot: usize,
    pub recent: Vec<Px>,
    pub sizes: [i32; 5],
    pub tolerance: i32,
    pub outline: bool,
    pub fill: bool,
    pub transparent: bool,
    pub text: TextStyle,
    pub fonts: Vec<String>,
    pub rulers: bool,
    pub panel: bool,
    pub layer_scroll: usize,
    pub full: Option<(isize, RECT)>,

    pub hits: Vec<(RECT, Hit)>,
    pub hover: Option<Hit>,
    pub mouse: (i32, i32),
    pub drag: Drag,
    button: usize,
    pressure: Option<f32>,
    pen_eraser: bool,
    last_click: Option<(Instant, i32, i32)>,
    surrogate: u16,
    eat: bool,
    /// A remark for the status bar, until the next click.
    pub note: &'static str,
    /// A finger's or touchpad's part of a wheel step.
    wheel: i32,
    pub popup: Option<Popup>,
    pub dialog: Option<Dialog>,
    /// What runs in the background, by name; commands wait for it.
    pub busy: Option<&'static str>,
    after: Option<After>,
    title: String,
    jobs: (Sender<Done>, Receiver<Done>),
    start: Option<PathBuf>,

    recovery: Option<Recovery>,
    copy_job: Option<std::thread::JoinHandle<()>>,
    copied_rev: u64,
    copied_at: Instant,
}

fn history_limit() -> usize {
    ((win::physical_memory() / 4) as usize).clamp(256 << 20, 4 << 30)
}

fn valid_color(s: &str) -> Option<Px> {
    let v = u32::from_str_radix(s, 16).ok().filter(|_| s.len() == 8)?;
    Some(v.to_le_bytes())
}

impl Ui {
    pub fn new(start: Option<PathBuf>) -> Ui {
        let mut ui = Ui {
            look: Look::new(),
            hwnd: 0,
            ed: Editor::new(State::new(920, 580, WHITE), history_limit()),
            view: View::new(),
            path: None,
            format: None,
            lost: Vec::new(),
            stamp: None,
            flat_rev: None,
            accepted: Vec::new(),
            tool: Tool::Brush,
            before_picker: Tool::Brush,
            colors: [BLACK, WHITE],
            slot: 0,
            recent: Vec::new(),
            sizes: [1, 5, 16, 3, 32],
            tolerance: 12,
            outline: true,
            fill: false,
            transparent: false,
            text: TextStyle { face: "Segoe UI".into(), bold: false, italic: false, back: false },
            fonts: Vec::new(),
            rulers: false,
            panel: true,
            layer_scroll: 0,
            full: None,
            hits: Vec::new(),
            hover: None,
            mouse: (-1, -1),
            drag: Drag::None,
            button: 0,
            pressure: None,
            pen_eraser: false,
            last_click: None,
            surrogate: 0,
            eat: false,
            note: "",
            wheel: 0,
            popup: None,
            dialog: None,
            busy: None,
            after: None,
            title: String::new(),
            jobs: channel(),
            start,
            recovery: None,
            copy_job: None,
            copied_rev: 0,
            copied_at: Instant::now(),
        };
        ui.view.back = [0; 4];
        ui
    }

    pub fn load_settings(&mut self) {
        for (k, v) in load_settings(DATA) {
            let on = v == "1";
            match k.as_str() {
                "color1" => self.colors[0] = valid_color(&v).unwrap_or(BLACK),
                "color2" => self.colors[1] = valid_color(&v).unwrap_or(WHITE),
                "recent" => self.recent = v.split(',').filter_map(valid_color).take(10).collect(),
                "sizes" => {
                    for (s, v) in self.sizes.iter_mut().zip(v.split(',').filter_map(|v| v.parse::<i32>().ok())) {
                        *s = v.clamp(1, MAX_SIZE);
                    }
                }
                "tolerance" => self.tolerance = v.parse().unwrap_or(12).clamp(0, 100),
                "outline" => self.outline = on,
                "fill" => self.fill = on,
                "transparent" => self.transparent = on,
                "font" if !v.is_empty() => self.text.face = v,
                "rulers" => self.rulers = on,
                "grid" => self.view.grid = on,
                "layers" => self.panel = on,
                _ => {}
            }
        }
    }
    fn save_settings(&self) {
        // a test or a screenshot
        if self.hwnd == 0 {
            return;
        }
        let hex = |c: Px| format!("{:08x}", u32::from_le_bytes(c));
        let on = |b: bool| (b as i32).to_string();
        save_settings(
            DATA,
            &[
                ("color1", hex(self.colors[0])),
                ("color2", hex(self.colors[1])),
                ("recent", self.recent.iter().map(|c| hex(*c)).collect::<Vec<_>>().join(",")),
                ("sizes", self.sizes.map(|s| s.to_string()).join(",")),
                ("tolerance", self.tolerance.to_string()),
                ("outline", on(self.outline)),
                ("fill", on(self.fill)),
                ("transparent", on(self.transparent)),
                ("font", self.text.face.clone()),
                ("rulers", on(self.rulers)),
                ("grid", on(self.view.grid)),
                ("layers", on(self.panel)),
            ],
        );
    }

    pub fn redraw(&self) {
        // window 0 would be the whole screen
        if self.hwnd != 0 {
            redraw(self.hwnd);
        }
    }
    fn capture(&self, on: bool) {
        if self.hwnd != 0 {
            // letting go sends WM_CAPTURECHANGED at once
            RELEASING.store(!on, Ordering::Relaxed);
            capture_mouse(self.hwnd, on);
            RELEASING.store(false, Ordering::Relaxed);
        }
    }

    // ---- state shared by the tools ----

    pub fn bg(&self) -> Px {
        self.colors[1]
    }
    fn key(&self) -> Option<Px> {
        self.transparent.then_some(self.colors[1])
    }
    pub fn size(&self) -> i32 {
        self.tool.size_slot().map_or(1, |i| self.sizes[i])
    }
    fn style(&self, button: usize) -> Style {
        let c = [self.colors[button], self.colors[1 - button]];
        let none = !self.outline && !self.fill;
        Style { outline: (self.outline || none).then_some(c[0]), fill: self.fill.then_some(c[1]), width: self.size() as f32 }
    }
    pub fn text_draft(&self) -> Option<&TextDraft> {
        match &self.ed.cur.draft {
            Some(Draft::Text(t)) => Some(t),
            _ => None,
        }
    }

    /// Place what is floating or being typed, and forget the selection.
    pub fn finish(&mut self) {
        self.ed.end("Change");
        if self.text_draft().is_some_and(|t| t.edit.text.is_empty()) {
            self.ed.cur.draft = None;
        }
        if self.ed.cur.sel.is_some() || self.ed.cur.draft.is_some() {
            self.ed.apply(tr!("Place"), |s| s.deselect());
        }
    }

    pub fn set_tool(&mut self, t: Tool) {
        if t == Tool::Picker && self.tool != Tool::Picker {
            self.before_picker = self.tool;
        }
        // looking around changes nothing
        if t != self.tool && !matches!(t, Tool::Hand | Tool::Picker) && !(t.selects() && self.ed.cur.draft.is_none()) {
            self.finish();
        }
        self.tool = t;
    }

    fn use_color(&mut self, slot: usize, c: Px) {
        self.colors[slot] = c;
        if slot == 0 {
            self.edit_text(|t| t.color = c);
        } else {
            self.edit_text(|t| t.back = t.back.map(|_| c));
        }
    }
    fn remember(&mut self, c: Px) {
        if !PALETTE.contains(&c) {
            self.recent.retain(|r| *r != c);
            self.recent.insert(0, c);
            self.recent.truncate(10);
        }
    }

    /// Change the look of the text being typed.
    fn edit_text(&mut self, f: impl Fn(&mut TextDraft)) {
        match self.text_draft().map(|t| t.edit.text.is_empty()) {
            // nothing to see yet, so nothing to undo
            Some(true) => {
                if let Some(Draft::Text(t)) = &mut self.ed.cur.draft {
                    f(t);
                }
            }
            Some(false) => self.ed.apply_key(tr!("Text style"), Some(3), |s| {
                if let Some(Draft::Text(t)) = &mut s.draft {
                    f(t);
                }
            }),
            None => {}
        }
    }

    fn sync_after_history(&mut self) {
        // a text or a selection that came back needs its tool
        match &self.ed.cur.draft {
            Some(Draft::Text(t)) => {
                self.text = TextStyle { face: t.face.clone(), bold: t.bold, italic: t.italic, back: t.back.is_some() };
                self.sizes[4] = t.size;
                self.tool = Tool::Text;
            }
            Some(Draft::Shape(k, ..)) => self.tool = if *k == Shape::Curve { Tool::Curve } else { Tool::Polygon },
            None if self.ed.cur.sel.is_some() && !self.tool.selects() => self.tool = Tool::Select,
            None => {}
        }
    }

    // ---- commands ----

    pub fn enabled(&self, c: Cmd) -> bool {
        let s = &self.ed.cur;
        let sel = s.sel.is_some();
        if self.busy.is_some() && matches!(c, Cmd::New | Cmd::Open | Cmd::Save | Cmd::SaveAs | Cmd::Print | Cmd::Paste) {
            return false;
        }
        match c {
            Cmd::Undo => self.ed.busy() || self.ed.can_undo().is_some(),
            Cmd::Redo => self.ed.can_redo().is_some(),
            Cmd::Cut | Cmd::Delete | Cmd::Crop => sel || (c != Cmd::Crop && self.text_draft().is_some()),
            Cmd::Deselect => sel || s.draft.is_some(),
            Cmd::DeleteLayer | Cmd::Flatten => s.layers.len() > 1,
            Cmd::LayerUp => s.active + 1 < s.layers.len(),
            Cmd::LayerDown => s.active > 0,
            Cmd::MergeDown => s.can_merge(),
            _ => true,
        }
    }

    pub fn command(&mut self, c: Cmd) {
        if self.dialog.is_some() || self.busy == Some(tr!("Opening")) || !self.enabled(c) {
            return;
        }
        // finish a stroke before anything else happens to the picture
        if !matches!(c, Cmd::Undo) && self.ed.busy() {
            self.end_drag();
        }
        let (bg, key) = (self.bg(), self.key());
        let whole = |s: &str| s.to_string();
        match c {
            Cmd::New => self.leave(After::New),
            Cmd::Open => self.leave(After::Open(None)),
            Cmd::Exit => self.leave(After::Quit),
            Cmd::Save => self.save(),
            Cmd::SaveAs => self.save_as(None),
            Cmd::Print => self.print(),
            Cmd::Undo => {
                if self.ed.busy() {
                    self.drag = Drag::None;
                    self.capture(false);
                }
                // an empty text box is not a step
                if self.text_draft().is_some_and(|t| t.edit.text.is_empty()) {
                    self.ed.cur.draft = None;
                }
                self.ed.undo();
                self.sync_after_history();
            }
            Cmd::Redo => {
                self.ed.redo();
                self.sync_after_history();
            }
            Cmd::Copy | Cmd::Cut if self.text_draft().is_some() => {
                let s = self.text_draft().map(|t| t.edit.selected()).unwrap_or_default();
                if !s.is_empty() {
                    if self.hwnd != 0 {
                        copy_text(self.hwnd, &s.replace('\n', "\r\n"));
                    }
                    if c == Cmd::Cut {
                        self.type_text("");
                    }
                }
            }
            Cmd::Copy => self.copy(),
            Cmd::Cut => {
                self.copy();
                self.ed.apply(tr!("Cut"), |s| s.delete_selection(bg));
            }
            Cmd::Paste => self.paste(),
            Cmd::Delete if self.text_draft().is_some() => self.text_key(0x2E, false, false),
            Cmd::Delete => self.ed.apply(tr!("Delete"), |s| s.delete_selection(bg)),
            Cmd::SelectAll => {
                if let Some(Draft::Text(t)) = &mut self.ed.cur.draft {
                    t.edit.select_all();
                } else {
                    self.set_tool(Tool::Select);
                    self.ed.apply(tr!("Select all"), |s| s.select(s.rect()));
                }
            }
            Cmd::Deselect => self.finish(),
            Cmd::Crop => self.ed.apply(tr!("Crop"), |s| s.crop(bg)),
            Cmd::Resize => {
                let s = &self.ed.cur;
                let (w, h) = s.sel.as_ref().map_or((s.w, s.h), |s| (s.r.w, s.r.h));
                let title = if s.sel.is_some() { tr!("Resize and skew the selection") } else { tr!("Resize and skew") };
                let mut d = Dialog::form(Kind::Resize, title, tr!("Resize")).number(tr!("Width (pixels)"), w, false).number(tr!("Height (pixels)"), h, false).number(tr!("Percent"), 100, false).number(tr!("Skew sideways (degrees)"), 0, true).number(tr!("Skew upwards (degrees)"), 0, true);
                d = d.check(tr!("Keep proportions"), true).check(tr!("Smooth"), true);
                d.size = (w, h);
                self.dialog = Some(d);
            }
            Cmd::Canvas => {
                let s = &self.ed.cur;
                let mut d = Dialog::form(Kind::Canvas, tr!("Canvas size"), tr!("Change")).number(tr!("Width (pixels)"), s.w, false).number(tr!("Height (pixels)"), s.h, false).check(tr!("Keep the picture in the middle"), false);
                d.text = whole(tr!("The picture isn't stretched: a larger canvas adds room around it, a smaller one cuts it."));
                self.dialog = Some(d);
            }
            Cmd::TurnRight => self.ed.apply(tr!("Rotate"), |s| s.turn(Turn::Right, bg, key)),
            Cmd::TurnLeft => self.ed.apply(tr!("Rotate"), |s| s.turn(Turn::Left, bg, key)),
            Cmd::TurnHalf => self.ed.apply(tr!("Rotate"), |s| s.turn(Turn::Half, bg, key)),
            Cmd::FlipH => self.ed.apply(tr!("Flip"), |s| s.turn(Turn::FlipH, bg, key)),
            Cmd::FlipV => self.ed.apply(tr!("Flip"), |s| s.turn(Turn::FlipV, bg, key)),
            Cmd::Invert => self.ed.apply(tr!("Invert colors"), |s| s.invert(bg, key)),
            Cmd::AddLayer => self.ed.apply(tr!("Add layer"), |s| s.add_layer()),
            Cmd::Duplicate => self.ed.apply(tr!("Duplicate layer"), |s| s.duplicate_layer()),
            Cmd::DeleteLayer => self.ed.apply(tr!("Delete layer"), |s| s.delete_layer()),
            Cmd::LayerUp => self.ed.apply(tr!("Move layer"), |s| s.move_layer(s.active, s.active + 1)),
            Cmd::LayerDown => self.ed.apply(tr!("Move layer"), |s| s.move_layer(s.active, s.active - 1)),
            Cmd::MergeDown => self.ed.apply(tr!("Merge layers"), |s| s.merge_down()),
            Cmd::Flatten => self.ed.apply(tr!("Merge layers"), |s| s.flatten()),
            Cmd::Rename => {
                let name = self.ed.cur.layers[self.ed.cur.active].name.to_string();
                self.dialog = Some(Dialog::form(Kind::Rename, tr!("Rename layer"), tr!("Rename")).text(tr!("Name"), &name));
            }
            Cmd::Background => self.ed.apply(tr!("Transparency"), |s| {
                let on = !s.layers[s.active].opaque;
                s.set_opaque(on, bg)
            }),
            Cmd::ShowLayer => self.toggle_layer(self.ed.cur.active),
            Cmd::ZoomIn => self.zoom_step(1, None),
            Cmd::ZoomOut => self.zoom_step(-1, None),
            Cmd::Zoom100 => self.zoom_to(1.0),
            Cmd::ZoomFit => {
                self.view.fit(&self.ed.cur);
            }
            Cmd::Rulers => self.rulers ^= true,
            Cmd::Grid => self.view.grid ^= true,
            Cmd::LayerPanel => self.panel ^= true,
            Cmd::FullScreen => self.toggle_full(),
            Cmd::About => {
                let text = tf!("Version {0}. A simple paint program with layers and transparency, part of Rustify My Windows.\n\nPictures with layers are saved as OpenRaster (.ora), an open format that Krita, GIMP and MyPaint read too.", env!("CARGO_PKG_VERSION"));
                self.dialog = Some(Dialog::message("Rusty Paint", &text, &[("OK", Act::Close)]));
            }
        }
        self.redraw();
    }

    fn toggle_full(&mut self) {
        match self.full.take() {
            Some(was) => {
                if self.hwnd != 0 {
                    win::leave_full_screen(self.hwnd, was);
                }
            }
            None => self.full = Some(if self.hwnd != 0 { win::full_screen(self.hwnd) } else { (0, RECT::default()) }),
        }
    }

    fn toggle_layer(&mut self, i: usize) {
        self.ed.apply(tr!("Show or hide layer"), |s| {
            // what floats belongs to the layer
            if i == s.active {
                s.place();
            }
            s.layers[i].visible ^= true;
        });
    }

    pub fn zoom_to(&mut self, z: f64) {
        let a = self.view.area;
        self.view.zoom_at(&self.ed.cur, z, a.x + a.w / 2, a.y + a.h / 2);
    }
    fn zoom_step(&mut self, dir: i32, at: Option<(i32, i32)>) {
        const STEPS: [f64; 19] = [0.02, 0.03, 0.05, 0.08, 0.125, 0.17, 0.25, 0.33, 0.5, 0.67, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 16.0, 32.0];
        let z = self.view.zoom;
        let n = if dir > 0 { STEPS.iter().find(|s| **s > z * 1.001) } else { STEPS.iter().rev().find(|s| **s < z * 0.999) };
        let a = self.view.area;
        let at = at.unwrap_or((a.x + a.w / 2, a.y + a.h / 2));
        if let Some(n) = n {
            self.view.zoom_at(&self.ed.cur, *n, at.0, at.1);
        }
    }

    // ---- clipboard ----

    fn copy(&mut self) {
        let b = self.ed.cur.selected().unwrap_or_else(|| self.ed.cur.flat());
        // PNG is limited so that copying a huge picture doesn't take long
        let png = if (b.w as i64 * b.h as i64) < 40_000_000 { wic::encode(&b, self.ed.cur.dpi, &wic::PNG, 1.0, true, None).ok() } else { None };
        if self.hwnd != 0 && !win::copy_image(self.hwnd, &b, png) {
            self.say(tr!("Copy"), tr!("Windows couldn't put the picture on the clipboard. Another program may be using it."));
        }
    }

    fn paste(&mut self) {
        if self.hwnd == 0 {
            return;
        }
        if self.text_draft().is_some() {
            if let Some(s) = paste_text(self.hwnd) {
                self.type_text(&s.replace("\r\n", "\n").replace('\r', "\n"));
            }
            return;
        }
        match win::clipboard_image(self.hwnd) {
            None => self.say(tr!("Paste"), tr!("There is no picture on the clipboard.")),
            Some(c) => self.job(tr!("Pasting"), move || {
                Done::Pasted(match &c {
                    Clip::Png(b) => wic::decode(&Source::Memory(b)).map(|d| d.px),
                    Clip::File(p) => files::open(p).map(|l| l.state.flat()),
                    Clip::Dib(b) => match win::read_dib(b) {
                        Some(b) => Ok(b),
                        None => win::dib_file(b).ok_or(tr!("The picture on the clipboard is damaged.").into()).and_then(|f| wic::decode(&Source::Memory(&f))).map(|d| d.px),
                    },
                })
            }),
        }
    }

    pub fn pasted(&mut self, px: Bitmap) {
        self.set_tool(Tool::Select);
        let (bg, key) = (self.bg(), self.key());
        // at the corner of what is on the screen
        let p = self.view.to_picture(&self.ed.cur, self.view.area.x, self.view.area.y);
        self.ed.apply(tr!("Paste"), |s| {
            s.deselect();
            // a larger picture gets the room it needs
            if px.w > s.w || px.h > s.h {
                s.set_canvas(px.w.max(s.w), px.h.max(s.h), (0, 0), bg);
            }
            let at = |p: f32, max: i32| (p.max(0.0).ceil() as i32).min(max.max(0));
            let (x, y) = (at(p.0, s.w - px.w), at(p.1, s.h - px.h));
            s.paste(px, x, y, key);
        });
    }

    // ---- background work ----

    fn job(&mut self, name: &'static str, f: impl FnOnce() -> Done + Send + 'static) {
        self.busy = Some(name);
        let (tx, h) = (self.jobs.0.clone(), self.hwnd);
        if h == 0 {
            let _ = tx.send(f());
            return self.finished();
        }
        std::thread::spawn(move || {
            let _ = tx.send(f());
            unsafe { PostMessageW(h, WM_APP, 0, 0) };
        });
    }

    fn finished(&mut self) {
        while let Ok(d) = self.jobs.1.try_recv() {
            self.busy = None;
            match d {
                Done::Opened(path, Ok(l)) => self.loaded(path, l),
                Done::Opened(path, Err(e)) => self.say(&tf!("Can't open {0}", file_name(&path)), &e),
                Done::Picked(Ok(Some(p))) => self.open(p),
                Done::PickedSave(Ok(Some((p, i)))) => self.picked_save(p, i),
                Done::Picked(Ok(None)) | Done::PickedSave(Ok(None)) => self.after = None,
                Done::Picked(Err(e)) | Done::PickedSave(Err(e)) => {
                    self.after = None;
                    self.say(tr!("Files"), &e);
                }
                Done::Saved { path, format, rev, flat, r } => match r {
                    Ok(stamp) => {
                        self.remember_file(path, Some(format), stamp);
                        self.lost.clear();
                        self.ed.mark_saved(rev);
                        self.flat_rev = flat.then_some(rev);
                        if !self.ed.dirty() && !flat {
                            self.drop_copy();
                        }
                        match self.after.take() {
                            Some(a) if self.ed.dirty() => self.leave(a),
                            Some(a) => self.go(a),
                            None => {}
                        }
                    }
                    Err(e) => {
                        self.after = None;
                        self.say(&tf!("{0} was not saved", file_name(&path)), &tf!("{0}\n\nYour picture is still open, and the file on the disk is as it was.", e));
                    }
                },
                Done::Pasted(Ok(px)) => self.pasted(px),
                Done::Pasted(Err(e)) => self.say(tr!("Paste"), &e),
                Done::Print(false) => self.say(tr!("Print"), tr!("Windows couldn't print the picture: no program here prints PNG pictures.")),
                Done::Print(true) => {}
            }
        }
        self.redraw();
    }

    pub fn say(&mut self, title: &str, text: &str) {
        self.dialog = Some(Dialog::message(title, text, &[("OK", Act::Close)]));
        self.redraw();
    }

    // ---- files ----

    pub fn name(&self) -> String {
        self.path.as_deref().map_or(tr!("Untitled").into(), file_name)
    }

    fn remember_file(&mut self, path: PathBuf, format: Option<Format>, stamp: Stamp) {
        (self.path, self.format, self.stamp) = (Some(path), format, stamp);
    }

    /// Start with another picture.
    fn replace(&mut self, s: State) {
        self.ed = Editor::new(s, history_limit());
        self.copied_rev = self.ed.cur.rev;
        self.drag = Drag::None;
        self.view.scroll = (0, 0);
        (self.flat_rev, self.layer_scroll) = (None, 0);
        self.lost.clear();
        self.accepted.clear();
        self.drop_copy();
        if self.view.area.w > 0 {
            self.view.fit(&self.ed.cur);
        }
    }

    pub fn loaded(&mut self, path: PathBuf, l: Loaded) {
        self.replace(l.state);
        self.remember_file(path, l.format, l.stamp);
        self.lost = l.lost;
        if self.lost.iter().any(|l| l.starts_with(crate::wic::CUT)) {
            self.note = tr!("Part of this file is missing. What could be read is open");
        }
    }

    pub fn open(&mut self, p: PathBuf) {
        self.job(tr!("Opening"), move || {
            let r = files::open(&p);
            Done::Opened(p, r)
        });
    }

    /// Go on to something that closes this picture; ask first when it isn't saved.
    fn leave(&mut self, a: After) {
        if matches!(self.busy, Some("Saving")) {
            // when it is done
            self.after = Some(a);
            return;
        }
        if self.busy == Some(tr!("Opening")) && a != After::Quit {
            return;
        }
        self.finish_empty_text();
        if self.ed.dirty() {
            let text = tf!("Do you want to save the changes to {0}?", self.name());
            self.dialog = Some(Dialog::message(tr!("Unsaved changes"), &text, &[(tr!("Save"), Act::SaveThen(a.clone())), ("Don't save", Act::Go(a)), (tr!("Cancel"), Act::Close)]));
        } else if self.flat_rev == Some(self.ed.cur.rev) && self.ed.cur.layers.len() > 1 {
            let text = tf!("{0} was saved without its layers. To change them another day, save the picture as OpenRaster (.ora) too.", self.name());
            self.after = Some(a.clone());
            self.dialog = Some(Dialog::message(tr!("The layers aren't in the file"), &text, &[(tr!("Save as .ora"), Act::SaveAs(Some(Format::Ora))), (tr!("Close without layers"), Act::Go(a)), (tr!("Cancel"), Act::Close)]));
        } else {
            self.go(a);
        }
        self.redraw();
    }

    fn finish_empty_text(&mut self) {
        self.end_drag();
        if self.text_draft().is_some_and(|t| t.edit.text.is_empty()) {
            self.ed.cur.draft = None;
        }
    }

    fn go(&mut self, a: After) {
        match a {
            After::New => self.dialog = Some(Dialog::form(Kind::New, tr!("New picture"), tr!("Create")).number(tr!("Width (pixels)"), self.ed.cur.w, false).number(tr!("Height (pixels)"), self.ed.cur.h, false).check(tr!("Transparent background"), false)),
            After::Open(Some(p)) => self.open(p),
            After::Open(None) => {
                let folder = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
                let h = self.hwnd;
                if h == 0 {
                    return;
                }
                self.job("Choosing a file", move || {
                    let ext: Vec<&str> = files::FORMATS.iter().flat_map(|f| f.2.iter().copied()).chain(files::READ_ONLY.iter().copied()).collect();
                    let all = ext.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
                    let types = [(tr!("Pictures"), all.as_str()), (tr!("All files"), "*.*")];
                    Done::Picked(win::file_dialog(h, &win::FileDialog { save: false, types: &types, index: 0, folder, name: String::new() }).map(|r| r.map(|r| r.0)))
                });
            }
            After::Quit => {
                self.save_settings();
                // a copy being written would come back at the next start
                if let Some(j) = self.copy_job.take() {
                    let _ = j.join();
                }
                if let Some(r) = self.recovery.take() {
                    r.finish();
                }
                if self.hwnd != 0 {
                    unsafe { DestroyWindow(self.hwnd) };
                }
            }
        }
    }

    fn save(&mut self) {
        match (&self.path, self.format) {
            (Some(p), Some(f)) => self.save_to(p.clone(), f, 0),
            _ => self.save_as(None),
        }
    }

    fn save_as(&mut self, format: Option<Format>) {
        if self.hwnd == 0 {
            return;
        }
        // layers need .ora
        let format = format.or(if self.ed.cur.layers.len() > 1 { Some(Format::Ora) } else { self.format }).unwrap_or(Format::Png);
        let name = self.path.as_ref().and_then(|p| p.file_stem()).map_or(tr!("Untitled").into(), |s| s.to_string_lossy().into_owned());
        let folder = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        let h = self.hwnd;
        self.job("Choosing a file", move || {
            let types: Vec<(String, String)> = files::FORMATS.iter().map(|f| (format!("{} (*.{})", f.1, f.2[0]), f.2.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";"))).collect();
            let types: Vec<(&str, &str)> = types.iter().map(|t| (t.0.as_str(), t.1.as_str())).collect();
            let index = files::FORMATS.iter().position(|f| f.0 == format).unwrap_or(0);
            Done::PickedSave(win::file_dialog(h, &win::FileDialog { save: true, types: &types, index, folder, name: format!("{name}.{}", format.info().2[0]) }))
        });
    }

    fn picked_save(&mut self, p: PathBuf, i: usize) {
        if let Some(f) = Format::of(&p) {
            // the dialog has asked about replacing it
            return self.save_to(p, f, 1);
        }
        let f = files::FORMATS.get(i).map_or(Format::Png, |f| f.0);
        let mut s = p.into_os_string();
        s.push(format!(".{}", f.info().2[0]));
        let p = PathBuf::from(s);
        if p.exists() {
            let text = tf!("{0} already exists. Replace it?", file_name(&p));
            self.dialog = Some(Dialog::message(tr!("Save as"), &text, &[(tr!("Replace"), Act::Save(p, f, 1)), (tr!("Cancel"), Act::Close)]));
            return;
        }
        self.save_to(p, f, 1);
    }

    /// Save, after the questions that apply. `asked` counts those already answered.
    pub fn save_to(&mut self, p: PathBuf, f: Format, asked: u8) {
        self.end_drag();
        self.finish();
        let same = self.path.as_ref() == Some(&p);
        let name = file_name(&p);
        if asked < 1 && same && self.stamp.is_some() && files::stamp(&p) != self.stamp && p.exists() {
            let text = tf!("Another program changed {0} after it was opened here. Saving replaces those changes.", name);
            self.dialog = Some(Dialog::message(tr!("The file has changed"), &text, &[(tr!("Save anyway"), Act::Save(p, f, 1)), (tr!("Save as..."), Act::SaveAs(None)), (tr!("Cancel"), Act::Close)]));
            return;
        }
        if asked < 2 && same && !self.lost.is_empty() {
            let text = tf!("Saving over {0} loses something of the original:\n\n• {1}", name, self.lost.join("\n\u{2022} "));
            self.dialog = Some(Dialog::message(tr!("Not everything can be kept"), &text, &[(tr!("Save anyway"), Act::Save(p, f, 2)), (tr!("Save as..."), Act::SaveAs(None)), (tr!("Cancel"), Act::Close)]));
            return;
        }
        let s = &self.ed.cur;
        let many = s.layers.len() > 1 && f != Format::Ora;
        if asked < 3 && !self.accepted.contains(&f) && f != Format::Ora {
            let mut why = Vec::new();
            if many {
                why.push(tr!("the layers are merged into one"));
            }
            if !f.keeps_alpha() && !(s.layers[0].opaque && s.layers[0].visible && s.layers[0].opacity == 255 && s.layers.iter().all(|l| !matches!(l.blend, Blend::DstIn | Blend::DstOut | Blend::DstAtop))) && !s.flat().is_opaque() {
                why.push(tr!("transparent parts become white"));
            }
            if f == Format::Gif {
                why.push(tr!("only 256 colors are kept, and half transparent parts become solid or clear"));
            }
            if !why.is_empty() {
                let text = tf!("In a {0} file {1}. The picture open here stays as it is.{2}", f.info().1, why.join(", and "), if many { tr!("\n\nOpenRaster (.ora) keeps the layers.") } else { "" });
                let other = if many { (tr!("Save as .ora"), Act::SaveAs(Some(Format::Ora))) } else { (tr!("Save as PNG"), Act::SaveAs(Some(Format::Png))) };
                self.dialog = Some(Dialog::message(tr!("This format keeps less"), &text, &[(tr!("Save"), Act::Save(p, f, 3)), other, (tr!("Cancel"), Act::Close)]));
                return;
            }
        }
        if asked == 3 {
            self.accepted.push(f);
        }
        let (state, rev) = (self.ed.cur.clone(), self.ed.cur.rev);
        self.job(tr!("Saving"), move || {
            let r = files::save(&state, &p, f, 0.92);
            Done::Saved { path: p, format: f, rev, flat: many, r }
        });
    }

    fn print(&mut self) {
        if self.hwnd == 0 {
            return;
        }
        let (state, name) = (self.ed.cur.clone(), self.path.as_ref().and_then(|p| p.file_stem()).map_or(tr!("Untitled").into(), |s| s.to_string_lossy().into_owned()));
        let dir = files::recovery_dir().with_file_name("print");
        self.job(tr!("Printing"), move || {
            let _ = std::fs::create_dir_all(&dir);
            // the program that prints may read the file later, so it stays for a day
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(86_400))) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
            let p = dir.join(format!("{name}.png"));
            let mut s = state.resolved();
            let flat = s.flat();
            s.layers = vec![Layer::new(1, "", Bitmap::build(s.w, s.h, |x, y| over(WHITE, flat.get(x, y), 255)))];
            s.active = 0;
            Done::Print(files::save(&s, &p, Format::Png, 1.0).is_ok() && win::shell_verb("print", &p))
        });
    }

    // ---- recovery ----

    fn drop_copy(&mut self) {
        if let Some(j) = self.copy_job.take() {
            let _ = j.join();
        }
        if let Some(r) = &self.recovery {
            r.clear();
        }
        self.copied_rev = self.ed.cur.rev;
    }

    /// Every few seconds: keep a copy of unsaved work.
    fn keep_copy(&mut self, now: bool) {
        let Some(r) = &self.recovery else { return };
        let changed = self.ed.cur.rev != self.copied_rev && (self.ed.dirty() || self.flat_rev.is_some());
        if !changed || self.ed.busy() || (!now && self.copied_at.elapsed() < Duration::from_secs(20)) || self.copy_job.as_ref().is_some_and(|j| !j.is_finished() && !now) {
            return;
        }
        if let Some(j) = self.copy_job.take() {
            let _ = j.join();
        }
        let (s, to, from) = (self.ed.cur.clone(), r.target(), self.path.clone());
        (self.copied_rev, self.copied_at) = (s.rev, Instant::now());
        let job = std::thread::spawn(move || {
            let _ = files::save_copy(&s, &to, from.as_deref());
        });
        if now {
            let _ = job.join();
        } else {
            self.copy_job = Some(job);
        }
    }

    fn offer_recovery(&mut self) {
        let Some(f) = files::abandoned(&files::recovery_dir()).into_iter().next() else { return };
        let ago = f.when.and_then(|t| t.elapsed().ok()).map_or(String::new(), |d| {
            let m = d.as_secs() / 60;
            let n = |n: u64, s: &str| tn!(n, ", {0} {1} ago", ", {0} {1}s ago", n, s);
            if m < 60 { n(m.max(1), "minute") } else if m < 48 * 60 { n(m / 60, "hour") } else { n(m / 1440, "day") }
        });
        let name = f.from.as_deref().map_or(tr!("an untitled picture").into(), file_name);
        let text = tf!("Rusty Paint ended before {0} was saved. There is a copy of it{1}.", name, ago);
        self.dialog = Some(Dialog::message(tr!("Recover your picture?"), &text, &[(tr!("Open the copy"), Act::Recover(f.ora.clone(), f.from)), (tr!("Later"), Act::Close), (tr!("Delete the copy"), Act::Forget(f.ora))]));
    }

    fn recover(&mut self, ora: PathBuf, from: Option<PathBuf>) {
        match files::open(&ora) {
            Ok(l) => {
                self.replace(l.state);
                self.ed.mark_unsaved();
                self.path = None;
                self.format = None;
                if let Some(p) = from {
                    let f = Format::of(&p);
                    let st = files::stamp(&p);
                    self.remember_file(p, f, st);
                }
                // it becomes this window's copy, so it is never the only one and gone
                let mine = self.recovery.as_ref().map(|r| r.target());
                if mine.is_some_and(|m| std::fs::rename(&ora, &m).is_ok() && std::fs::rename(ora.with_extension("txt"), m.with_extension("txt")).is_ok()) {
                    self.copied_rev = self.ed.cur.rev;
                } else {
                    self.copied_rev = 0;
                }
            }
            Err(e) => self.say(tr!("The copy can't be opened"), &e),
        }
    }

    // ---- dialogs ----

    pub fn act(&mut self, a: Act) {
        if a == Act::Ok {
            return self.apply_dialog();
        }
        self.dialog = None;
        match a {
            Act::Close => self.after = None,
            Act::Ok => {}
            Act::SaveThen(a) => {
                self.after = Some(a);
                self.save();
            }
            Act::Go(a) => {
                self.after = None;
                self.go(a);
            }
            Act::SaveAs(f) => self.save_as(f),
            Act::Save(p, f, n) => self.save_to(p, f, n),
            Act::Recover(o, from) => self.recover(o, from),
            Act::Forget(o) => {
                files::forget(&o);
                self.offer_recovery();
            }
        }
        self.redraw();
    }

    fn apply_dialog(&mut self) {
        let Some(mut d) = self.dialog.take() else { return };
        let (bg, key) = (self.bg(), self.key());
        let vals: Vec<i32> = (0..5).map(|i| d.value(i).unwrap_or(0)).collect();
        let v = |i: usize| vals[i];
        let size = files::check_size(v(0) as i64, v(1) as i64);
        match d.kind {
            Kind::Message => {}
            Kind::New | Kind::Canvas | Kind::Resize if v(0) < 1 || v(1) < 1 => {
                d.error = tr!("Width and height must be at least 1.").into();
                self.dialog = Some(d);
            }
            Kind::New | Kind::Canvas | Kind::Resize if size.is_err() => {
                d.error = size.err().unwrap_or_default();
                self.dialog = Some(d);
            }
            Kind::New => {
                self.replace(State::new(v(0), v(1), if d.checks[0].1 { CLEAR } else { WHITE }));
                (self.path, self.format, self.stamp) = (None, None, None);
            }
            Kind::Canvas => {
                let (w, h) = (self.ed.cur.w, self.ed.cur.h);
                let at = if d.checks[0].1 { ((v(0) - w) / 2, (v(1) - h) / 2) } else { (0, 0) };
                self.ed.apply(tr!("Canvas size"), |s| s.set_canvas(v(0), v(1), at, bg));
            }
            Kind::Resize => {
                let (dx, dy) = (v(3) as f64, v(4) as f64);
                let big = crate::ops::skew_size(v(0), v(1), dx, dy);
                if dx.abs() > 89.0 || dy.abs() > 89.0 {
                    d.error = tr!("The angles go from -89 to 89 degrees.").into();
                } else if let Err(e) = files::check_size(big.0 as i64 + 1, big.1 as i64 + 1) {
                    d.error = e;
                }
                if !d.error.is_empty() {
                    self.dialog = Some(d);
                    return self.redraw();
                }
                let smooth = d.checks[1].1;
                self.ed.apply(tr!("Resize and skew"), |s| {
                    s.resize(v(0), v(1), smooth, bg, key);
                    if (dx, dy) != (0.0, 0.0) {
                        s.skew(dx, dy, bg, key);
                    }
                });
            }
            Kind::Rename => {
                let name = d.fields[0].edit.string();
                if !name.trim().is_empty() {
                    self.ed.apply(tr!("Rename layer"), |s| s.layer().name = name.trim().into());
                }
            }
            Kind::Color(slot) => {
                let c = d.color();
                self.use_color(slot, c);
                self.remember(c);
            }
        }
        self.redraw();
    }

    fn edit_color(&mut self) {
        let c = self.colors[self.slot];
        let mut d = Dialog::form(Kind::Color(self.slot), tr!("Edit color"), "OK").number(tr!("Red"), 0, false).number(tr!("Green"), 0, false).number(tr!("Blue"), 0, false).number("Opacity %", 100, false).text(tr!("Code"), "");
        d.hsv = to_hsv(c, [0.0, 0.0, 0.0, 1.0]);
        d.show_color(9);
        self.dialog = Some(d);
    }

    fn dialog_key(&mut self, vk: usize) {
        let (shift, ctrl) = (win::key_down(0x10), win::key_down(0x11));
        let Some(d) = &mut self.dialog else { return };
        let (nf, nc) = (d.fields.len(), d.checks.len());
        match vk {
            0x1B => {
                let last = d.buttons.iter().find(|b| b.1 == Act::Close).map(|b| b.1.clone());
                if let Some(a) = last {
                    self.act(a);
                }
            }
            0x0D => {
                let i = d.focus.saturating_sub(nf + nc);
                let a = d.buttons[i].1.clone();
                self.act(a);
            }
            0x09 => {
                let n = d.stops();
                d.focus = (d.focus + if shift { n - 1 } else { 1 }) % n;
                if let Some(f) = d.fields.get_mut(d.focus) {
                    f.edit.select_all();
                }
            }
            0x20 if d.focus >= nf && d.focus < nf + nc => {
                d.checks[d.focus - nf].1 ^= true;
            }
            0x20 if d.focus >= nf + nc => {
                let a = d.buttons[d.focus - nf - nc].1.clone();
                self.act(a);
            }
            0x25 | 0x27 if d.focus >= nf + nc => {
                let (i, n) = (d.focus - nf - nc, d.buttons.len());
                d.focus = nf + nc + (i + if vk == 0x25 { n - 1 } else { 1 }) % n;
            }
            _ => {
                let i = d.focus;
                if i < nf && d.fields[i].edit.key(vk, shift, ctrl) && matches!(vk, 0x08 | 0x2E) {
                    d.typed(i);
                }
            }
        }
        self.redraw();
    }

    fn dialog_char(&mut self, c: char) {
        let h = self.hwnd;
        let Some(d) = &mut self.dialog else { return };
        let i = d.focus;
        let Some(f) = d.fields.get_mut(i) else { return };
        match c {
            '\u{1}' => f.edit.select_all(),
            '\u{3}' | '\u{18}' => {
                if h != 0 && !f.edit.selected().is_empty() {
                    copy_text(h, &f.edit.selected());
                    if c == '\u{18}' {
                        f.edit.insert("");
                        d.typed(i);
                    }
                }
            }
            '\u{16}' => {
                if let Some(s) = if h != 0 { paste_text(h) } else { None } {
                    let ok: String = s.chars().filter(|c| !c.is_control() && f.number.is_none_or(|m| c.is_ascii_digit() || (m && *c == '-'))).take(200).collect();
                    f.edit.insert(&ok);
                    d.typed(i);
                }
            }
            c if c.is_control() => {}
            c => {
                if f.number.is_none_or(|m| c.is_ascii_digit() || (m && c == '-')) && f.edit.text.len() < if f.number.is_some() { 6 } else { 200 } + f.edit.selected().chars().count() {
                    f.edit.insert(&c.to_string());
                    d.typed(i);
                }
            }
        }
        self.redraw();
    }

    // ---- typing on the picture ----

    fn type_text(&mut self, s: &str) {
        if s.is_empty() && self.text_draft().is_none_or(|t| t.edit.selected().is_empty()) {
            return;
        }
        // a word is one step
        let key = if s.chars().count() == 1 && s.chars().all(char::is_alphanumeric) { Some(2) } else { None };
        self.ed.apply_key(tr!("Typing"), key, |st| {
            if let Some(Draft::Text(t)) = &mut st.draft {
                if t.edit.text.len() < 100_000 {
                    t.edit.insert(s);
                }
            }
        });
    }
    fn text_key(&mut self, vk: usize, shift: bool, ctrl: bool) {
        if matches!(vk, 0x08 | 0x2E) {
            self.ed.apply_key(tr!("Delete text"), Some(4), |s| {
                if let Some(Draft::Text(t)) = &mut s.draft {
                    t.edit.key(vk, shift, ctrl);
                }
            });
        } else if let Some(Draft::Text(t)) = &mut self.ed.cur.draft {
            // the caret isn't a change
            t.edit.key(vk, shift, ctrl);
        }
    }

    // ---- mouse on the canvas ----

    pub fn at(&self, x: i32, y: i32) -> (f32, f32) {
        self.view.to_picture(&self.ed.cur, x, y)
    }
    fn whole(p: (f32, f32)) -> (i32, i32) {
        (p.0.floor() as i32, p.1.floor() as i32)
    }

    /// The selection's handle under the mouse.
    pub fn handle_at(&self, x: i32, y: i32) -> Option<usize> {
        let s = self.ed.cur.sel.as_ref().filter(|_| self.tool.selects())?;
        let near = self.look.sc(6);
        handles(self.view.window_rect(&self.ed.cur, s.r)).iter().position(|h| (h.0 - x).abs() <= near && (h.1 - y).abs() <= near)
    }

    fn canvas_down(&mut self, x: i32, y: i32, button: usize) {
        let p = self.at(x, y);
        let i = Self::whole(p);
        let bg = self.bg();
        let double = self.last_click.is_some_and(|c| c.0.elapsed() < Duration::from_millis(500) && (c.1 - x).abs() < 5 && (c.2 - y).abs() < 5);
        self.last_click = Some((Instant::now(), x, y));
        let (ctrl, shift) = (win::key_down(0x11), win::key_down(0x10));
        if win::key_down(0x20) && self.text_draft().is_none() {
            self.drag = Drag::Pan { grab: (x, y), scroll: self.view.scroll, moved: true, button };
            return;
        }
        let l = &self.ed.cur.layers[self.ed.cur.active];
        if (!l.visible || l.opacity == 0) && !matches!(self.tool, Tool::Hand | Tool::Picker | Tool::Select | Tool::Lasso) {
            self.note = tr!("This layer is hidden. Show it to draw on it");
            return;
        }
        match self.tool {
            Tool::Select | Tool::Lasso => {
                if let Some(h) = self.handle_at(x, y) {
                    let from = self.ed.cur.sel.as_ref().map(|s| s.r).unwrap_or_default();
                    self.ed.begin();
                    self.drag = Drag::SizeSel { handle: h, from };
                    return;
                }
                if let Some(s) = &self.ed.cur.sel {
                    if s.r.contains(i.0, i.1) {
                        self.drag = Drag::Move { grab: i, from: s.r, copy: ctrl, moved: false };
                        return;
                    }
                }
                self.finish();
                self.ed.begin();
                self.drag = if self.tool == Tool::Select { Drag::Marquee(i) } else { Drag::Lasso(vec![p]) };
            }
            Tool::Pencil | Tool::Brush | Tool::Eraser => {
                self.finish();
                let erase = self.tool == Tool::Eraser || self.pen_eraser;
                let nib = if erase { Nib::Square } else if self.tool == Tool::Pencil { Nib::Pencil } else { Nib::Brush };
                let size = if self.tool == Tool::Eraser { self.sizes[2] } else { self.size() } as f32;
                self.ed.begin();
                let l = self.ed.cur.layer();
                let color = if !erase {
                    Some(self.colors[button])
                } else if l.opaque {
                    Some([bg[0], bg[1], bg[2], 255])
                } else {
                    None
                };
                let mut s = Stroke::new(nib, size, color, l.px.clone());
                let pressure = self.pressure.unwrap_or(1.0);
                s.to(&mut l.px, p.0, p.1, pressure);
                self.drag = Drag::Stroke(Box::new(s));
            }
            Tool::Fill => {
                self.finish();
                let (c, t) = (self.colors[button], (self.tolerance * 255 / 100) as u8);
                self.ed.apply(tr!("Fill"), |s| s.fill(i.0, i.1, c, t));
            }
            Tool::Picker => {
                if self.ed.cur.rect().contains(i.0, i.1) {
                    let c = self.view.color_at(i.0, i.1);
                    self.use_color(button, c);
                    self.remember(c);
                    self.tool = self.before_picker;
                }
            }
            Tool::Hand => self.drag = Drag::Pan { grab: (x, y), scroll: self.view.scroll, moved: false, button },
            Tool::Text => {
                if let Some(t) = self.text_draft() {
                    let f = t.frame();
                    let near = (self.look.sc(8) as f64 / self.view.zoom).ceil() as i32;
                    let wide = Rect::new(f.x - near, f.y - near, f.w + near * 2, f.h + near * 2);
                    if f.contains(i.0, i.1) {
                        let at = t.position(i.0, i.1);
                        if let Some(Draft::Text(t)) = &mut self.ed.cur.draft {
                            t.edit.set_caret(at, shift);
                        }
                        self.drag = Drag::TextSelect;
                    } else if wide.contains(i.0, i.1) {
                        let from = (t.x, t.y);
                        self.ed.begin();
                        self.drag = Drag::TextMove(i, from);
                    } else {
                        self.finish();
                    }
                    return;
                }
                self.finish();
                let half = self.sizes[4] / 2;
                self.ed.cur.draft = Some(Draft::Text(TextDraft {
                    x: i.0,
                    y: i.1 - half,
                    edit: Edit::default(),
                    face: self.text.face.clone(),
                    size: self.sizes[4],
                    bold: self.text.bold,
                    italic: self.text.italic,
                    color: self.colors[button],
                    back: self.text.back.then_some(self.colors[1 - button]),
                }));
            }
            t => {
                let Some(kind) = t.shape() else { return };
                if let Some(Draft::Shape(k, pts, _)) = &self.ed.cur.draft {
                    if *k == kind {
                        let pts = pts.clone();
                        if kind == Shape::Polygon {
                            let near = |a: (f32, f32)| (a.0 - p.0).hypot(a.1 - p.1) * (self.view.zoom as f32) < self.look.sc(8) as f32;
                            if pts.len() > 2 && (near(pts[0]) || (double && pts.last().is_some_and(|l| near(*l)))) {
                                return self.finish();
                            }
                        }
                        self.ed.begin();
                        self.drag = Drag::Point(pts);
                        return self.canvas_move(x, y);
                    }
                }
                self.finish();
                let boxed = matches!(kind, Shape::Rect | Shape::RoundRect | Shape::Ellipse);
                let from = if boxed { (i.0 as f32, i.1 as f32) } else { (i.0 as f32 + 0.5, i.1 as f32 + 0.5) };
                self.ed.begin();
                self.drag = Drag::Shape { kind, from, style: self.style(button) };
            }
        }
    }

    fn canvas_move(&mut self, x: i32, y: i32) {
        let p = self.at(x, y);
        let i = Self::whole(p);
        let (bg, key) = (self.bg(), self.key());
        let shift = win::key_down(0x10);
        let mut drag = std::mem::replace(&mut self.drag, Drag::None);
        match &mut drag {
            Drag::Stroke(s) => {
                let pressure = self.pressure.unwrap_or(1.0);
                s.to(&mut self.ed.cur.layer().px, p.0, p.1, pressure);
            }
            Drag::Shape { kind, from, style } => {
                let boxed = matches!(kind, Shape::Rect | Shape::RoundRect | Shape::Ellipse);
                let mut to = if boxed { (i.0 as f32, i.1 as f32) } else { (i.0 as f32 + 0.5, i.1 as f32 + 0.5) };
                if shift {
                    to = shape::constrain(*kind, *from, to);
                }
                self.ed.restart();
                if matches!(kind, Shape::Curve | Shape::Polygon) {
                    self.ed.cur.draft = Some(Draft::Shape(*kind, vec![*from, to], *style));
                } else {
                    shape::draw(&mut self.ed.cur.layer().px, *kind, &[*from, to], style);
                }
            }
            Drag::Point(pts) => {
                let mut to = (i.0 as f32 + 0.5, i.1 as f32 + 0.5);
                if let Some(Draft::Shape(k, now, _)) = &mut self.ed.cur.draft {
                    if shift && *k == Shape::Polygon {
                        to = shape::constrain(Shape::Line, pts[pts.len() - 1], to);
                    }
                    *now = pts.clone();
                    now.push(to);
                }
            }
            Drag::Marquee(a) => {
                let (w, h) = (self.ed.cur.w, self.ed.cur.h);
                let c = |p: (i32, i32)| (p.0.clamp(0, w - 1), p.1.clamp(0, h - 1));
                let r = if i == *a { Rect::default() } else { Rect::corners(c(*a), c(i)) };
                self.ed.cur.sel = (!r.empty()).then(|| Selection::area(r));
            }
            Drag::Lasso(pts) => pts.push(p),
            Drag::Move { grab, from, copy, moved } => {
                let (dx, dy) = (i.0 - grab.0, i.1 - grab.1);
                if !*moved && (dx, dy) != (0, 0) {
                    *moved = true;
                    self.ed.begin();
                    self.ed.cur.lift(bg, key, *copy);
                }
                if *moved {
                    self.ed.cur.move_selection(Rect::new(from.x + dx, from.y + dy, from.w, from.h));
                }
            }
            Drag::SizeSel { handle, from } => {
                let (mut l, mut t, mut r, mut b) = (from.x, from.y, from.right(), from.bottom());
                match *handle {
                    0 | 6 | 7 => l = i.0.min(r - 1),
                    2..=4 => r = (i.0 + 1).max(l + 1),
                    _ => {}
                }
                match *handle {
                    0..=2 => t = i.1.min(b - 1),
                    4..=6 => b = (i.1 + 1).max(t + 1),
                    _ => {}
                }
                if shift && handle.is_multiple_of(2) {
                    // corners keep the proportions
                    let k = ((r - l) as f64 / from.w as f64).max((b - t) as f64 / from.h as f64);
                    let (w, h) = (((from.w as f64 * k).round() as i32).max(1), ((from.h as f64 * k).round() as i32).max(1));
                    if matches!(*handle, 0 | 6) { l = r - w } else { r = l + w }
                    if matches!(*handle, 0 | 2) { t = b - h } else { b = t + h }
                }
                let n = Rect::new(l, t, r - l, b - t);
                if n != *from || self.ed.cur.floating() {
                    self.ed.cur.lift(bg, key, false);
                    self.ed.cur.move_selection(n);
                }
            }
            Drag::Edge(side, size, off) => {
                let s = self.ed.start();
                let i = (i.0 - off.0, i.1 - off.1);
                *size = (if *side != 1 { i.0.clamp(1, 65_000) } else { s.w }, if *side != 0 { i.1.clamp(1, 65_000) } else { s.h });
            }
            Drag::Pan { grab, scroll, moved, .. } => {
                let (dx, dy) = (x - grab.0, y - grab.1);
                if dx.abs() + dy.abs() > 4 {
                    *moved = true;
                }
                if *moved {
                    self.view.scroll = (scroll.0 - dx, scroll.1 - dy);
                    self.view.clamp(&self.ed.cur);
                }
            }
            Drag::TextSelect => {
                if let Some(at) = self.text_draft().map(|t| t.position(i.0, i.1)) {
                    if let Some(Draft::Text(t)) = &mut self.ed.cur.draft {
                        t.edit.set_caret(at, true);
                    }
                }
            }
            Drag::TextMove(grab, from) => {
                if let Some(Draft::Text(t)) = &mut self.ed.cur.draft {
                    (t.x, t.y) = (from.0 + i.0 - grab.0, from.1 + i.1 - grab.1);
                }
            }
            _ => {}
        }
        self.drag = drag;
    }

    /// The button is released, or something takes the mouse away: keep what was done.
    pub fn end_drag(&mut self) {
        let bg = self.bg();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None | Drag::Press(_) | Drag::Bar { .. } | Drag::TextSelect => {}
            Drag::Slider(Hit::Opacity) => self.ed.end("Layer opacity"),
            Drag::Slider(_) => {}
            Drag::Stroke(mut s) => {
                s.finish(&mut self.ed.cur.layer().px);
                self.ed.end(match self.tool {
                    Tool::Pencil => "Pencil",
                    Tool::Eraser => "Eraser",
                    _ => "Brush",
                });
            }
            Drag::Shape { kind, .. } => {
                // a click without a drag draws nothing
                self.ed.end(match kind {
                    Shape::Line => "Line",
                    Shape::Arrow => "Arrow",
                    Shape::Curve => "Curve",
                    Shape::Rect => "Rectangle",
                    Shape::RoundRect => "Rounded rectangle",
                    Shape::Ellipse => "Ellipse",
                    Shape::Polygon => "Polygon",
                });
            }
            Drag::Point(_) => {
                // two bends finish a curve
                let full = matches!(&self.ed.cur.draft, Some(Draft::Shape(Shape::Curve, p, _)) if p.len() >= 4);
                if full {
                    self.ed.cur.place();
                }
                self.ed.end(if self.tool == Tool::Curve { "Curve" } else { "Polygon" });
            }
            Drag::Marquee(_) => self.ed.end("Select"),
            Drag::Lasso(p) => {
                self.ed.cur.select_shape(&p);
                self.ed.end("Select");
            }
            Drag::Move { moved, .. } => {
                if moved {
                    self.ed.end("Move selection");
                }
            }
            Drag::SizeSel { .. } => self.ed.end("Resize selection"),
            Drag::Edge(_, (w, h), _) => {
                self.ed.cancel();
                match files::check_size(w as i64, h as i64) {
                    Ok(()) => self.ed.apply(tr!("Canvas size"), |s| {
                        if (w, h) != (s.w, s.h) {
                            s.set_canvas(w, h, (0, 0), bg);
                        }
                    }),
                    Err(e) => self.say(tr!("Canvas size"), &e),
                }
            }
            Drag::Pan { grab, moved, button, .. } => {
                if !moved && self.tool == Tool::Hand {
                    self.zoom_step(if button == 0 { 1 } else { -1 }, Some(grab));
                }
            }
            Drag::Layer { from, to, .. } => {
                if from != to {
                    self.ed.apply(tr!("Move layer"), |s| s.move_layer(from, to));
                }
            }
            Drag::TextMove(..) => self.ed.end("Move text"),
        }
    }

    // ---- mouse on everything else ----

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        self.hits.iter().rev().find(|h| h.0.contains(x, y)).map(|h| h.1)
    }
    pub fn rect_of(&self, h: Hit) -> RECT {
        self.hits.iter().rev().find(|x| x.1 == h).map(|x| x.0).unwrap_or_default()
    }

    fn open_menu(&mut self, i: usize) {
        let r = self.rect_of(Hit::Menu(i));
        let s = &self.ed.cur;
        let active = &s.layers[s.active];
        let items = MENUS[i]
            .1
            .iter()
            .map(|row| match row {
                None => Item { label: String::new(), keys: "", on: false, checked: false, pick: None },
                Some((c, label, keys)) => {
                    let what = match c {
                        Cmd::Undo => self.ed.can_undo(),
                        Cmd::Redo => self.ed.can_redo(),
                        _ => None,
                    };
                    let checked = match c {
                        Cmd::Rulers => self.rulers,
                        Cmd::Grid => self.view.grid,
                        Cmd::LayerPanel => self.panel,
                        Cmd::FullScreen => self.full.is_some(),
                        Cmd::Background => !active.opaque,
                        Cmd::ShowLayer => active.visible,
                        _ => false,
                    };
                    let label = what.map_or(label.to_string(), |w| format!("{label}: {}", w.to_lowercase()));
                    Item { label, keys, on: self.enabled(*c), checked, pick: Some(Pick::Cmd(*c)) }
                }
            })
            .collect();
        self.popup = Some(Popup { x: r.left, y: r.bottom, items, scroll: 0, menu: Some(i) });
    }

    fn choose(&mut self, i: usize) {
        let Some(p) = self.popup.take() else { return };
        let Some(item) = p.items.into_iter().nth(i).filter(|i| i.on) else { return };
        match item.pick {
            Some(Pick::Cmd(c)) => self.command(c),
            Some(Pick::Font(f)) => {
                self.text.face = f.clone();
                self.edit_text(|t| t.face = f.clone());
            }
            Some(Pick::Blend(b)) => self.ed.apply(tr!("Blend mode"), |s| s.layer().blend = b),
            None => {}
        }
    }

    fn list(&mut self, h: Hit, items: Vec<(String, bool, Pick)>) {
        let r = self.rect_of(h);
        let scroll = items.iter().position(|i| i.1).unwrap_or(0).saturating_sub(5);
        let items = items.into_iter().map(|(label, checked, pick)| Item { label, keys: "", on: true, checked, pick: Some(pick) }).collect();
        self.popup = Some(Popup { x: r.left, y: r.bottom, items, scroll, menu: None });
    }

    fn check(&mut self, o: Opt) {
        match o {
            Opt::Outline => self.outline ^= true,
            Opt::Fill => self.fill ^= true,
            Opt::Transparent => {
                self.transparent ^= true;
                let key = self.key();
                if self.ed.cur.floating() {
                    self.ed.apply(tr!("Transparent selection"), |s| {
                        if let Some(s) = &mut s.sel {
                            s.key = key;
                        }
                    });
                }
            }
            Opt::Bold => {
                self.text.bold ^= true;
                let v = self.text.bold;
                self.edit_text(|t| t.bold = v);
            }
            Opt::Italic => {
                self.text.italic ^= true;
                let v = self.text.italic;
                self.edit_text(|t| t.italic = v);
            }
            Opt::TextBack => {
                self.text.back ^= true;
                let v = self.text.back.then_some(self.bg());
                self.edit_text(|t| t.back = v);
            }
        }
    }

    /// A slider or colour field follows the mouse.
    fn slide(&mut self, h: Hit, x: i32, y: i32) {
        let r = self.rect_of(h);
        let pad = if matches!(h, Hit::Shade | Hit::Hue | Hit::Alpha) { 0 } else { self.look.sc(8) };
        let k = ((x - r.left - pad) as f32 / (r.w() - pad * 2).max(1) as f32).clamp(0.0, 1.0);
        let v = ((y - r.top) as f32 / r.h().max(1) as f32).clamp(0.0, 1.0);
        match h {
            Hit::Size => {
                if let Some(i) = self.tool.size_slot() {
                    // small sizes get most of the room
                    self.set_size(i, 1 + (k * k * (MAX_SIZE - 1) as f32).round() as i32);
                }
            }
            Hit::Tolerance => self.tolerance = (k * 100.0).round() as i32,
            Hit::Opacity => {
                self.ed.begin();
                self.ed.cur.layer().opacity = (k * 255.0).round() as u8;
            }
            Hit::Zoom => {
                let (a, b) = (crate::view::MIN_ZOOM.ln(), crate::view::MAX_ZOOM.ln());
                let z = (a + (b - a) * k as f64).exp();
                // 100% is easy to hit
                self.zoom_to(if (z.ln()).abs() < 0.12 { 1.0 } else { z });
            }
            Hit::Shade | Hit::Hue | Hit::Alpha => {
                if let Some(d) = &mut self.dialog {
                    match h {
                        Hit::Shade => (d.hsv[1], d.hsv[2]) = (k, 1.0 - v),
                        Hit::Hue => d.hsv[0] = k * 359.99,
                        _ => d.hsv[3] = k,
                    }
                    d.show_color(9);
                }
            }
            _ => {}
        }
    }
    fn set_size(&mut self, slot: usize, v: i32) {
        self.sizes[slot] = v.clamp(1, MAX_SIZE);
        if slot == 4 {
            let v = v.clamp(6, MAX_SIZE);
            self.sizes[4] = v;
            self.edit_text(|t| t.size = v);
        }
    }

    fn down(&mut self, x: i32, y: i32, button: usize) {
        if self.busy == Some(tr!("Opening")) {
            return;
        }
        // a second button during a drag cancels it, as in Paint
        if !matches!(self.drag, Drag::None) {
            if self.ed.busy() {
                self.ed.cancel();
            }
            self.drag = Drag::None;
            self.capture(false);
            return self.redraw();
        }
        self.mouse = (x, y);
        self.note = "";
        self.button = button;
        let h = self.hit(x, y);
        self.hover = h;
        if self.popup.is_some() {
            match h {
                Some(Hit::PopItem(_)) => self.drag = Drag::Press(h.unwrap()),
                Some(Hit::Menu(i)) if self.popup.as_ref().is_some_and(|p| p.menu != Some(i)) => self.open_menu(i),
                Some(Hit::PopBack) => {}
                _ => self.popup = None,
            }
            return self.redraw();
        }
        let Some(h) = h else { return };
        self.capture(true);
        match h {
            Hit::Canvas => self.canvas_down(x, y, button),
            Hit::Edge(i) => {
                self.finish();
                self.ed.begin();
                let (size, at) = ((self.ed.cur.w, self.ed.cur.h), Self::whole(self.at(x, y)));
                self.drag = Drag::Edge(i, size, (at.0 - size.0, at.1 - size.1));
            }
            Hit::Size | Hit::Tolerance | Hit::Opacity | Hit::Zoom | Hit::Shade | Hit::Hue | Hit::Alpha => {
                self.drag = Drag::Slider(h);
                self.slide(h, x, y);
            }
            Hit::ScrollV | Hit::ScrollH => {
                let v = h == Hit::ScrollV;
                self.drag = Drag::Bar { vertical: v, grab: if v { y } else { x }, from: if v { self.view.scroll.1 } else { self.view.scroll.0 } };
            }
            Hit::Menu(i) => {
                self.open_menu(i);
                self.drag = Drag::None;
                self.capture(false);
            }
            Hit::Palette(i) => self.use_color(if button == 1 { 1 } else { self.slot }, PALETTE[i]),
            Hit::Recent(i) => {
                if let Some(c) = self.recent.get(i).copied() {
                    self.use_color(if button == 1 { 1 } else { self.slot }, c);
                }
            }
            Hit::Layer(i) => {
                self.ed.apply(tr!("Select layer"), |s| s.activate(i));
                let double = self.last_click.is_some_and(|c| c.0.elapsed() < Duration::from_millis(500) && (c.1 - x).abs() < 5 && (c.2 - y).abs() < 5);
                self.last_click = Some((Instant::now(), x, y));
                if button == 1 {
                    self.capture(false);
                    self.open_menu(3);
                    if let Some(p) = &mut self.popup {
                        (p.x, p.y, p.menu) = (x, y, None);
                    }
                } else if double {
                    self.capture(false);
                    self.command(Cmd::Rename);
                } else {
                    self.drag = Drag::Layer { from: i, to: i, y };
                }
            }
            Hit::Field(i) => {
                if let Some(d) = &mut self.dialog {
                    d.focus = i;
                    d.fields[i].edit.select_all();
                }
            }
            Hit::DlgBack | Hit::LayerList | Hit::PopBack => {}
            h => self.drag = Drag::Press(h),
        }
        self.redraw();
    }

    fn moved(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        match &mut self.drag {
            Drag::None | Drag::Press(_) => {
                let h = self.hit(x, y);
                if h != self.hover {
                    self.hover = h;
                    // sliding along the menu bar opens the others
                    if let (Some(Hit::Menu(i)), Some(m)) = (h, self.popup.as_ref().and_then(|p| p.menu)) {
                        if i != m {
                            self.open_menu(i);
                        }
                    }
                } else if h != Some(Hit::Canvas) {
                    return;
                }
            }
            Drag::Slider(h) => {
                let h = *h;
                self.slide(h, x, y);
            }
            Drag::Bar { vertical, grab, from } => {
                let (v, d, from) = (*vertical, if *vertical { y - *grab } else { x - *grab }, *from);
                let (m, a) = (self.view.max_scroll(&self.ed.cur), self.view.area);
                let (max, len) = if v { (m.1, a.h) } else { (m.0, a.w) };
                // the bar shows the window's part of the whole
                let to = from + (d as f64 * (max + len) as f64 / len.max(1) as f64) as i32;
                if v {
                    self.view.scroll.1 = to;
                } else {
                    self.view.scroll.0 = to;
                }
                self.view.clamp(&self.ed.cur);
            }
            Drag::Layer { from, to, y: y0 } => {
                let (f, start) = (*from, *y0);
                if (y - start).abs() > 5 || *to != f {
                    // the row under the mouse
                    let n = self.hits.iter().rev().filter_map(|h| if let Hit::Layer(i) = h.1 { Some((((h.0.top + h.0.bottom) / 2 - y).abs(), i)) } else { None }).min();
                    if let (Some((_, i)), Drag::Layer { to, .. }) = (n, &mut self.drag) {
                        *to = i;
                    }
                }
            }
            _ => self.canvas_move(x, y),
        }
        self.redraw();
    }

    fn up(&mut self, x: i32, y: i32, button: usize) {
        if button != self.button {
            return;
        }
        self.capture(false);
        if let Drag::Press(h) = self.drag {
            self.drag = Drag::None;
            if self.hit(x, y) == Some(h) {
                self.click(h);
            }
        } else {
            if !matches!(self.drag, Drag::None | Drag::Stroke(_) | Drag::Slider(_)) {
                self.moved(x, y);
            }
            self.end_drag();
        }
        self.hover = self.hit(x, y);
        self.redraw();
    }

    fn click(&mut self, h: Hit) {
        match h {
            Hit::Cmd(c) => self.command(c),
            Hit::Tool(t) => self.set_tool(t),
            Hit::Slot(i) => self.slot = i,
            Hit::EditColor => self.edit_color(),
            Hit::Check(o) => self.check(o),
            Hit::Eye(i) => self.toggle_layer(i),
            Hit::Font => {
                if self.fonts.is_empty() {
                    self.fonts = win::fonts();
                }
                let now = self.text.face.clone();
                self.list(h, self.fonts.iter().map(|f| (f.clone(), *f == now, Pick::Font(f.clone()))).collect());
            }
            Hit::BlendMode => {
                let now = self.ed.cur.layers[self.ed.cur.active].blend;
                self.list(h, BLENDS.iter().map(|b| (b.1.to_string(), b.0 == now, Pick::Blend(b.0))).collect());
            }
            Hit::PopItem(i) => self.choose(i),
            Hit::Button(i) => {
                if let Some(a) = self.dialog.as_ref().and_then(|d| d.buttons.get(i)).map(|b| b.1.clone()) {
                    self.act(a);
                }
            }
            Hit::DlgCheck(i) => {
                if let Some(d) = &mut self.dialog {
                    d.checks[i].1 ^= true;
                    d.focus = d.fields.len() + i;
                }
            }
            _ => {}
        }
    }

    fn wheel(&mut self, x: i32, y: i32, delta: i32, sideways: bool, keys: usize) {
        self.wheel += delta;
        let steps = self.wheel / 120;
        if let Some(p) = &mut self.popup {
            let n = steps * 3;
            self.wheel -= steps * 120;
            p.scroll = (p.scroll as i32 - n).clamp(0, p.items.len() as i32 - 1) as usize;
            return self.redraw();
        }
        if self.dialog.is_some() {
            return;
        }
        if matches!(self.hit(x, y), Some(Hit::Layer(_) | Hit::Eye(_) | Hit::LayerList)) {
            self.wheel -= steps * 120;
            self.layer_scroll = (self.layer_scroll as i32 - steps).clamp(0, self.ed.cur.layers.len() as i32 - 1) as usize;
            return self.redraw();
        }
        if keys & 8 != 0 {
            self.wheel -= steps * 120;
            for _ in 0..steps.abs() {
                self.zoom_step(steps.signum(), Some((x, y)));
            }
        } else {
            self.wheel = 0;
            let d = delta * self.look.sc(80) / 120;
            if sideways {
                self.view.scroll.0 += d;
            } else if keys & 4 != 0 {
                self.view.scroll.0 -= d;
            } else {
                self.view.scroll.1 -= d;
            }
            self.view.clamp(&self.ed.cur);
        }
        // the drag goes on at the new place
        if self.ed.busy() {
            self.canvas_move(x, y);
        }
        self.redraw();
    }

    // ---- keyboard ----

    fn popup_key(&mut self, vk: usize) {
        let Some(p) = &self.popup else { return };
        let n = p.items.len();
        let now = if let Some(Hit::PopItem(i)) = self.hover { Some(i) } else { None };
        match vk {
            0x1B => self.popup = None,
            0x26 | 0x28 => {
                let mut i = now.unwrap_or(if vk == 0x28 { n - 1 } else { 0 });
                for _ in 0..n {
                    i = (i + if vk == 0x28 { 1 } else { n - 1 }) % n;
                    if p.items[i].on {
                        break;
                    }
                }
                self.hover = Some(Hit::PopItem(i));
                if let Some(p) = &mut self.popup {
                    if p.menu.is_none() {
                        p.scroll = p.scroll.clamp(i.saturating_sub(10), i);
                    }
                }
            }
            0x25 | 0x27 => {
                if let Some(m) = p.menu {
                    self.open_menu((m + if vk == 0x27 { 1 } else { MENUS.len() - 1 }) % MENUS.len());
                }
            }
            0x0D => {
                if let Some(i) = now {
                    self.choose(i);
                }
            }
            _ => {}
        }
        self.redraw();
    }

    /// True when the key was used.
    pub fn key_pressed(&mut self, vk: usize, shift: bool, ctrl: bool, alt: bool) -> bool {
        if self.dialog.is_some() {
            if !alt {
                self.dialog_key(vk);
            }
            return !alt;
        }
        if self.popup.is_some() {
            self.popup_key(vk);
            return true;
        }
        let typing = self.text_draft().is_some();
        if ctrl && !alt {
            let c = match (vk as u8, shift) {
                (b'N', false) => Cmd::New,
                (b'N', true) => Cmd::AddLayer,
                (b'O', _) => Cmd::Open,
                (b'S', false) => Cmd::Save,
                (b'S', true) => Cmd::SaveAs,
                (b'P', _) => Cmd::Print,
                (b'Z', false) => Cmd::Undo,
                (b'Z', true) | (b'Y', _) => Cmd::Redo,
                (b'X', true) => Cmd::Crop,
                (b'X', false) => Cmd::Cut,
                (b'C', _) => Cmd::Copy,
                (b'V', _) => Cmd::Paste,
                (b'A', _) => Cmd::SelectAll,
                (b'D', _) => Cmd::Deselect,
                (b'W', _) => Cmd::Resize,
                (b'E', _) => Cmd::Canvas,
                (b'R', _) => Cmd::Rulers,
                (b'G', _) => Cmd::Grid,
                (b'L', _) => Cmd::LayerPanel,
                (b'J', _) => Cmd::Duplicate,
                (b'M', _) => Cmd::MergeDown,
                (b'I', true) => Cmd::Invert,
                (b'B', _) if typing => {
                    self.check(Opt::Bold);
                    self.redraw();
                    return true;
                }
                (b'I', _) if typing => {
                    self.check(Opt::Italic);
                    self.redraw();
                    return true;
                }
                (b'0' | 0x60, _) => Cmd::Zoom100,
                (b'9' | 0x69, _) => Cmd::ZoomFit,
                (0x21, _) => Cmd::ZoomIn,
                (0x22, _) => Cmd::ZoomOut,
                (0x25, _) if !typing => Cmd::TurnLeft,
                (0x27, _) if !typing => Cmd::TurnRight,
                // the size of the brush, as in Paint
                (0xBB | 0x6B, _) | (0xBD | 0x6D, _) => {
                    if let Some(i) = self.tool.size_slot() {
                        self.set_size(i, self.sizes[i] + if matches!(vk, 0xBB | 0x6B) { 1 } else { -1 });
                    }
                    self.redraw();
                    return true;
                }
                _ if typing => {
                    self.text_key(vk, shift, true);
                    self.redraw();
                    return true;
                }
                _ => return false,
            };
            self.command(c);
            return true;
        }
        if alt {
            let c = match vk {
                0x26 => Cmd::LayerUp,
                0x28 => Cmd::LayerDown,
                _ => return false,
            };
            self.command(c);
            return true;
        }
        match vk {
            0x1B => {
                if self.ed.busy() {
                    self.ed.cancel();
                    self.drag = Drag::None;
                    self.capture(false);
                } else if self.ed.cur.sel.is_some() || self.ed.cur.draft.is_some() {
                    self.finish();
                } else if self.full.is_some() {
                    self.toggle_full();
                }
            }
            0x7A => self.command(Cmd::FullScreen),
            0x7B => self.command(Cmd::SaveAs),
            0x71 => self.command(Cmd::Rename),
            0x79 => self.open_menu(0),
            _ if typing => {
                if !self.ed.busy() {
                    self.text_key(vk, shift, false);
                }
            }
            0x0D if matches!(self.ed.cur.draft, Some(Draft::Shape(..))) => self.finish(),
            0x2E => self.command(Cmd::Delete),
            0x25..=0x28 if self.ed.cur.sel.is_some() && !self.ed.busy() => {
                let d = if shift { 10 } else { 1 };
                let (dx, dy) = [(-d, 0), (0, -d), (d, 0), (0, d)][vk - 0x25];
                let (bg, key) = (self.bg(), self.key());
                self.ed.apply_key(tr!("Move selection"), Some(1), |s| {
                    s.lift(bg, key, false);
                    if let Some(r) = s.sel.as_ref().map(|s| s.r) {
                        s.move_selection(Rect { x: r.x + dx, y: r.y + dy, ..r });
                    }
                });
            }
            0x25..=0x28 => {
                let d = self.look.sc(40);
                let (dx, dy) = [(-d, 0), (0, -d), (d, 0), (0, d)][vk - 0x25];
                self.view.scroll = (self.view.scroll.0 + dx, self.view.scroll.1 + dy);
                self.view.clamp(&self.ed.cur);
            }
            _ => return false,
        }
        self.redraw();
        true
    }

    pub fn typed(&mut self, unit: u16) {
        // characters outside the first 65536 come in two halves
        let c = match unit {
            0xD800..=0xDBFF => {
                self.surrogate = unit;
                return;
            }
            0xDC00..=0xDFFF => char::decode_utf16([self.surrogate, unit]).next().and_then(Result::ok),
            u => char::from_u32(u as u32),
        };
        let Some(c) = c else { return };
        if self.dialog.is_some() {
            return self.dialog_char(c);
        }
        if self.popup.is_some() || self.text_draft().is_none() || self.ed.busy() {
            return;
        }
        match c {
            '\r' => self.type_text("\n"),
            c if c.is_control() => return,
            c => self.type_text(&c.to_string()),
        }
        self.redraw();
    }

    fn update_title(&mut self) {
        let t = tf!("{0}{1} - Rusty Paint", if self.ed.dirty() { "*" } else { "" }, self.name());
        if t != self.title {
            if self.hwnd != 0 {
                win::set_title(self.hwnd, &t);
            }
            self.title = t;
        }
    }

    fn cursor(&self) -> usize {
        if self.busy == Some(tr!("Opening")) {
            return win::CUR_WAIT;
        }
        let h = match self.drag {
            Drag::None | Drag::Press(_) => self.hit(self.mouse.0, self.mouse.1),
            Drag::Edge(i, ..) => Some(Hit::Edge(i)),
            Drag::Pan { .. } => return win::CUR_HAND,
            Drag::Move { .. } | Drag::TextMove(..) => return win::CUR_MOVE,
            _ => Some(Hit::Canvas),
        };
        match h {
            Some(Hit::Edge(i)) => [win::CUR_WE, win::CUR_NS, win::CUR_NWSE][i],
            Some(Hit::Field(_)) => win::CUR_IBEAM,
            Some(Hit::Canvas) => {
                let (x, y) = self.mouse;
                if let Some(h) = self.handle_at(x, y) {
                    return [win::CUR_NWSE, win::CUR_NS, win::CUR_NESW, win::CUR_WE][h % 4];
                }
                let i = Self::whole(self.at(x, y));
                match self.tool {
                    Tool::Select | Tool::Lasso if self.ed.cur.sel.as_ref().is_some_and(|s| s.r.contains(i.0, i.1)) && matches!(self.drag, Drag::None) => win::CUR_MOVE,
                    Tool::Text => {
                        let on_edge = self.text_draft().is_some_and(|t| {
                            let (f, near) = (t.frame(), (self.look.sc(8) as f64 / self.view.zoom).ceil() as i32);
                            !f.contains(i.0, i.1) && Rect::new(f.x - near, f.y - near, f.w + near * 2, f.h + near * 2).contains(i.0, i.1)
                        });
                        if on_edge { win::CUR_MOVE } else { win::CUR_IBEAM }
                    }
                    Tool::Hand => win::CUR_HAND,
                    _ => win::CUR_CROSS,
                }
            }
            _ => win::CUR_ARROW,
        }
    }
}

pub const MAX_SIZE: i32 = 200;

pub fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

impl App for Ui {
    fn look(&mut self) -> &mut Look {
        &mut self.look
    }
    fn min_size(&self) -> (i32, i32) {
        (820, 480)
    }
    fn created(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        win::accept_files(hwnd);
        self.recovery = Recovery::start(&files::recovery_dir());
        unsafe { SetTimer(hwnd, TIMER_SAVE, 5000, std::ptr::null()) };
        self.update_title();
        match self.start.take() {
            Some(p) => self.open(p),
            None => self.offer_recovery(),
        }
    }
    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        self.update_title();
        self.draw(dc, w, h);
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = mouse(lp);
        let (shift, ctrl, alt) = (win::key_down(0x10), win::key_down(0x11), win::key_down(0x12));
        match msg {
            _ if is_settings_message(msg, DATA) => {
                // only what its page has: the colors in use are newer than the file
                for (k, v) in load_settings(DATA) {
                    match k.as_str() {
                        "rulers" => self.rulers = v == "1",
                        "grid" => self.view.grid = v == "1",
                        "layers" => self.panel = v == "1",
                        "transparent" => self.transparent = v == "1",
                        _ => {}
                    }
                }
                self.redraw();
            }
            WM_MOUSEMOVE => {
                self.moved(x, y);
                track_leave(hwnd);
            }
            WM_MOUSELEAVE => {
                self.hover = None;
                self.mouse = (-1, -1);
                self.redraw();
            }
            WM_LBUTTONDOWN | win::WM_LBUTTONDBLCLK => self.down(x, y, 0),
            win::WM_RBUTTONDOWN | win::WM_RBUTTONDBLCLK => self.down(x, y, 1),
            win::WM_MBUTTONDOWN => {
                if matches!(self.drag, Drag::None) && self.hit(x, y) == Some(Hit::Canvas) {
                    self.capture(true);
                    self.button = 2;
                    self.drag = Drag::Pan { grab: (x, y), scroll: self.view.scroll, moved: true, button: 2 };
                }
            }
            WM_LBUTTONUP => self.up(x, y, 0),
            win::WM_RBUTTONUP => self.up(x, y, 1),
            win::WM_MBUTTONUP => self.up(x, y, 2),
            win::WM_CAPTURECHANGED => {
                // another window took the mouse: keep the stroke
                if lp != hwnd && !RELEASING.load(Ordering::Relaxed) {
                    self.end_drag();
                    self.redraw();
                }
            }
            WM_MOUSEWHEEL | win::WM_MOUSEHWHEEL => {
                let (x, y) = win::client_point(hwnd, x, y);
                self.wheel(x, y, (wp >> 16) as u16 as i16 as i32, msg == win::WM_MOUSEHWHEEL, wp & 0xFFFF);
            }
            win::WM_POINTERDOWN | win::WM_POINTERUPDATE | win::WM_POINTERUP => {
                // only noted: Windows turns the pen into the mouse messages above
                if let Some((p, eraser)) = win::pen(wp) {
                    self.pressure = (msg != win::WM_POINTERUP && p > 0.0).then_some(p);
                    self.pen_eraser = eraser;
                } else if msg == win::WM_POINTERDOWN {
                    (self.pressure, self.pen_eraser) = (None, false);
                }
                return None;
            }
            win::WM_SETCURSOR => {
                // 1: over the client area
                if lp & 0xFFFF != 1 {
                    return None;
                }
                win::set_cursor(self.cursor());
                return Some(1);
            }
            WM_KEYDOWN => {
                // its WM_CHAR must not end up in the text behind a dialog that this key closes
                self.eat = self.dialog.is_some() || self.popup.is_some();
                if self.busy != Some(tr!("Opening")) {
                    self.key_pressed(wp, shift, ctrl, alt);
                }
            }
            WM_SYSKEYDOWN => {
                // F10 comes here too
                let used = matches!(wp, 0x26 | 0x28 | 0x79) && self.key_pressed(wp, shift, ctrl, wp != 0x79);
                if !used {
                    return None;
                }
            }
            WM_CHAR => {
                // Ctrl+letter is a command, except in a dialog's fields
                if self.dialog.is_some() || (!self.eat && (!ctrl || alt)) {
                    self.typed(wp as u16);
                }
            }
            WM_TIMER if wp == TIMER_SAVE => self.keep_copy(false),
            win::WM_DROPFILES => {
                if let Some(p) = win::dropped_file(wp) {
                    if self.dialog.is_none() && self.busy.is_none() {
                        win::to_front(hwnd);
                        self.leave(After::Open(Some(p)));
                    }
                }
            }
            WM_CLOSE => {
                if self.dialog.is_none() && !matches!(self.busy, Some("Choosing a file")) {
                    self.popup = None;
                    self.leave(After::Quit);
                }
            }
            win::WM_QUERYENDSESSION => {
                // signing out: the copy is offered at the next start
                self.end_drag();
                self.keep_copy(true);
                return Some(1);
            }
            win::WM_ENDSESSION => {
                if wp != 0 && !self.ed.dirty() {
                    if let Some(r) = self.recovery.take() {
                        r.finish();
                    }
                }
            }
            WM_APP => self.finished(),
            _ => return None,
        }
        Some(0)
    }
}

pub fn run(file: Option<PathBuf>) {
    let mut ui = Ui::new(file);
    ui.load_settings();
    crate::gui::run(CLASS, "Rusty Paint", 1240, 820, ui);
}
