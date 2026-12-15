//! Ship view: portable relay.toml export, Docker/Compose/systemd bundle, verified receiver
//! handler codegen, and live contract verification.

use egui::{
    Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke, Ui, Vec2,
};
use latch_core::codegen::{
    generate_compose, generate_dockerfile, generate_handler_python, generate_handler_rust,
    generate_handler_typescript, generate_systemd_unit,
};
use sedge_kit::{self as kit, icons};

use crate::app::{CodeLang, LatchApp, ShipSubTab, copy_btn};
use crate::assistant;

pub fn show_ship(ui: &mut Ui, app: &mut LatchApp) {
    let p = kit::palette(ui.ctx());

    egui::Panel::top("latch-ship-subbar")
        .exact_size(48.0)
        .frame(
            egui::Frame::new()
                .fill(p.window_bg)
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(Margin::symmetric(16, 8)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(kit::display("Ship & verify", 20.0));
                ui.add_space(16.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(480.0, 32.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let mut st = app.ship.subtab;
                        if kit::segmented(
                            ui,
                            "latch-ship-subtabs",
                            &mut st,
                            &[
                                (ShipSubTab::Config, "Relay config"),
                                (ShipSubTab::Deploy, "Deploy files"),
                                (ShipSubTab::Code, "Handler code"),
                                (ShipSubTab::Verify, "Verify endpoint"),
                            ],
                        ) {
                            app.ship.subtab = st;
                        }
                    },
                );
            });
        });

    if app.show_assistant {
        egui::Panel::right("latch-ship-assistant")
            .exact_size(340.0)
            .frame(
                egui::Frame::new()
                    .fill(p.card_bg)
                    .stroke(Stroke::new(1.0, p.line))
                    .inner_margin(Margin::same(12)),
            )
            .show(ui, |ui| assistant::show_assistant_pane(ui, app));
    }

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(p.view_bg)
                .inner_margin(Margin::same(18)),
        )
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| match app.ship.subtab {
                ShipSubTab::Config => show_config_tab(ui, app, &p),
                ShipSubTab::Deploy => show_deploy_tab(ui, app, &p),
                ShipSubTab::Code => show_code_tab(ui, app, &p),
                ShipSubTab::Verify => show_verify_tab(ui, app, &p),
            });
        });
}

fn show_config_tab(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    let portable = app
        .project
        .to_portable_toml()
        .unwrap_or_else(|e| format!("# Error: {e}"));
    let env_ex = app.project.to_env_example();
    let cli_cmd = format!(
        "latch-relay run relay.toml --host 0.0.0.0 --port {}",
        app.project.listen_port
    );

    kit::section_card(ui, "Headless relay command", |ui| {
        ui.label(
            RichText::new("Run this exact relay pipeline anywhere without the desktop studio:")
                .small()
                .color(p.muted),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&cli_cmd).monospace().size(13.0));
            copy_btn(ui, app, &cli_cmd, "Copy command");
        });
    });

    ui.add_space(12.0);
    ui.columns(2, |cols| {
        kit::section_card(&mut cols[0], "Portable relay.toml (safe to commit)", |ui| {
            ui.horizontal(|ui| {
                copy_btn(ui, app, &portable, "Copy relay.toml");
                if ui.button(format!("{}  Save relay.toml…", icons::FLOPPY_DISK)).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("relay.toml")
                        .save_file()
                {
                    match std::fs::write(&path, &portable) {
                        Ok(()) => app.toast(format!("Saved {}", path.display())),
                        Err(e) => app.toast(format!("Could not save: {e}")),
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new(&portable).monospace().size(12.0));
        });

        kit::section_card(&mut cols[1], ".env.example", |ui| {
            copy_btn(ui, app, &env_ex, "Copy .env.example");
            ui.add_space(6.0);
            ui.label(RichText::new(&env_ex).monospace().size(12.0));
        });
    });
}

fn show_deploy_tab(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    let port = app.project.listen_port;
    let dockerfile = generate_dockerfile("latch-relay");
    let compose = generate_compose(port);
    let systemd = generate_systemd_unit(port);
    let portable = app.project.to_portable_toml().unwrap_or_default();
    let env_ex = app.project.to_env_example();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Export a complete server folder with relay.toml, .env.example, Dockerfile, compose.yml, and systemd unit.")
                .color(p.muted),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if kit::suggested_button(ui, &format!("{}  Export bundle to folder…", icons::EXPORT))
                .clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                let files = [
                    ("relay.toml", portable.as_str()),
                    (".env.example", env_ex.as_str()),
                    ("Dockerfile", dockerfile.as_str()),
                    ("compose.yml", compose.as_str()),
                    ("latch-relay.service", systemd.as_str()),
                ];
                let mut err_msg = None;
                for (name, body) in files {
                    if let Err(e) = std::fs::write(dir.join(name), body) {
                        err_msg = Some(format!("Failed writing {name}: {e}"));
                        break;
                    }
                }
                if let Some(e) = err_msg {
                    app.toast(e);
                } else {
                    app.toast(format!("Exported deploy bundle to {}", dir.display()));
                }
            }
        });
    });
    ui.add_space(10.0);

    kit::section_card(ui, "Dockerfile", |ui| {
        copy_btn(ui, app, &dockerfile, "Copy Dockerfile");
        ui.add_space(4.0);
        ui.label(RichText::new(&dockerfile).monospace().size(12.0));
    });
    ui.add_space(10.0);

    kit::section_card(ui, "compose.yml", |ui| {
        copy_btn(ui, app, &compose, "Copy compose.yml");
        ui.add_space(4.0);
        ui.label(RichText::new(&compose).monospace().size(12.0));
    });
    ui.add_space(10.0);

    kit::section_card(ui, "latch-relay.service (systemd)", |ui| {
        copy_btn(ui, app, &systemd, "Copy systemd unit");
        ui.add_space(4.0);
        ui.label(RichText::new(&systemd).monospace().size(12.0));
    });
}

fn show_code_tab(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    if app.project.routes.is_empty() {
        ui.label(RichText::new("Add a route first to generate handler code.").color(p.muted));
        return;
    }

    let r_idx = app
        .selected_route_idx
        .min(app.project.routes.len().saturating_sub(1));

    ui.horizontal(|ui| {
        ui.label(RichText::new("Route").color(p.muted));
        let sel_name = app.project.routes[r_idx].name.clone();
        egui::ComboBox::from_id_salt("codegen-route")
            .selected_text(sel_name)
            .show_ui(ui, |ui| {
                for i in 0..app.project.routes.len() {
                    let name = app.project.routes[i].name.clone();
                    if ui.selectable_label(app.selected_route_idx == i, name).clicked() {
                        app.select_route(i);
                    }
                }
            });

        ui.add_space(12.0);
        ui.allocate_ui_with_layout(
            Vec2::new(330.0, 32.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                kit::segmented(
                    ui,
                    "codegen-lang",
                    &mut app.ship.lang,
                    &[
                        (CodeLang::Rust, "Rust (Axum)"),
                        (CodeLang::TypeScript, "TypeScript"),
                        (CodeLang::Python, "Python"),
                    ],
                );
            },
        );
    });
    ui.add_space(10.0);

    let route = &app.project.routes[app
        .selected_route_idx
        .min(app.project.routes.len().saturating_sub(1))];
    let snippet = match app.ship.lang {
        CodeLang::Rust => generate_handler_rust(route),
        CodeLang::TypeScript => generate_handler_typescript(route),
        CodeLang::Python => generate_handler_python(route),
    };

    kit::section_card(ui, "Verified receiver handler (reads raw bytes first)", |ui| {
        copy_btn(ui, app, &snippet, "Copy handler code");
        ui.add_space(6.0);
        ui.label(RichText::new(&snippet).monospace().size(12.0));
    });
}

fn show_verify_tab(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    kit::section_card(ui, "Contract verifier", |ui| {
        ui.label(
            RichText::new(
                "Tests whether a live endpoint accepts valid signed deliveries within 3 seconds, rejects tampered payloads and expired timestamps with 401/403, and handles duplicate event IDs gracefully.",
            )
            .small()
            .color(p.muted),
        );
        ui.add_space(8.0);

        if app.project.routes.is_empty() {
            ui.label(RichText::new("Add a route first.").color(p.muted));
            return;
        }
        if app.ship.verify_route_idx >= app.project.routes.len() {
            app.ship.verify_route_idx = 0;
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new("Route profile").color(p.muted));
            let rname = app.project.routes[app.ship.verify_route_idx].name.clone();
            egui::ComboBox::from_id_salt("verify-route-pick")
                .selected_text(rname)
                .show_ui(ui, |ui| {
                    for i in 0..app.project.routes.len() {
                        let name = app.project.routes[i].name.clone();
                        if ui
                            .selectable_label(app.ship.verify_route_idx == i, name)
                            .clicked()
                        {
                            app.ship.verify_route_idx = i;
                            let base = app
                                .engine
                                .as_ref()
                                .map(|e| e.base_url())
                                .unwrap_or_else(|| {
                                    format!(
                                        "http://{}:{}",
                                        app.project.listen_host, app.project.listen_port
                                    )
                                });
                            app.ship.verify_target =
                                format!("{base}{}", app.project.routes[i].path);
                        }
                    }
                });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Target URL").color(p.muted));
            ui.add(
                egui::TextEdit::singleline(&mut app.ship.verify_target)
                    .hint_text("http://127.0.0.1:3000/api/webhooks")
                    .desired_width(380.0),
            );
            let label = if app.ship.verify_running {
                "Running checks…"
            } else {
                "Run contract checks"
            };
            if ui
                .add_enabled(
                    !app.ship.verify_running,
                    egui::Button::new(
                        RichText::new(format!("{}  {label}", icons::SHIELD_CHECK))
                            .color(p.accent_fg)
                            .strong(),
                    )
                    .fill(p.accent_bg)
                    .corner_radius(CornerRadius::same(10)),
                )
                .clicked()
            {
                app.start_contract_verify(ui.ctx());
            }
        });
    });

    if !app.ship.verify_results.is_empty() {
        ui.add_space(12.0);
        for chk in &app.ship.verify_results {
            let color = if chk.passed {
                p.accent
            } else {
                Color32::from_rgb(0xb4, 0x41, 0x2f)
            };
            let icon = if chk.passed {
                icons::CHECK_CIRCLE
            } else {
                icons::X_CIRCLE
            };
            egui::Frame::new()
                .fill(p.card_bg)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon).size(16.0).color(color));
                        ui.label(RichText::new(&chk.name).strong());
                    });
                    ui.label(
                        RichText::new(format!(
                            "Expected: {}  ·  Actual: {}",
                            chk.expected, chk.actual
                        ))
                        .small()
                        .color(p.muted),
                    );
                });
            ui.add_space(6.0);
        }
    }
}
