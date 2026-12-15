//! Unified Sedge header bar: title/file controls, Live Relay Capsule, view switcher, and Main Menu.

use egui::{
    Align, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2,
};
use sedge_kit::{self as kit, icons};

use crate::app::{Action, Dialog, LatchApp, Screen, WorkspaceTab};

pub fn show_header(ui: &mut Ui, app: &mut LatchApp) {
    let p = kit::palette(ui.ctx());
    let in_ws = app.screen == Screen::Workspace;

    let mut top_rect = ui.available_rect_before_wrap();
    top_rect.max.y = top_rect.min.y + 40.0;

    // Right controls (View switcher + Main Menu)
    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(top_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right_ui.spacing_mut().item_spacing.x = 6.0;
    show_right_controls(&mut right_ui, app, in_ws, &p);
    let right_rect = right_ui.min_rect();

    // Left controls
    let avail_left = (top_rect.width() - right_rect.width() - 12.0).max(160.0);
    let left_rect_bound = top_rect.with_max_x(top_rect.min.x + avail_left);
    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect_bound)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left_ui.spacing_mut().item_spacing.x = 6.0;

    if !in_ws {
        if let Some(tex) = &app.icon {
            left_ui.image(egui::load::SizedTexture::new(tex.id(), Vec2::splat(24.0)));
        }
        left_ui.label(kit::display("Latch", 18.0));
        left_ui.add_space(6.0);
        if kit::icon_button(&mut left_ui, icons::FOLDER_OPEN, "Open project (Ctrl+O)").clicked() {
            app.actions.push(Action::OpenDialog);
        }
    } else {
        if let Some(tex) = &app.icon {
            let img_resp = left_ui
                .add(
                    egui::Image::new(egui::load::SizedTexture::new(tex.id(), Vec2::splat(24.0)))
                        .sense(Sense::click()),
                )
                .on_hover_text("Back to start screen");
            if img_resp.clicked() {
                app.screen = Screen::Home;
            }
        } else if kit::icon_button(&mut left_ui, icons::HOUSE, "Back to start screen").clicked() {
            app.screen = Screen::Home;
        }

        // Editable project title
        let title_edit = left_ui.add(
            egui::TextEdit::singleline(&mut app.project.name)
                .desired_width(145.0)
                .margin(Margin::symmetric(8, 4)),
        );
        if title_edit.changed() {
            app.mark_dirty();
        }

        if kit::icon_button_sized(
            &mut left_ui,
            icons::FLOPPY_DISK,
            "Save project (Ctrl+S)",
            17.0,
            app.dirty,
            Some("No unsaved changes"),
        )
        .clicked()
        {
            app.actions.push(Action::Save);
        }
        if kit::icon_button(&mut left_ui, icons::FOLDER_OPEN, "Open project (Ctrl+O)").clicked() {
            app.actions.push(Action::OpenDialog);
        }

        left_ui.separator();
        show_relay_capsule(&mut left_ui, app, &p);
    }

    let left_rect = left_ui.min_rect();
    ui.advance_cursor_after_rect(left_rect | right_rect);
}

fn show_relay_capsule(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    let running = app.engine.is_some();
    let capsule_bg = kit::mix(p.header_bg, p.fg, if p.dark { 0.06 } else { 0.04 });

    egui::Frame::new()
        .fill(capsule_bg)
        .corner_radius(CornerRadius::same(99))
        .stroke(Stroke::new(1.0, p.line))
        .inner_margin(Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;

            let (icon, tip) = if running {
                (icons::STOP, "Stop local relay server")
            } else {
                (icons::PLAY, "Start local relay server")
            };
            if kit::accent_button(ui, icon, tip, 28.0).clicked() {
                app.actions.push(Action::ToggleRelay);
            }

            let addr_text = if let Some(eng) = &app.engine {
                eng.base_url()
            } else {
                format!(
                    "http://{}:{} (stopped)",
                    app.project.listen_host, app.project.listen_port
                )
            };
            let addr_btn = ui
                .add(
                    egui::Button::new(
                        RichText::new(&addr_text)
                            .monospace()
                            .size(12.0)
                            .color(if running { p.fg } else { p.muted }),
                    )
                    .fill(egui::Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8)),
                )
                .on_hover_text("Copy local listener URL");
            if addr_btn.clicked() {
                let url = app
                    .engine
                    .as_ref()
                    .map(|e| e.base_url())
                    .unwrap_or_else(|| {
                        format!(
                            "http://{}:{}",
                            app.project.listen_host, app.project.listen_port
                        )
                    });
                ui.ctx().copy_text(url.clone());
                app.toast(format!("Copied {url}"));
            }

            let total_events = app.store.len();
            kit::badge(ui, &format!("{total_events} events"));

            let dlq = app.store.dead_letter_count();
            if dlq > 0 {
                egui::Frame::new()
                    .fill(kit::mix(p.window_bg, egui::Color32::from_rgb(0xb4, 0x41, 0x2f), 0.25))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(6, 1))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("{dlq} failed"))
                                .size(11.5)
                                .strong(),
                        );
                    });
            }

            let has_route = !app.project.routes.is_empty();
            if ui
                .add_enabled(
                    has_route,
                    egui::Button::new(
                        RichText::new(format!("{}  Send test", icons::PAPER_PLANE_TILT))
                            .size(12.5)
                            .strong(),
                    )
                    .corner_radius(CornerRadius::same(99)),
                )
                .on_hover_text(if has_route {
                    "Send a signed test event to the selected route (Ctrl+Enter)"
                } else {
                    "Add a route first"
                })
                .clicked()
            {
                app.actions.push(Action::SendTest);
            }
        });
}

fn show_right_controls(ui: &mut Ui, app: &mut LatchApp, in_ws: bool, p: &kit::Palette) {
    // Main menu button (placed first in right-to-left layout so it sits at far right)
    ui.menu_button(
        RichText::new(icons::LIST).size(18.0),
        |ui| {
            ui.set_min_width(220.0);
            let chev = if app.theme_section_open {
                icons::CARET_DOWN
            } else {
                icons::CARET_RIGHT
            };
            let active_theme_label = kit::themes()
                .into_iter()
                .find(|(id, _)| *id == app.settings.theme)
                .map_or("Sedge", |(_, lbl)| lbl);

            if ui
                .button(format!(
                    "{chev}  {}  Themes ({active_theme_label})",
                    icons::PALETTE
                ))
                .clicked()
            {
                app.theme_section_open = !app.theme_section_open;
            }

            if app.theme_section_open {
                ui.add_space(6.0);
                let change = kit::theme_picker_with_shared(
                    ui,
                    &mut app.settings.theme,
                    &mut app.settings.scheme,
                    &mut app.settings.accent,
                    &mut app.settings.apply_to_all,
                );
                if change.changed {
                    app.on_theme_changed(ui.ctx());
                }
            }

            ui.separator();
            let ai_label = if app.show_assistant && in_ws {
                format!("{}  Hide AI Assistant", icons::SPARKLE)
            } else {
                format!("{}  AI Assistant", icons::SPARKLE)
            };
            if ui.button(ai_label).clicked() {
                if !in_ws {
                    app.screen = Screen::Workspace;
                    app.has_opened_workspace = true;
                    app.show_assistant = true;
                } else {
                    app.show_assistant = !app.show_assistant;
                }
                ui.close();
            }

            ui.separator();
            if in_ws {
                if ui
                    .button(format!("{}  Save copy…", icons::FLOPPY_DISK_BACK))
                    .clicked()
                {
                    app.actions.push(Action::SaveAs);
                    ui.close();
                }
                if ui.button(format!("{}  Start screen", icons::HOUSE)).clicked() {
                    app.screen = Screen::Home;
                    ui.close();
                }
                ui.separator();
            }
            if ui
                .button(format!("{}  Keyboard shortcuts", icons::KEYBOARD))
                .clicked()
            {
                app.dialog = Some(Dialog::Shortcuts);
                ui.close();
            }
            if ui.button(format!("{}  About Latch", icons::INFO)).clicked() {
                app.dialog = Some(Dialog::About);
                ui.close();
            }
        },
    )
    .response
    .on_hover_text("Menu, themes & settings");

    if in_ws {
        ui.add_space(4.0);
        if kit::pill_small(
            ui,
            app.show_assistant,
            &format!("{} Assistant", icons::SPARKLE),
        )
        .on_hover_text("Open the Sedge AI Assistant")
        .clicked()
        {
            app.show_assistant = !app.show_assistant;
        }

        ui.add_space(6.0);
        ui.allocate_ui_with_layout(
            Vec2::new(250.0, 32.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                let mut tab = app.tab;
                if kit::segmented(
                    ui,
                    "latch-workspace-tabs",
                    &mut tab,
                    &[
                        (WorkspaceTab::Routes, "Routes"),
                        (WorkspaceTab::LiveLog, "Live log"),
                        (WorkspaceTab::Ship, "Ship"),
                    ],
                ) {
                    app.tab = tab;
                }
            },
        );
    } else {
        let _ = p;
    }
}
