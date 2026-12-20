//! The shared theme: one look for every Sedge app, with a per-app way out.
//!
//! Files, in the user's config folder (`~/.config` on Linux, `%APPDATA%` on Windows,
//! `~/Library/Application Support` on Mac), under `webhookstudios/`:
//!
//! - `theme.json`: the shared look, `{"version":1,"theme":"sedge","scheme":"system","accent":"","by":"<app id>"}`
//! - `apps/<app id>.json`: one per app, `{"name":"Glint","follow":true}`. Each app writes only its own,
//!   so two apps never overwrite each other; Grove reads them all and can turn `follow` back on.
//! - `welcome.json`: written when the once-ever "Pick a look" popup has been shown in any app.
//! - `grove.json`: Grove writes how to start it, for the "Manage in Grove" link.
//!
//! In an app (its settings keep `theme`, `scheme` and `accent` as before):
//!
//! ```ignore
//! let follower = kit::shared::Follower::new(APP_ID, "Glint", &mut s.theme, &mut s.scheme, &mut s.accent, settings_file_existed);
//! // every frame, before the palette is resolved:
//! if follower.poll(ctx, &mut s.theme, &mut s.scheme, &mut s.accent) { /* save settings */ }
//! // in the main menu (its popup should close on a click outside only):
//! if kit::shared::theme_section(ui, &mut follower, &mut s.theme, &mut s.scheme, &mut s.accent).changed { /* save */ }
//! // once per frame, after the panels:
//! if kit::shared::overlays(ctx, &mut follower, &mut s.theme, &mut s.scheme, &mut s.accent).changed { /* save */ }
//! ```
//!
//! This file is copied into each app's sedge-kit by sedge-design/sync.py. Change it there.

use crate::themes;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A theme choice: theme id, light/dark/system, accent ("" = the theme's own).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub theme: String,
    pub scheme: String,
    pub accent: String,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            theme: "sedge".into(),
            scheme: "system".into(),
            accent: String::new(),
        }
    }
}

impl Look {
    pub fn of(theme: &str, scheme: &str, accent: &str) -> Self {
        Self {
            theme: theme.into(),
            scheme: scheme.into(),
            accent: accent.into(),
        }
        .clean()
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Unknown themes and schemes fall back to the defaults.
    pub fn clean(mut self) -> Self {
        if !themes().iter().any(|(id, _)| *id == self.theme) {
            self.theme = "sedge".into();
        }
        if !matches!(self.scheme.as_str(), "system" | "light" | "dark") {
            self.scheme = "system".into();
        }
        self
    }

    pub fn put(&self, theme: &mut String, scheme: &mut String, accent: &mut String) {
        theme.clone_from(&self.theme);
        scheme.clone_from(&self.scheme);
        accent.clone_from(&self.accent);
    }

    /// The theme's display name, e.g. "Ember".
    pub fn label(&self) -> &'static str {
        theme_label(&self.theme)
    }
}

pub fn theme_label(id: &str) -> &'static str {
    themes()
        .into_iter()
        .find(|(t, _)| *t == id)
        .map_or("Sedge", |(_, l)| l)
}

// ---------------------------------------------------------------- files

#[cfg(target_os = "windows")]
fn config_home() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(target_os = "macos")]
fn config_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

/// The `webhookstudios` folder in the user's config folder.
pub fn dir() -> Option<PathBuf> {
    config_home().map(|d| d.join("webhookstudios"))
}

fn theme_path() -> Option<PathBuf> {
    dir().map(|d| d.join("theme.json"))
}

fn apps_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("apps"))
}

fn app_path(app_id: &str) -> Option<PathBuf> {
    apps_dir().map(|d| d.join(format!("{app_id}.json")))
}

fn read(path: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Writes a `.tmp` file and renames it over the real one, so a reader never sees half a file.
fn write(path: &Path, map: Map<String, Value>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    let Ok(text) = serde_json::to_string_pretty(&Value::Object(map)) else {
        return;
    };
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn now_secs() -> u64 {
    UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs())
}

/// The shared look, if anyone has set one.
pub fn load_shared() -> Option<Look> {
    let m = read(&theme_path()?)?;
    let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Some(
        Look {
            theme: s("theme"),
            scheme: s("scheme"),
            accent: s("accent"),
        }
        .clean(),
    )
}

/// Makes `look` the shared look; every app that follows switches to it.
pub fn save_shared(look: &Look, by: &str) {
    let Some(p) = theme_path() else { return };
    let mut m = read(&p).unwrap_or_default();
    m.remove("apply_to_all"); // an older format kept the per-app switch here
    m.insert("version".into(), json!(1));
    m.insert("theme".into(), json!(look.theme));
    m.insert("scheme".into(), json!(look.scheme));
    m.insert("accent".into(), json!(look.accent));
    m.insert("by".into(), json!(by));
    write(&p, m);
}

/// Whether an app follows the shared look; `None` if it has never said.
pub fn load_follow(app_id: &str) -> Option<bool> {
    read(&app_path(app_id)?)?
        .get("follow")
        .and_then(Value::as_bool)
}

pub fn save_follow(app_id: &str, name: &str, follow: bool) {
    let Some(p) = app_path(app_id) else { return };
    let mut m = read(&p).unwrap_or_default();
    m.insert("name".into(), json!(name));
    m.insert("follow".into(), json!(follow));
    write(&p, m);
}

/// One app as Grove sees it.
#[derive(Clone, Debug)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub follow: bool,
}

/// Every app that has joined the shared theme, sorted by name.
pub fn list_apps() -> Vec<AppEntry> {
    let mut out = Vec::new();
    let Some(d) = apps_dir() else { return out };
    let Ok(rd) = std::fs::read_dir(d) else {
        return out;
    };
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let Some(m) = read(&path) else { continue };
        let name = m.get("name").and_then(Value::as_str).map_or_else(
            || id.rsplit('.').next().unwrap_or(&id).to_string(),
            str::to_string,
        );
        out.push(AppEntry {
            id,
            name,
            follow: m.get("follow").and_then(Value::as_bool).unwrap_or(true),
        });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

pub fn welcome_shown() -> bool {
    dir().is_some_and(|d| d.join("welcome.json").exists())
}

pub fn mark_welcome(by: &str) {
    if let Some(d) = dir() {
        let mut m = Map::new();
        m.insert("shown_by".into(), json!(by));
        m.insert("at".into(), json!(now_secs()));
        write(&d.join("welcome.json"), m);
    }
}

/// Grove calls this at startup so other apps can open its Appearance page.
pub fn register_grove(exe: &Path, args: &[&str]) {
    if let Some(d) = dir() {
        let mut m = Map::new();
        m.insert("exe".into(), json!(exe.to_string_lossy()));
        m.insert("args".into(), json!(args));
        write(&d.join("grove.json"), m);
    }
}

fn grove_command() -> Option<(PathBuf, Vec<String>)> {
    let m = read(&dir()?.join("grove.json"))?;
    let exe = PathBuf::from(m.get("exe")?.as_str()?);
    if !exe.exists() {
        return None;
    }
    let args = m
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some((exe, args))
}

/// Starts Grove on its Appearance page. False when Grove isn't installed.
pub fn open_grove() -> bool {
    match grove_command() {
        Some((exe, args)) => std::process::Command::new(exe).args(args).spawn().is_ok(),
        None => false,
    }
}

fn mtime(p: &Option<PathBuf>) -> Option<SystemTime> {
    p.as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
}

// ---------------------------------------------------------------- the follower

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Modal {
    Welcome,
    Change,
}

/// Keeps one app in step with the shared look.
pub struct Follower {
    pub app_id: String,
    pub name: String,
    /// True when this app follows the shared look ("Apply to all apps").
    pub follow: bool,
    /// The themes area in the menu; starts closed each run.
    pub open: bool,
    /// How many apps follow the shared look, and whether Grove is there to open.
    pub following: usize,
    pub grove: bool,
    /// Show "Using your … theme" once (this app just joined an existing shared look).
    pub greet: bool,
    pub greet_until: Option<Instant>,
    /// The once-ever popup or the theme dialog, when one is showing.
    pub modal: Option<Modal>,
    dirty: Arc<AtomicBool>,
    watching: bool,
    /// Goes up by one each time any of the shared files changed (Grove uses it to refresh its list).
    pub changes: u64,
}

impl Follower {
    /// `existing_user`: the app had saved settings before (so this is an update, not a new install).
    /// Nobody's look changes on update: an app whose look differs from the shared one keeps its own.
    pub fn new(
        app_id: &str,
        name: &str,
        theme: &mut String,
        scheme: &mut String,
        accent: &mut String,
        existing_user: bool,
    ) -> Self {
        let own = Look::of(theme, scheme, accent);
        let mut greet = false;
        let mut welcome = false;
        let follow = match load_follow(app_id) {
            Some(f) => f,
            None => {
                let f = match load_shared() {
                    None => {
                        // The first app with the shared theme: its look becomes the shared one.
                        welcome = !existing_user && own.is_default() && !welcome_shown();
                        save_shared(&own, app_id);
                        true
                    }
                    Some(sh) if sh == own => true,
                    Some(sh) if !existing_user => {
                        greet = !sh.is_default();
                        true
                    }
                    Some(_) => false,
                };
                save_follow(app_id, name, f);
                f
            }
        };
        if let Some(sh) = load_shared().filter(|_| follow) {
            sh.put(theme, scheme, accent);
        }
        Self {
            app_id: app_id.into(),
            name: name.into(),
            follow,
            open: false,
            following: count_following(),
            grove: grove_command().is_some(),
            greet,
            greet_until: None,
            modal: welcome.then_some(Modal::Welcome),
            dirty: Arc::new(AtomicBool::new(false)),
            watching: false,
            changes: 0,
        }
    }

    /// Picks up changes other apps (or Grove) made. True when this app's look changed.
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        theme: &mut String,
        scheme: &mut String,
        accent: &mut String,
    ) -> bool {
        if !self.watching {
            self.watching = true;
            self.watch(ctx.clone());
        }
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return false;
        }
        self.changes += 1;
        self.following = count_following();
        self.grove = grove_command().is_some();
        if let Some(f) = load_follow(&self.app_id) {
            self.follow = f;
        }
        if let Some(sh) =
            load_shared().filter(|sh| self.follow && *sh != Look::of(theme, scheme, accent))
        {
            sh.put(theme, scheme, accent);
            return true;
        }
        false
    }

    /// A small thread looks at the files' times once a second and wakes the app when one changed.
    fn watch(&self, ctx: egui::Context) {
        let dirty = Arc::clone(&self.dirty);
        let paths = [
            theme_path(),
            apps_dir(),
            app_path(&self.app_id),
            dir().map(|d| d.join("grove.json")),
        ];
        let _ = std::thread::Builder::new()
            .name("sedge-shared-theme".into())
            .spawn(move || {
                let mut last: Vec<_> = paths.iter().map(mtime).collect();
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let now: Vec<_> = paths.iter().map(mtime).collect();
                    if now != last {
                        last = now;
                        dirty.store(true, Ordering::Relaxed);
                        ctx.request_repaint();
                    }
                }
            });
    }

    /// Call after the user picked a theme, light/dark or color in this app.
    pub fn picked(&self, theme: &str, scheme: &str, accent: &str) {
        if self.follow {
            save_shared(&Look::of(theme, scheme, accent), &self.app_id);
        }
    }

    /// "Apply to all apps" turned on or off. Turning it on makes this app's look the shared one.
    pub fn set_follow(&mut self, on: bool, theme: &str, scheme: &str, accent: &str) {
        self.follow = on;
        if on {
            save_shared(&Look::of(theme, scheme, accent), &self.app_id);
        }
        save_follow(&self.app_id, &self.name, on);
        self.following = count_following();
    }

    /// Opens the theme dialog (for apps without a menu, or a "Theme…" item).
    pub fn open_dialog(&mut self) {
        self.modal = Some(Modal::Change);
    }
}

fn count_following() -> usize {
    list_apps().iter().filter(|a| a.follow).count()
}

// ---------------------------------------------------------------- widgets
// Everything above this line is also copied, alone, into apps with their own theme crate
// (Fireside); they draw the switch and the popup themselves.

use crate::{Palette, PickerChange, icons, mix, palette, theme_picker};
use egui::{Color32, CornerRadius, FontId, RichText, Sense, Stroke, Ui, Vec2};

/// A small on/off switch.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let p = palette(ui.ctx());
    let size = Vec2::new(38.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let off_fill = mix(p.window_bg, p.fg, if p.dark { 0.28 } else { 0.22 });
    let fill = mix(off_fill, p.accent_bg, t);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(11), fill);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    painter.circle_filled(egui::pos2(x, rect.center().y), 8.0, Color32::WHITE);
    if resp.hovered() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(11),
            Stroke::new(1.0, p.muted),
            egui::StrokeKind::Outside,
        );
    }
    resp
}

/// A small status tag: "Follows" (tinted) or "Own theme" / "Not updated" (plain).
pub fn status_pill(ui: &mut Ui, text: &str, tinted: bool) {
    let p = palette(ui.ctx());
    let (fill, color) = if tinted {
        (mix(p.view_bg, p.accent_bg, 0.2), p.accent)
    } else {
        (mix(p.view_bg, p.fg, 0.08), p.muted)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(11.5), color);
    let (rect, _) = ui.allocate_exact_size(galley.size() + Vec2::new(16.0, 5.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
}

/// The "Apply to all apps" row that sits under the picker.
pub fn follow_row(
    ui: &mut Ui,
    f: &mut Follower,
    theme: &str,
    scheme: &str,
    accent: &str,
) -> PickerChange {
    let p = palette(ui.ctx());
    let mut out = PickerChange::default();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Apply to all apps").size(13.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let line = if f.follow {
                    match f.following {
                        0 | 1 => "Apps you install later use it too".to_string(),
                        n => format!("{n} apps follow"),
                    }
                } else {
                    format!("Only {} uses this look", f.name)
                };
                ui.label(RichText::new(line).size(11.5).color(p.muted));
                if f.grove {
                    ui.label(RichText::new("·").size(11.5).color(p.muted));
                    let link = ui.add(
                        egui::Label::new(
                            RichText::new("Manage in Grove")
                                .size(11.5)
                                .color(p.accent)
                                .strong(),
                        )
                        .sense(Sense::click()),
                    );
                    if link
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        open_grove();
                    }
                }
            });
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut on = f.follow;
            if toggle(ui, &mut on)
                .on_hover_text("Keep the same look in every Sedge app")
                .changed()
            {
                f.set_follow(on, theme, scheme, accent);
                out.changed = true;
            }
        });
    });
    out
}

/// The picker plus the "Apply to all apps" row, with no header (for dialogs and settings pages).
pub fn picker(
    ui: &mut Ui,
    f: &mut Follower,
    theme: &mut String,
    scheme: &mut String,
    accent: &mut String,
) -> PickerChange {
    let mut out = theme_picker(ui, theme, scheme, accent);
    if out.changed {
        f.picked(theme, scheme, accent);
    }
    ui.add_space(6.0);
    ui.separator();
    if follow_row(ui, f, theme, scheme, accent).changed {
        out.changed = true;
    }
    out
}

/// The themes area for an app's main menu: a "Themes · Ember" header that opens the picker.
pub fn theme_section(
    ui: &mut Ui,
    f: &mut Follower,
    theme: &mut String,
    scheme: &mut String,
    accent: &mut String,
) -> PickerChange {
    let p = palette(ui.ctx());
    let width = ui.available_width().max(268.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    if resp.clicked() {
        f.open = !f.open;
    }
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(7), p.hover);
    }
    let y = rect.center().y;
    let chev = if f.open {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    painter.text(
        egui::pos2(rect.left() + 8.0, y),
        egui::Align2::LEFT_CENTER,
        chev,
        FontId::proportional(12.0),
        p.muted,
    );
    painter.text(
        egui::pos2(rect.left() + 26.0, y),
        egui::Align2::LEFT_CENTER,
        icons::PALETTE,
        FontId::proportional(15.0),
        p.fg,
    );
    let title = painter.text(
        egui::pos2(rect.left() + 48.0, y),
        egui::Align2::LEFT_CENTER,
        "Themes  ·  ",
        FontId::proportional(13.5),
        p.fg,
    );
    painter.text(
        egui::pos2(title.right(), y),
        egui::Align2::LEFT_CENTER,
        theme_label(theme),
        egui::FontId::new(13.5, egui::FontFamily::Proportional),
        p.fg,
    );
    // A small swatch of the current look.
    let (win, head, acc) = Palette::swatch(theme);
    let sw =
        egui::Rect::from_center_size(egui::pos2(rect.right() - 16.0, y), Vec2::new(18.0, 16.0));
    painter.rect_filled(sw, CornerRadius::same(4), win);
    painter.rect_filled(
        egui::Rect::from_min_size(sw.min, Vec2::new(sw.width(), 5.0)),
        CornerRadius {
            nw: 4,
            ne: 4,
            sw: 0,
            se: 0,
        },
        head,
    );
    painter.circle_filled(sw.right_bottom() - Vec2::new(5.0, 5.0), 3.0, acc);
    painter.rect_stroke(
        sw,
        CornerRadius::same(4),
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Outside,
    );
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let _ = resp;
    let mut out = PickerChange::default();
    if f.open {
        ui.add_space(4.0);
        out = picker(ui, f, theme, scheme, accent);
        ui.add_space(2.0);
    }
    out
}

/// The once-ever "Pick a look" popup, the theme dialog, and the short "Using your Ember theme" note
/// an app shows the first time it starts in an existing shared look. Call once per frame.
pub fn overlays(
    ctx: &egui::Context,
    f: &mut Follower,
    theme: &mut String,
    scheme: &mut String,
    accent: &mut String,
) -> PickerChange {
    let mut out = PickerChange::default();
    let p = palette(ctx);

    if f.greet {
        f.greet = false;
        f.greet_until = Some(Instant::now() + Duration::from_secs(7));
    }
    if let Some(until) = f.greet_until {
        if Instant::now() >= until || f.modal.is_some() {
            f.greet_until = None;
        } else {
            ctx.request_repaint_after(until - Instant::now());
            egui::Area::new(egui::Id::unique("sedge-theme-greet"))
                .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -24.0))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    let bg = mix(p.fg, p.window_bg, 0.12);
                    egui::Frame::new()
                        .fill(bg)
                        .corner_radius(CornerRadius::same(18))
                        .inner_margin(egui::Margin {
                            left: 16,
                            right: 10,
                            top: 8,
                            bottom: 8,
                        })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Using your {} theme",
                                        theme_label(theme)
                                    ))
                                    .color(p.window_bg),
                                );
                                let change = egui::Button::new(
                                    RichText::new("Change").strong().color(p.accent_fg),
                                )
                                .fill(p.accent_bg)
                                .corner_radius(CornerRadius::same(12));
                                if ui.add(change).clicked() {
                                    f.modal = Some(Modal::Change);
                                    f.greet_until = None;
                                }
                            });
                        });
                });
        }
    }

    if let Some(kind) = f.modal {
        // The popup is once ever across all apps: the mark goes down as soon as it shows.
        if kind == Modal::Welcome && !welcome_shown() {
            mark_welcome(&f.app_id);
        }
        let mut done = false;
        let resp = egui::Modal::new(egui::Id::unique("sedge-theme-modal")).frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(20))).show(ctx, |ui| {
            ui.set_width(300.0);
            let title = if kind == Modal::Welcome { "Pick a look" } else { "Theme" };
            ui.label(crate::display(title, 20.0));
            ui.add_space(2.0);
            let note = if kind == Modal::Welcome {
                "It applies to every Sedge app, including ones you install later. You can change it in any app's menu."
            } else {
                "Change it here, or in any app's menu."
            };
            ui.label(RichText::new(note).size(12.0).color(p.muted));
            ui.add_space(8.0);
            let change = if kind == Modal::Welcome {
                let c = theme_picker(ui, theme, scheme, accent);
                if c.changed {
                    f.picked(theme, scheme, accent);
                }
                c
            } else {
                picker(ui, f, theme, scheme, accent)
            };
            if change.changed {
                out.changed = true;
            }
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::suggested_button(ui, "Done").clicked() {
                    done = true;
                }
            });
        });
        if done || resp.should_close() {
            f.modal = None;
        }
    }
    out
}
