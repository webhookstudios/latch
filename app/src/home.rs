//! Sedge Start Screen for Latch: hero row, 2-column template cards, and recent relay configs.

use egui::{
    Align, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    Ui, Vec2,
};
use latch_core::templates::TEMPLATES;
use sedge_kit::{self as kit, icons};

use crate::app::{Action, LatchApp, Screen};

pub fn show_home(ui: &mut Ui, app: &mut LatchApp) {
    let p = kit::palette(ui.ctx());

    ScrollArea::vertical().show(ui, |ui| {
        ui.add_space(32.0);
        let avail = ui.available_width();
        let col_w = avail.clamp(540.0, 980.0);
        let pad = ((avail - col_w) * 0.5).max(20.0);

        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(col_w);

                // Hero row
                ui.horizontal(|ui| {
                    if let Some(icon) = &app.icon {
                        ui.image(egui::load::SizedTexture::new(icon.id(), Vec2::splat(54.0)));
                        ui.add_space(12.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(kit::display("Latch", 34.0));
                        ui.label(
                            RichText::new("Build, test, and run webhooks on your own computer.")
                                .color(p.muted),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if kit::suggested_button(ui, &format!("{}  New project", icons::PLUS))
                            .clicked()
                        {
                            app.actions.push(Action::NewFromTemplate("catch-inspect"));
                        }
                        if ui
                            .button(format!("{}  Open project…", icons::FOLDER_OPEN))
                            .clicked()
                        {
                            app.actions.push(Action::OpenDialog);
                        }
                        if app.has_opened_workspace && ui.button("Back to studio").clicked() {
                            app.screen = Screen::Workspace;
                        }
                    });
                });

                ui.add_space(28.0);

                // Starter templates
                ui.label(kit::display("Start a webhook relay", 22.0));
                ui.add_space(10.0);
                let cols = if col_w >= 760.0 { 2 } else { 1 };
                let card_w = (col_w - (cols as f32 - 1.0) * 12.0) / cols as f32;

                egui::Grid::new("latch-home-templates")
                    .spacing(Vec2::splat(12.0))
                    .show(ui, |ui| {
                        for (i, tmpl) in TEMPLATES.iter().enumerate() {
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, 90.0), Sense::click());
                            let fill = if resp.hovered() { p.hover } else { p.card_bg };
                            let stroke_col = if resp.hovered() { p.accent } else { p.line };
                            ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(12),
                                Stroke::new(1.0, stroke_col),
                                egui::StrokeKind::Inside,
                            );

                            let tile_r = Rect::from_min_size(
                                Pos2::new(rect.left() + 16.0, rect.center().y - 21.0),
                                Vec2::splat(42.0),
                            );
                            ui.painter().rect_filled(
                                tile_r,
                                CornerRadius::same(10),
                                kit::mix(p.card_bg, p.accent_bg, if p.dark { 0.24 } else { 0.14 }),
                            );

                            let icon = match tmpl.id {
                                "catch-inspect" => icons::EAR,
                                "verify-forward" => icons::SHIELD_CHECK,
                                "reshape-fanout" => icons::FLOW_ARROW,
                                _ => icons::SEAL_CHECK,
                            };
                            ui.painter().text(
                                tile_r.center(),
                                egui::Align2::CENTER_CENTER,
                                icon,
                                FontId::proportional(20.0),
                                p.accent,
                            );

                            let text_x = tile_r.right() + 14.0;
                            ui.painter().text(
                                Pos2::new(text_x, rect.top() + 30.0),
                                egui::Align2::LEFT_CENTER,
                                tmpl.name,
                                FontId::proportional(15.5),
                                p.fg,
                            );

                            let text_rect = Rect::from_min_max(
                                Pos2::new(text_x, rect.top() + 44.0),
                                Pos2::new(rect.right() - 14.0, rect.bottom() - 8.0),
                            );
                            let mut sub_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(text_rect)
                                    .layout(Layout::top_down(Align::LEFT)),
                            );
                            sub_ui.add(
                                egui::Label::new(
                                    RichText::new(tmpl.subtitle).size(12.2).color(p.muted),
                                )
                                .wrap(),
                            );

                            if resp.clicked() {
                                app.actions.push(Action::NewFromTemplate(tmpl.id));
                            }
                            if i % cols == cols - 1 {
                                ui.end_row();
                            }
                        }
                    });

                ui.add_space(26.0);

                // Recent projects
                ui.label(kit::display("Recent projects", 22.0));
                ui.add_space(10.0);
                if app.settings.recent_files.is_empty() {
                    kit::card(ui).inner_margin(Margin::same(18)).show(ui, |ui| {
                        ui.label(
                            RichText::new("No recent projects yet. Pick a template above or drop any relay .toml file anywhere to open it.")
                                .color(p.muted),
                        );
                    });
                } else {
                    let recents = app.settings.recent_files.clone();
                    kit::card(ui).inner_margin(Margin::same(6)).show(ui, |ui| {
                        for path in recents {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("relay.toml");
                            let dir = path
                                .parent()
                                .map(|d| d.display().to_string())
                                .unwrap_or_default();
                            let row_w = ui.available_width();
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(row_w, 38.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(r, CornerRadius::same(8), p.hover);
                            }
                            ui.painter().text(
                                Pos2::new(r.left() + 12.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                icons::FILE_CODE,
                                FontId::proportional(16.0),
                                p.accent,
                            );
                            ui.painter().text(
                                Pos2::new(r.left() + 38.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                name,
                                FontId::proportional(14.0),
                                p.fg,
                            );
                            ui.painter().text(
                                Pos2::new(r.right() - 12.0, r.center().y),
                                egui::Align2::RIGHT_CENTER,
                                dir,
                                FontId::proportional(12.0),
                                p.muted,
                            );
                            if resp.clicked() {
                                app.actions.push(Action::OpenPath(path));
                            }
                        }
                    });
                }

                ui.add_space(32.0);
            });
        });
    });
}
