//! The Sedge look for webhookstudios' egui apps: the shared color themes (the same
//! themes.json the GTK apps use), Young Serif + Public Sans, Phosphor icons, and a few
//! widgets every app needs (icon buttons with tips, badges, the theme picker).
//!
//! Meant to be shared: Copied from Finch; Leaf uses it too.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Stroke, TextStyle, Ui, Vec2};
use serde::Deserialize;

pub use egui_phosphor::regular as icons;

// ---- palettes --------------------------------------------------------------------------------

#[derive(Deserialize)]
struct ThemesFile {
    themes: BTreeMap<String, ThemeDef>,
    accents: Vec<AccentDef>,
}

#[derive(Deserialize, Clone)]
struct ThemeDef {
    label: String,
    dark: Option<bool>,
    colors: Option<BTreeMap<String, String>>,
    light_colors: Option<BTreeMap<String, String>>,
    dark_colors: Option<BTreeMap<String, String>>,
}

#[derive(Deserialize, Clone)]
struct AccentDef {
    color: String,
    label: String,
}

/// Theme ids in the order the picker shows them (the file's own order).
const ORDER: &[&str] = &["sedge", "ember", "lantern", "midnight", "moss", "dusk", "slate", "meadow", "sky", "blossom", "driftwood", "birch"];

fn themes_file() -> &'static ThemesFile {
    static FILE: OnceLock<ThemesFile> = OnceLock::new();
    FILE.get_or_init(|| serde_json::from_str(include_str!("../assets/themes.json")).expect("themes.json"))
}

/// (id, label) of every theme.
pub fn themes() -> Vec<(&'static str, &'static str)> {
    let f = themes_file();
    ORDER.iter().filter_map(|id| f.themes.get(*id).map(|t| (*id, t.label.as_str()))).collect()
}

/// (color, label) of every accent; the first is "Theme color" with an empty color.
pub fn accents() -> Vec<(&'static str, &'static str)> {
    themes_file().accents.iter().map(|a| (a.color.as_str(), a.label.as_str())).collect()
}

fn parse_color(s: &str, over: Color32) -> Color32 {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#')
        && h.len() >= 6
    {
        let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
        return Color32::from_rgb(v(0), v(2), v(4));
    }
    // rgb(r g b / a%) — a translucent tint, flattened onto the color under it.
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|r| r.strip_suffix(')')) {
        let (rgb, alpha) = inner.split_once('/').unwrap_or((inner, "100%"));
        let n: Vec<f32> = rgb.split_whitespace().filter_map(|p| p.parse().ok()).collect();
        let a = alpha.trim().trim_end_matches('%').parse::<f32>().unwrap_or(100.0) / 100.0;
        if n.len() == 3 {
            return mix(over, Color32::from_rgb(n[0] as u8, n[1] as u8, n[2] as u8), a);
        }
    }
    over
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn luma(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

/// The resolved colors of the current look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub accent_bg: Color32,
    pub accent_fg: Color32,
    pub accent: Color32,
    pub window_bg: Color32,
    pub fg: Color32,
    pub view_bg: Color32,
    pub header_bg: Color32,
    pub sidebar_bg: Color32,
    pub card_bg: Color32,
    pub popover_bg: Color32,
    pub muted: Color32,
    pub line: Color32,
    /// Subtle fill for hovered rows and buttons.
    pub hover: Color32,
}

impl Palette {
    /// `scheme` is "system", "light" or "dark"; `system_dark` is what the desktop prefers.
    pub fn resolve(theme: &str, scheme: &str, accent: &str, system_dark: bool) -> Self {
        let f = themes_file();
        let def = f.themes.get(theme).or_else(|| f.themes.get("sedge")).unwrap();
        let (colors, dark) = match def.dark {
            Some(d) => (def.colors.clone().unwrap_or_default(), d),
            None => {
                let dark = match scheme {
                    "dark" => true,
                    "light" => false,
                    _ => system_dark,
                };
                (if dark { def.dark_colors.clone() } else { def.light_colors.clone() }.unwrap_or_default(), dark)
            }
        };
        let window_bg = parse_color(colors.get("window_bg").map(String::as_str).unwrap_or("#18201c"), Color32::BLACK);
        let c = |k: &str, fallback: Color32| colors.get(k).map(|v| parse_color(v, window_bg)).unwrap_or(fallback);
        let fg = c("window_fg", Color32::WHITE);
        let mut accent_bg = c("accent_bg", Color32::from_rgb(0x24, 0x72, 0x68));
        let mut accent_c = c("accent", accent_bg);
        let mut accent_fg = c("accent_fg", Color32::WHITE);
        if !accent.is_empty() {
            accent_bg = parse_color(accent, accent_bg);
            accent_c = if dark { mix(accent_bg, Color32::WHITE, 0.45) } else { mix(accent_bg, Color32::BLACK, 0.12) };
            accent_fg = if luma(accent_bg) > 0.55 { Color32::from_rgb(0x1a, 0x12, 0x06) } else { Color32::WHITE };
        }
        Self {
            dark,
            accent_bg,
            accent_fg,
            accent: accent_c,
            window_bg,
            fg,
            view_bg: c("view_bg", window_bg),
            header_bg: c("headerbar_bg", window_bg),
            sidebar_bg: c("sidebar_bg", window_bg),
            card_bg: c("card_bg", window_bg),
            popover_bg: c("popover_bg", window_bg),
            muted: c("muted", mix(fg, window_bg, 0.4)),
            line: c("line", mix(fg, window_bg, 0.8)),
            hover: mix(window_bg, fg, if dark { 0.08 } else { 0.06 }),
        }
    }

    /// The three colors a theme swatch shows: window, header, accent.
    pub fn swatch(theme: &str) -> (Color32, Color32, Color32) {
        let p = Self::resolve(theme, "light", "", false);
        (p.window_bg, p.header_bg, p.accent_bg)
    }
}

// ---- fonts and style ---------------------------------------------------------------------------

pub const DISPLAY: &str = "sedge-display";

pub fn display_family() -> FontFamily {
    FontFamily::Name(DISPLAY.into())
}

/// Text in Young Serif, for headings and titles.
pub fn display(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(display_family()).size(size)
}

/// Public Sans Regular and Bold, made from the variable font by tools/make-fonts.py (which
/// also drops its tight kerning next to spaces).
pub const PUBLIC_SANS: &[u8] = include_bytes!("../assets/PublicSans-Regular.ttf");
pub const PUBLIC_SANS_BOLD: &[u8] = include_bytes!("../assets/PublicSans-Bold.ttf");

/// A font tweak that picks a weight (100-900) of a variable font.
pub fn weight(w: f32) -> egui::FontTweak {
    egui::FontTweak { coords: egui::epaint::text::VariationCoords::new([(b"wght", w)]), ..Default::default() }
}

/// The Sedge fonts, for apps that add fonts of their own before calling `set_fonts`.
pub fn font_definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("public-sans".into(), Arc::new(FontData::from_static(PUBLIC_SANS)));
    fonts.font_data.insert(
        "young-serif".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/YoungSerif-Regular.ttf")).tweak(egui::FontTweak {
            y_offset_factor: 0.02,
            ..Default::default()
        })),
    );
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "public-sans".into());
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let mut display = vec!["young-serif".to_string(), "public-sans".to_string()];
    display.extend(fonts.families[&FontFamily::Proportional].iter().skip(1).cloned());
    fonts.families.insert(display_family(), display);
    fonts
}

pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
}

/// Applies a palette to egui's look: colors, roundness, spacing and text sizes.
pub fn apply(ctx: &egui::Context, p: &Palette) {
    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Body, FontId::proportional(14.5)),
        (TextStyle::Button, FontId::proportional(14.5)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
        (TextStyle::Heading, FontId::new(22.0, display_family())),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    style.spacing.slider_width = 112.0;
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_width = 8.0;
    style.interaction.selectable_labels = false;

    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.weak_text_color = Some(p.muted);
    v.panel_fill = p.window_bg;
    v.window_fill = p.popover_bg;
    v.faint_bg_color = p.card_bg;
    v.extreme_bg_color = p.view_bg;
    v.hyperlink_color = p.accent;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(12);
    v.selection.bg_fill = p.accent_bg;
    v.selection.stroke = Stroke::new(1.0, p.accent_fg);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    let radius = CornerRadius::same(8);
    let field = mix(p.window_bg, p.fg, if p.dark { 0.07 } else { 0.05 });
    let field_border = Stroke::new(1.0, mix(p.line, p.window_bg, 0.25));
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, p.window_bg, Stroke::new(1.0, p.line)),
        (&mut v.widgets.inactive, field, field_border),
        (&mut v.widgets.hovered, mix(p.window_bg, p.fg, if p.dark { 0.13 } else { 0.1 }), Stroke::new(1.0, p.muted)),
        (&mut v.widgets.active, mix(p.window_bg, p.fg, if p.dark { 0.18 } else { 0.14 }), Stroke::new(1.0, p.accent)),
        (&mut v.widgets.open, mix(p.window_bg, p.fg, if p.dark { 0.13 } else { 0.1 }), Stroke::new(1.0, p.accent)),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = stroke;
        w.corner_radius = radius;
        w.fg_stroke = Stroke::new(1.5, p.fg);
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.fg);
    v.widgets.inactive.fg_stroke = Stroke::new(1.5, mix(p.fg, p.window_bg, 0.1));
    style.visuals = v;
    ctx.set_global_style(style);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sedge-palette"), *p));
}

/// The palette last applied with [`apply`].
pub fn palette(ctx: &egui::Context) -> Palette {
    ctx.data(|d| d.get_temp(egui::Id::unique("sedge-palette")))
        .unwrap_or_else(|| Palette::resolve("sedge", "dark", "", true))
}

// ---- widgets -----------------------------------------------------------------------------------

/// A flat round button holding one icon, with a hover tip (and, when disabled, a tip that says
/// what to do first).
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> egui::Response {
    icon_button_sized(ui, icon, tip, 18.0, true, None)
}

pub fn icon_button_sized(ui: &mut Ui, icon: &str, tip: &str, size: f32, enabled: bool, disabled_tip: Option<&str>) -> egui::Response {
    let p = palette(ui.ctx());
    let side = size + 14.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    if ui.is_rect_visible(rect) {
        if enabled && (resp.hovered() || resp.has_focus()) {
            let fill = if resp.is_pointer_button_down_on() { mix(p.window_bg, p.fg, 0.18) } else { p.hover };
            ui.painter().circle_filled(rect.center(), side / 2.0, fill);
        }
        let color = if enabled { p.fg } else { mix(p.fg, p.window_bg, 0.6) };
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(size), color);
    }
    let tip_text = if enabled { tip.to_string() } else { disabled_tip.map(|d| format!("{tip} — {d}")).unwrap_or_else(|| tip.to_string()) };
    resp.on_hover_text(tip_text)
}

/// A filled accent circle with an icon (the main play button).
pub fn accent_button(ui: &mut Ui, icon: &str, tip: &str, side: f32) -> egui::Response {
    let p = palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() { mix(p.accent_bg, p.fg, 0.12) } else { p.accent_bg };
        ui.painter().circle_filled(rect.center(), side / 2.0, fill);
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(side * 0.45), p.accent_fg);
    }
    resp.on_hover_text(tip)
}

/// A small rounded label, e.g. "New".
pub fn badge(ui: &mut Ui, text: &str) {
    let p = palette(ui.ctx());
    egui::Frame::new()
        .fill(p.accent_bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| ui.label(RichText::new(text).size(11.5).strong().color(p.accent_fg)));
}

/// A text button with an accent fill.
pub fn suggested_button(ui: &mut Ui, text: &str) -> egui::Response {
    let p = palette(ui.ctx());
    ui.add(egui::Button::new(RichText::new(text).color(p.accent_fg).strong()).fill(p.accent_bg).corner_radius(CornerRadius::same(10)))
}

/// A soft card frame.
pub fn card(ui: &Ui) -> egui::Frame {
    let p = palette(ui.ctx());
    egui::Frame::new().fill(p.card_bg).corner_radius(CornerRadius::same(12)).stroke(Stroke::new(1.0, mix(p.line, p.window_bg, 0.4)))
}

/// Rounded pill button with proper contrast when selected.
pub fn pill(ui: &mut Ui, selected: bool, text: &str) -> egui::Response {
    let p = palette(ui.ctx());
    let bg = if selected { p.accent_bg } else { mix(p.window_bg, p.fg, if p.dark { 0.08 } else { 0.05 }) };
    let fg = if selected { p.accent_fg } else { p.fg };
    let stroke = if selected { Stroke::NONE } else { Stroke::new(1.0, mix(p.line, p.window_bg, 0.35)) };
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).strong().color(fg))
            .wrap_mode(egui::TextWrapMode::Extend)
            .fill(bg)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(99)),
    )
}

/// Compact rounded filter chip with proper selected text contrast.
pub fn pill_small(ui: &mut Ui, selected: bool, text: &str) -> egui::Response {
    let p = palette(ui.ctx());
    let bg = if selected { p.accent_bg } else { mix(p.window_bg, p.fg, if p.dark { 0.08 } else { 0.05 }) };
    let fg = if selected { p.accent_fg } else { p.fg };
    let stroke = if selected { Stroke::NONE } else { Stroke::new(1.0, mix(p.line, p.window_bg, 0.35)) };
    let btn = egui::Button::new(RichText::new(text).size(12.0).color(fg))
        .wrap_mode(egui::TextWrapMode::Extend)
        .fill(bg)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(99))
        .min_size(Vec2::new(0.0, 24.0));
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(10.0, 3.0);
        ui.add(btn)
    })
    .inner
}

/// Full-width equal-segment switcher inside a recessed track. Zero clipping and always legible.
pub fn segmented<T: Copy + PartialEq>(ui: &mut Ui, id: &str, current: &mut T, items: &[(T, &str)]) -> bool {
    let mut changed = false;
    if items.is_empty() {
        return false;
    }
    let p = palette(ui.ctx());
    let avail_w = ui.available_width().max(80.0);
    let height = 32.0;
    let (track_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, height), egui::Sense::hover());
    let track_bg = mix(p.window_bg, p.fg, if p.dark { 0.08 } else { 0.06 });
    ui.painter().rect_filled(track_rect, CornerRadius::same(10), track_bg);
    ui.painter().rect_stroke(track_rect, CornerRadius::same(10), Stroke::new(1.0, mix(p.line, p.window_bg, 0.4)), egui::StrokeKind::Inside);

    let pad = 3.0;
    let inner = track_rect.shrink(pad);
    let seg_w = inner.width() / items.len() as f32;

    for (idx, &(val, label)) in items.iter().enumerate() {
        let seg_rect = egui::Rect::from_min_size(
            egui::pos2(inner.min.x + idx as f32 * seg_w, inner.min.y),
            Vec2::new(seg_w, inner.height()),
        );
        let resp = ui.interact(seg_rect, ui.make_persistent_id(id).with(idx), egui::Sense::click());
        let selected = *current == val;
        if selected {
            ui.painter().rect_filled(seg_rect, CornerRadius::same(8), p.accent_bg);
        } else if resp.hovered() {
            ui.painter().rect_filled(seg_rect, CornerRadius::same(8), p.hover);
        }
        let fg = if selected { p.accent_fg } else { p.fg };
        let font = if selected { FontId::proportional(13.0) } else { FontId::proportional(12.5) };
        ui.painter().text(seg_rect.center(), egui::Align2::CENTER_CENTER, label, font, fg);
        if resp.clicked() && !selected {
            *current = val;
            changed = true;
        }
    }
    changed
}

/// Clean rounded section card with an optional title header.
/// Strictly constrains its inner width so it never expands parent side panels.
pub fn section_card(ui: &mut Ui, title: &str, add_contents: impl FnOnce(&mut Ui)) {
    let p = palette(ui.ctx());
    let outer_w = ui.max_rect().width().min(ui.available_width()).max(120.0);
    let inner_w = (outer_w - 22.0).max(100.0);
    egui::Frame::new()
        .fill(p.card_bg)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0, mix(p.line, p.window_bg, 0.35)))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            if !title.is_empty() {
                ui.add(egui::Label::new(RichText::new(title).size(12.5).strong().color(p.accent)).wrap());
                ui.add_space(6.0);
            }
            add_contents(ui);
        });
}

/// What a theme picker changed.
#[derive(Default)]
pub struct PickerChange {
    pub changed: bool,
}

/// Shared Sedge suite theme settings stored under the user's config folder
/// (`webhookstudios/theme.json`, e.g. `~/.config/webhookstudios/theme.json` on Linux).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SharedTheme {
    pub theme: String,
    pub scheme: String,
    pub accent: String,
    pub apply_to_all: bool,
}

impl Default for SharedTheme {
    fn default() -> Self {
        Self {
            theme: "sedge".to_string(),
            scheme: "system".to_string(),
            accent: String::new(),
            apply_to_all: true,
        }
    }
}

impl SharedTheme {
    /// Path to the shared `webhookstudios/theme.json` file.
    pub fn path() -> Option<std::path::PathBuf> {
        dirs::config_dir().map(|d| d.join("webhookstudios").join("theme.json"))
    }

    /// Loads the shared theme file if present.
    pub fn load() -> Option<Self> {
        let p = Self::path()?;
        let data = std::fs::read_to_string(p).ok()?;
        serde_json::from_str(&data).ok()
    }

    /// Saves the shared theme file atomically.
    pub fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, json);
            }
        }
    }
}

/// Light/Dark/System choice, theme swatches and accent colors — the picker every Sedge app puts
/// in its main menu.
pub fn theme_picker(ui: &mut Ui, theme: &mut String, scheme: &mut String, accent: &mut String) -> PickerChange {
    theme_picker_inner(ui, theme, scheme, accent, None)
}

/// Theme picker with an "Apply to all apps" switch that syncs with `webhookstudios/theme.json`.
pub fn theme_picker_with_shared(
    ui: &mut Ui,
    theme: &mut String,
    scheme: &mut String,
    accent: &mut String,
    apply_to_all: &mut bool,
) -> PickerChange {
    theme_picker_inner(ui, theme, scheme, accent, Some(apply_to_all))
}

fn theme_picker_inner(
    ui: &mut Ui,
    theme: &mut String,
    scheme: &mut String,
    accent: &mut String,
    apply_to_all: Option<&mut bool>,
) -> PickerChange {
    let p = palette(ui.ctx());
    let mut out = PickerChange::default();
    ui.set_width(268.0);
    if let Some(shared) = apply_to_all {
        ui.horizontal(|ui| {
            let mut v = *shared;
            if ui
                .checkbox(&mut v, RichText::new("Apply to all apps").size(12.5))
                .on_hover_text("Keep the same Sedge look across all webhookstudios apps")
                .changed()
            {
                *shared = v;
                out.changed = true;
            }
        });
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        let idle_fill = mix(p.window_bg, p.fg, if p.dark { 0.08 } else { 0.05 });
        for (id, icon, tip) in [("system", icons::CIRCLE_HALF, "Follow the system"), ("light", icons::SUN, "Light"), ("dark", icons::MOON, "Dark")] {
            let on = scheme == id;
            let b = egui::Button::new(RichText::new(icon).size(17.0).color(if on { p.accent_fg } else { p.fg }))
                .fill(if on { p.accent_bg } else { idle_fill })
                .min_size(Vec2::new(82.0, 32.0))
                .corner_radius(CornerRadius::same(10));
            if ui.add(b).on_hover_text(tip).clicked() && !on {
                *scheme = id.to_string();
                out.changed = true;
            }
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new("Theme").small().color(p.muted));
    egui::Grid::new("sedge-themes").spacing(Vec2::new(8.0, 8.0)).show(ui, |ui| {
        for (i, (id, label)) in themes().into_iter().enumerate() {
            let (win, head, acc) = Palette::swatch(id);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(58.0, 40.0), egui::Sense::click());
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(8), win);
            let top = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), 11.0));
            painter.rect_filled(top, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, head);
            painter.circle_filled(rect.right_bottom() - Vec2::new(13.0, 12.0), 6.5, acc);
            let selected = theme == id;
            let stroke = if selected { Stroke::new(2.5, p.accent) } else if resp.hovered() { Stroke::new(1.5, p.muted) } else { Stroke::new(1.0, p.line) };
            painter.rect_stroke(rect, CornerRadius::same(8), stroke, egui::StrokeKind::Outside);
            if resp.on_hover_text(label).clicked() && !selected {
                *theme = id.to_string();
                out.changed = true;
            }
            if i % 4 == 3 {
                ui.end_row();
            }
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new("Color").small().color(p.muted));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        let theme_accent = Palette::resolve(theme, scheme, "", p.dark).accent_bg;
        for (color, label) in accents() {
            let c = if color.is_empty() { theme_accent } else { parse_color(color, theme_accent) };
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
            ui.painter().circle_filled(rect.center(), 10.0, c);
            if color.is_empty() {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icons::PALETTE, FontId::proportional(12.0), Color32::WHITE);
            }
            let selected = accent == color;
            if selected {
                ui.painter().circle_stroke(rect.center(), 12.0, Stroke::new(2.0, p.fg));
            }
            if resp.on_hover_text(label).clicked() && !selected {
                *accent = color.to_string();
                out.changed = true;
            }
        }
    });
    out
}
