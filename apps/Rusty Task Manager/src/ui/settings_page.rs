//! Settings page: visual look presets with live previews, plus every individual option so the
//! modern and classic elements can be freely combined.
use super::app::*;
use super::gfx::*;
use super::theme::{Theme, ACCENTS};
use crate::settings::*;
use crate::util::*;
use crate::ffi::{DT_WORDBREAK, DT_NOPREFIX};

const THEMES: [(&str, ThemeKind); 6] = [
    ("System", ThemeKind::System),
    ("Dark", ThemeKind::Dark),
    ("Light", ThemeKind::Light),
    ("Classic", ThemeKind::Classic),
    ("Midnight", ThemeKind::Midnight),
    ("High contrast", ThemeKind::HighContrast),
];

impl App {
    pub fn draw_settings(&mut self, body: Rect) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        self.hit(body, Hit::SettingsArea);
        let n0 = self.g.clip(body);
        let left = body.left + s(28);
        let width = (body.w() - s(56)).min(s(1000));
        let right = left + width;
        let mut y = body.top + s(16) - self.settings_scroll;
        let start_y = y;

        // ---------------- Look presets ----------------
        y = self.section_title(left, y, tr!("Look"), tr!("Pick a starting point, then fine-tune anything below. Modern and classic elements can be mixed freely."));
        let card_w = ((width - s(16) * 4) / 5).max(s(140));
        let card_h = s(150);
        for (i, name) in PRESETS.iter().enumerate() {
            let x = left + i as i32 * (card_w + s(16));
            let cr = rc(x, y, x + card_w, y + card_h);
            let sel = self.s.preset == i && self.preset_matches(i);
            let hov = self.hover == Hit::Preset(i);
            self.g.round_rect(cr, s(8), if hov { th.hover } else { blend(th.content, th.text, 0.03) }, Some(if sel { th.accent } else { th.content_border }));
            if sel {
                self.g.round_rect(cr.inset(1, 1), s(7), if hov { th.hover } else { blend(th.content, th.text, 0.03) }, Some(th.accent));
            }
            let pv = rc(cr.left + s(10), cr.top + s(10), cr.right - s(10), cr.bottom - s(36));
            self.draw_preset_preview(pv, i);
            self.g.text(rc(cr.left + s(10), cr.bottom - s(32), cr.right - s(10), cr.bottom - s(6)), name, if sel { F_UI_SEMI } else { F_UI }, th.text, AL_CENTER);
            self.hit(cr, Hit::Preset(i));
        }
        y += card_h + s(28);

        // ---------------- Appearance ----------------
        y = self.section_title(left, y, tr!("Appearance"), "");
        let theme_idx = THEMES.iter().position(|(_, k)| *k == self.s.theme).unwrap_or(0) as i32;
        y = self.seg_row(left, right, y, tr!("Theme"), tr!("Colours of the whole window"), 1, &THEMES.iter().map(|t| t.0).collect::<Vec<_>>(), theme_idx);
        y = self.accent_row(left, right, y);
        y = self.seg_row(left, right, y, tr!("Navigation"), tr!("Windows 11 sidebar or classic tabs"), 3, &[tr!("Sidebar"), tr!("Tabs")], (self.s.nav == NavStyle::Tabs) as i32);
        y = self.seg_row(left, right, y, tr!("Title bar"), tr!("Modern title bar with search, or the standard Windows frame"), 4, &[tr!("Modern"), tr!("Standard")], (self.s.title == TitleStyle::Standard) as i32);
        let gi = match self.s.graph {
            GraphStyle::Modern => 0,
            GraphStyle::Classic => 1,
            GraphStyle::Line => 2,
        };
        y = self.seg_row(left, right, y, tr!("Graph style"), tr!("Filled Windows 11 graphs, Windows 7 green phosphor grid, or plain lines"), 5, &[tr!("Modern"), tr!("Classic"), tr!("Line")], gi);
        let di = match self.s.density {
            Density::Compact => 0,
            Density::Normal => 1,
            Density::Comfortable => 2,
        };
        y = self.seg_row(left, right, y, tr!("Row density"), tr!("Height of list rows"), 6, &[tr!("Compact"), tr!("Normal"), tr!("Comfortable")], di);
        y = self.toggle_row(left, right, y, tr!("Heat map colours"), tr!("Shade resource columns by usage"), 7, self.s.heatmap);
        y = self.toggle_row(left, right, y, tr!("Smooth graphs"), tr!("Antialiased graphs and rounded corners (GDI+)"), 8, self.s.smooth_graphs);
        y = self.toggle_row(left, right, y, tr!("Menu bar"), tr!("Classic File / Options / View / Help menu"), 9, self.s.menu_bar);
        y = self.toggle_row(left, right, y, tr!("Status bar"), tr!("Processes, CPU and memory summary at the bottom"), 10, self.s.status_bar);
        y = self.toggle_row(left, right, y, tr!("Resource Monitor graph panel"), tr!("Live graphs on the right of the Resource Monitor page"), 18, self.s.resmon_graphs);
        y += s(12);

        // ---------------- Behaviour ----------------
        y = self.section_title(left, y, tr!("Behaviour"), "");
        let ii = match self.s.interval_ms {
            500 => 0,
            1000 => 1,
            4000 => 2,
            0 => 3,
            _ => 1,
        };
        y = self.seg_row(left, right, y, tr!("Update speed"), tr!("How often data is refreshed"), 11, &[tr!("High"), tr!("Normal"), tr!("Low"), tr!("Paused")], ii);
        let gi = match self.s.grouping {
            Grouping::ByType => 0,
            Grouping::Tree => 1,
            Grouping::Flat => 2,
        };
        y = self.seg_row(left, right, y, tr!("Processes grouping"), tr!("Group by type like Task Manager, show a parent/child tree, or a flat list"), 15, &[tr!("By type"), tr!("Tree"), tr!("Flat")], gi);
        y = self.seg_row(left, right, y, tr!("Default start page"), "", 12, &[tr!("Processes"), tr!("Performance"), tr!("Details"), tr!("Res. Monitor")], match self.s.start_page {
            P_PERF => 1,
            P_DETAILS => 2,
            P_RESMON => 3,
            _ => 0,
        });
        y = self.toggle_row(left, right, y, tr!("Always on top"), "", 13, self.s.always_on_top);
        y = self.toggle_row(left, right, y, tr!("Minimize on use"), tr!("Minimize after switching to or ending a task"), 14, self.s.minimize_on_use);
        y = self.toggle_row(left, right, y, tr!("CPU graph per logical processor"), "", 19, self.s.cpu_per_core);
        y = self.toggle_row(left, right, y, tr!("Show kernel times"), tr!("Second, darker series in CPU graphs"), 20, self.s.show_kernel);
        y += s(12);

        // ---------------- Data collection ----------------
        y = self.section_title(left, y, tr!("Data collection"), "");
        y = self.toggle_row(left, right, y, tr!("Kernel trace (ETW)"), tr!("Per-process network, per-file disk activity and per-address traffic, like Resource Monitor. Requires administrator."), 16, self.s.etw);
        y = self.toggle_row(left, right, y, tr!("GPU statistics"), tr!("Per-engine and per-process GPU usage from performance counters"), 17, self.s.collect_gpu);
        let status = if self.is_admin {
            tr!("Rusty Task Manager is running as administrator.")
        } else {
            tr!("Rusty Task Manager is not elevated: some processes, handles and the kernel trace are unavailable.")
        };
        self.g.text(rc(left, y, right - s(260), y + s(36)), status, F_UI, th.text2, AL_LEFT);
        if !self.is_admin {
            let br = rc(right - s(240), y + s(2), right, y + s(34));
            self.draw_button(br, tr!("Restart as administrator"), Some('\u{EA18}'), Hit::Cmd(Cmd::RunAsAdmin), true, true);
        }
        y += s(52);

        // ---------------- Default task manager ----------------
        y = self.section_title(left, y, tr!("Default task manager"), tr!("Open Rusty Task Manager from Ctrl+Shift+Esc, the taskbar menu, Ctrl+Alt+Del and every \"Task Manager\" shortcut."));
        if self.install_status.is_none() {
            self.install_status = Some(crate::sys::install::status());
        }
        let st = self.install_status.clone().unwrap_or_default();
        let dir = crate::sys::install::install_dir();
        let (label, desc) = if self.install_busy {
            (tr!("Working…").to_string(), tr!("Waiting for administrator permission and the installer to finish.").to_string())
        } else if st.redirected && st.installed_exists {
            (tr!("Rusty Task Manager is your task manager").to_string(), tf!("Installed in {0}", dir))
        } else if st.redirected {
            (tr!("Task Manager is redirected, but the installed copy is missing").to_string(), tr!("Ctrl+Shift+Esc will fail until you reinstall or restore Windows Task Manager.").to_string())
        } else if st.other {
            (tr!("Task Manager is redirected to another program").to_string(), st.debugger.clone().unwrap_or_default())
        } else {
            (tr!("Windows Task Manager is the default").to_string(), tr!("Copies Rusty Task Manager to Program Files and redirects Taskmgr.exe to it (asks for admin).").to_string())
        };
        let fr = self.row_frame(left, right, y, &label, &desc);
        let bh = s(32);
        let by = fr.top + (fr.h() - bh) / 2;
        let mut bx = fr.right - s(12);
        let mut buttons: Vec<(&str, char, Cmd)> = Vec::new();
        if st.redirected {
            buttons.push((tr!("Restore Windows Task Manager"), '\u{E7A7}', Cmd::Uninstall));
            if st.outdated || !st.installed_exists {
                buttons.push((tr!("Update installed copy"), '\u{E895}', Cmd::Install));
            }
        } else {
            buttons.push((tr!("Make Rusty Task Manager the default"), '\u{E7EF}', Cmd::Install));
        }
        for (lbl, g, cmd) in buttons {
            let bw = self.button_width(lbl, true);
            let br = rc(bx - bw, by, bx, by + bh);
            self.draw_button(br, lbl, Some(g), Hit::Cmd(cmd), !self.install_busy, true);
            bx -= bw + s(8);
        }
        y = fr.bottom + s(4) + s(12);

        // ---------------- About ----------------
        y = self.section_title(left, y, tr!("About"), "");
        let about = tf!("Rusty Task Manager {0}  —  written in Rust with zero crate dependencies. Rendering is GDI / GDI+; data comes straight from NtQuerySystemInformation, PDH, IP Helper and an ETW kernel session.", env!("CARGO_PKG_VERSION"));
        self.g.text(rc(left, y, right, y + s(40)), &about, F_UI, th.text2, DT_WORDBREAK | DT_NOPREFIX);
        y += s(60);
        self.settings_h = (y - start_y) - body.h() + s(20);
        self.g.unclip(n0);
    }

    fn preset_matches(&self, p: usize) -> bool {
        let mut t = self.s.clone();
        t.apply_preset(p);
        t.theme == self.s.theme && t.nav == self.s.nav && t.graph == self.s.graph && t.title == self.s.title && t.menu_bar == self.s.menu_bar && t.status_bar == self.s.status_bar
    }

    fn section_title(&mut self, left: i32, y: i32, title: &str, sub: &str) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        self.g.text(rc(left, y, left + s(600), y + s(28)), title, F_TITLE, th.text, AL_LEFT);
        let mut y = y + s(30);
        if !sub.is_empty() {
            self.g.text(rc(left, y, left + s(1000), y + s(20)), sub, F_UI, th.text2, AL_LEFT);
            y += s(28);
        }
        y
    }

    fn row_frame(&mut self, left: i32, right: i32, y: i32, label: &str, desc: &str) -> Rect {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let h = s(if desc.is_empty() { 48 } else { 58 });
        let r = rc(left, y, right, y + h - s(4));
        self.g.round_rect(r, s(6), blend(th.content, th.text, 0.035), None);
        if desc.is_empty() {
            self.g.text(rc(r.left + s(16), r.top, r.right, r.bottom), label, F_UI, th.text, AL_LEFT);
        } else {
            self.g.text(rc(r.left + s(16), r.top + s(8), r.right - s(380), r.top + s(28)), label, F_UI, th.text, AL_LEFT);
            self.g.text(rc(r.left + s(16), r.top + s(28), r.right - s(380), r.bottom - s(6)), desc, F_SMALL, th.text2, AL_LEFT);
        }
        r
    }

    fn seg_row(&mut self, left: i32, right: i32, y: i32, label: &str, desc: &str, id: u16, opts: &[&str], cur: i32) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let r = self.row_frame(left, right, y, label, desc);
        let widths: Vec<i32> = opts.iter().map(|o| self.g.text_width(o, F_UI) + s(24)).collect();
        let total: i32 = widths.iter().sum();
        let bh = s(30);
        let mut x = r.right - s(14) - total;
        let by = r.top + (r.h() - bh) / 2;
        let outer = rc(x - s(2), by - s(2), x + total + s(2), by + bh + s(2));
        self.g.round_rect(outer, s(6), th.input_bg, Some(th.input_border));
        for (i, o) in opts.iter().enumerate() {
            let br = rc(x, by, x + widths[i], by + bh);
            let sel = cur == i as i32;
            let hov = self.hover == Hit::Opt(id, i as i32);
            if sel {
                self.g.round_rect(br, s(4), th.accent, None);
            } else if hov {
                self.g.round_rect(br, s(4), th.hover, None);
            }
            self.g.text(br, o, F_UI, if sel { th.accent_text } else { th.text }, AL_CENTER);
            self.hit(br, Hit::Opt(id, i as i32));
            x += widths[i];
        }
        r.bottom + s(4)
    }

    fn toggle_row(&mut self, left: i32, right: i32, y: i32, label: &str, desc: &str, id: u16, on: bool) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let r = self.row_frame(left, right, y, label, desc);
        let tw = s(40);
        let thh = s(20);
        let tr = rc(r.right - s(16) - tw, r.top + (r.h() - thh) / 2, r.right - s(16), r.top + (r.h() - thh) / 2 + thh);
        let state = if on { tr!("On") } else { tr!("Off") };
        self.g.text(rc(tr.left - s(120), r.top, tr.left - s(10), r.bottom), state, F_UI, th.text, AL_RIGHT);
        if on {
            self.g.round_rect(tr, thh / 2, th.accent, None);
            let k = s(12);
            self.g.ellipse(rwh(tr.right - k - s(4), tr.top + (thh - k) / 2, k, k), th.accent_text);
        } else {
            self.g.round_rect(tr, thh / 2, th.content, Some(th.text2));
            let k = s(10);
            self.g.ellipse(rwh(tr.left + s(5), tr.top + (thh - k) / 2, k, k), th.text2);
        }
        self.hit(r, Hit::Opt(id, if on { 0 } else { 1 }));
        r.bottom + s(4)
    }

    fn accent_row(&mut self, left: i32, right: i32, y: i32) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let r = self.row_frame(left, right, y, tr!("Accent colour"), tr!("Selection, highlights and heat map tint"));
        let sw = s(26);
        let mut x = r.right - s(16) - (sw + s(8)) * ACCENTS.len() as i32;
        for (i, (_, c)) in ACCENTS.iter().enumerate() {
            let cr = rwh(x, r.top + (r.h() - sw) / 2, sw, sw);
            if self.s.accent == i {
                self.g.round_rect(cr.inset(-s(3), -s(3)), s(6), th.text, None);
                self.g.round_rect(cr.inset(-s(1), -s(1)), s(5), th.content, None);
            }
            self.g.round_rect(cr, s(4), *c, None);
            self.hit(cr, Hit::Opt(2, i as i32));
            x += sw + s(8);
        }
        r.bottom + s(4)
    }

    /// Miniature drawing of what a preset looks like.
    fn draw_preset_preview(&mut self, r: Rect, p: usize) {
        let mut ps = self.s.clone();
        ps.apply_preset(p);
        let pt = Theme::build(ps.theme, self.s.accent, ps.graph);
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        self.g.fill(r, pt.bg);
        let mut y = r.top;
        // title bar
        let tbh = s(10);
        if ps.title == TitleStyle::Standard {
            self.g.fill(rc(r.left, y, r.right, y + tbh), if pt.dark { rgb(40, 40, 40) } else if pt.classic { rgb(185, 209, 234) } else { rgb(255, 255, 255) });
        } else {
            self.g.fill(rc(r.left, y, r.right, y + tbh), pt.bg);
            self.g.round_rect(rc(r.left + r.w() / 3, y + s(2), r.right - r.w() / 3, y + tbh - s(1)), s(2), pt.input_bg, None);
        }
        y += tbh;
        if ps.menu_bar {
            self.g.fill(rc(r.left, y, r.right, y + s(6)), if pt.classic { rgb(255, 255, 255) } else { pt.bg });
            for k in 0..4 {
                self.g.fill(rwh(r.left + s(4) + k * s(12), y + s(2), s(8), s(2)), pt.text3);
            }
            y += s(6);
        }
        let mut bottom = r.bottom;
        if ps.status_bar {
            self.g.fill(rc(r.left, r.bottom - s(6), r.right, r.bottom), pt.status_bg);
            self.g.hline(r.left, r.right, r.bottom - s(6), pt.content_border);
            bottom -= s(6);
        }
        let content;
        if ps.nav == NavStyle::Sidebar {
            let sw = s(26);
            for k in 0..6 {
                let iy = y + s(4) + k * s(9);
                if k == 1 {
                    self.g.fill(rwh(r.left + s(2), iy - s(1), sw - s(4), s(7)), pt.selected);
                    self.g.fill(rwh(r.left + s(2), iy, s(1), s(5)), pt.accent);
                }
                self.g.fill(rwh(r.left + s(5), iy + s(1), sw - s(10), s(3)), pt.text3);
            }
            content = rc(r.left + sw, y, r.right, bottom);
        } else {
            let th_ = s(8);
            for k in 0..5 {
                let tx = r.left + s(2) + k * s(20);
                let tr = rwh(tx, y + s(1), s(18), th_ - s(1));
                if k == 1 {
                    self.g.fill(tr, pt.tab_active);
                    if pt.classic {
                        self.g.frame(tr, pt.tab_border);
                    } else {
                        self.g.fill(rwh(tx + s(4), y + th_ - s(2), s(10), s(1)), pt.accent);
                    }
                }
                self.g.fill(rwh(tx + s(4), y + s(3), s(10), s(2)), pt.text3);
            }
            content = rc(r.left, y + th_, r.right, bottom);
        }
        self.g.fill(content, pt.content);
        // mini performance view: list + graph
        let gr = rc(content.left + content.w() / 3, content.top + s(4), content.right - s(4), content.bottom - s(4));
        let (gbg, grid, line, fill) = pt.graph_colors(pt.cpu);
        self.g.fill(gr, gbg);
        if ps.graph == GraphStyle::Classic {
            let mut x = gr.left + s(6);
            while x < gr.right {
                self.g.vline(x, gr.top, gr.bottom, grid);
                x += s(6);
            }
            let mut yy = gr.top + s(6);
            while yy < gr.bottom {
                self.g.hline(gr.left, gr.right, yy, grid);
                yy += s(6);
            }
        }
        let data: Vec<f32> = (0..30).map(|i| (20.0 + 18.0 * ((i as f32) * 0.55).sin() + 10.0 * ((i as f32) * 1.7).cos()).max(2.0)).collect();
        let saved = self.g.smooth;
        self.g.smooth = self.s.smooth_graphs;
        let fill = if ps.graph == GraphStyle::Line { None } else if self.g.smooth { Some((line, 60u8)) } else { Some((fill, 255u8)) };
        self.g.series(gr.inset(1, 1), &data, 30, 60.0, line, fill, false, 1.0);
        self.g.smooth = saved;
        self.g.frame(gr, if ps.graph == GraphStyle::Classic { grid } else { blend(gbg, line, 0.6) });
        for k in 0..4 {
            let ly = content.top + s(5) + k * s(9);
            self.g.fill(rwh(content.left + s(4), ly, content.w() / 3 - s(10), s(6)), if k == 0 { pt.selected } else { blend(pt.content, pt.text, 0.08) });
        }
        self.g.frame(r, pt.content_border);
    }

    pub fn set_option(&mut self, id: u16, v: i32) {
        let mut reframe = false;
        match id {
            1 => self.s.theme = THEMES[v.clamp(0, 5) as usize].1,
            2 => self.s.accent = v as usize,
            3 => self.s.nav = if v == 1 { NavStyle::Tabs } else { NavStyle::Sidebar },
            4 => {
                self.s.title = if v == 1 { TitleStyle::Standard } else { TitleStyle::Modern };
                reframe = true;
            }
            5 => self.s.graph = [GraphStyle::Modern, GraphStyle::Classic, GraphStyle::Line][v.clamp(0, 2) as usize],
            6 => self.s.density = [Density::Compact, Density::Normal, Density::Comfortable][v.clamp(0, 2) as usize],
            7 => self.s.heatmap = v == 1,
            8 => self.s.smooth_graphs = v == 1,
            9 => self.s.menu_bar = v == 1,
            10 => self.s.status_bar = v == 1,
            11 => self.s.interval_ms = [500, 1000, 4000, 0][v.clamp(0, 3) as usize],
            12 => self.s.start_page = [P_PROCESSES, P_PERF, P_DETAILS, P_RESMON][v.clamp(0, 3) as usize],
            13 => self.s.always_on_top = v == 1,
            14 => self.s.minimize_on_use = v == 1,
            15 => self.s.grouping = [Grouping::ByType, Grouping::Tree, Grouping::Flat][v.clamp(0, 2) as usize],
            16 => self.s.etw = v == 1,
            17 => self.s.collect_gpu = v == 1,
            18 => self.s.resmon_graphs = v == 1,
            19 => {
                self.s.cpu_per_core = v == 1;
                self.cpu_logical = self.s.cpu_per_core;
            }
            20 => self.s.show_kernel = v == 1,
            _ => return,
        }
        self.apply_settings(reframe);
    }
}
