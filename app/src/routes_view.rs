//! 3-column Studio for editing webhook routes, secrets, 5-stage pipelines, and running live tests.

use std::collections::BTreeMap;

use egui::{
    Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2,
};
use latch_core::config::{
    Destination, FieldMapping, FilterMode, FilterOp, FilterRule, HeaderPair, Route, SecretDef,
    SignatureScheme, TransformMode,
};
use latch_core::store::{FilterStatus, VerifyStatus};
use latch_core::transform::{apply_transform, evaluate_filter};
use sedge_kit::{self as kit, icons};

use crate::app::{LatchApp, WorkspaceTab};
use crate::assistant;

pub fn show_routes(ui: &mut Ui, app: &mut LatchApp) {
    let p = kit::palette(ui.ctx());

    // Left panel: Routes & Secrets
    egui::Panel::left("latch-routes-sidebar")
        .exact_size(248.0)
        .frame(
            egui::Frame::new()
                .fill(p.sidebar_bg)
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(Margin::same(10)),
        )
        .show(ui, |ui| show_sidebar(ui, app, &p));

    // Right inspector: Test & Re-sign bench or Sedge AI Assistant
    egui::Panel::right("latch-test-inspector")
        .exact_size(340.0)
        .frame(
            egui::Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(Margin::same(12)),
        )
        .show(ui, |ui| {
            let mut mode = app.show_assistant;
            if kit::segmented(
                ui,
                "latch-right-panel-mode",
                &mut mode,
                &[(false, "Test & re-sign"), (true, "Assistant")],
            ) {
                app.show_assistant = mode;
            }
            ui.add_space(8.0);
            if app.show_assistant {
                assistant::show_assistant_pane(ui, app);
            } else {
                show_test_inspector(ui, app, &p);
            }
        });

    // Center pipeline editor
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(p.view_bg)
                .inner_margin(Margin::symmetric(18, 14)),
        )
        .show(ui, |ui| show_pipeline_editor(ui, app, &p));
}

fn show_sidebar(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(kit::display("Routes", 18.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::icon_button(ui, icons::PLUS, "Add webhook route").clicked() {
                    let n = app.project.routes.len() + 1;
                    let r = Route {
                        name: format!("Route {n}"),
                        path: format!("/hooks/route-{n}"),
                        ..Default::default()
                    };
                    app.project.routes.push(r);
                    let new_idx = app.project.routes.len() - 1;
                    app.select_route(new_idx);
                    app.mark_dirty();
                }
            });
        });
        ui.add_space(6.0);

        let mut select_idx: Option<usize> = None;
        let mut remove_idx: Option<usize> = None;
        let mut dup_idx: Option<usize> = None;
        let route_count = app.project.routes.len();

        for idx in 0..route_count {
            let route = &app.project.routes[idx];
            let selected = idx == app.selected_route_idx;
            let (total_hits, failed_hits) = app.store.route_stats(&route.id);

            let bg = if selected {
                kit::mix(p.sidebar_bg, p.accent_bg, if p.dark { 0.25 } else { 0.14 })
            } else {
                p.card_bg
            };
            let stroke = if selected {
                Stroke::new(1.2, p.accent)
            } else {
                Stroke::new(1.0, kit::mix(p.line, p.sidebar_bg, 0.35))
            };

            let resp = egui::Frame::new()
                .fill(bg)
                .corner_radius(CornerRadius::same(10))
                .stroke(stroke)
                .inner_margin(Margin::same(9))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let dot_color = if !route.enabled {
                            p.muted
                        } else if failed_hits > 0 {
                            Color32::from_rgb(0xc9, 0x9a, 0x2e)
                        } else {
                            p.accent
                        };
                        let (dr, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 4.0, dot_color);
                        ui.label(RichText::new(&route.name).strong().size(13.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if total_hits > 0 {
                                ui.label(
                                    RichText::new(format!("{total_hits}"))
                                        .small()
                                        .color(p.muted),
                                );
                            }
                        });
                    });
                    ui.label(
                        RichText::new(&route.path)
                            .monospace()
                            .size(11.5)
                            .color(p.muted),
                    );
                })
                .response
                .interact(Sense::click());

            if resp.clicked() {
                select_idx = Some(idx);
            }
            resp.context_menu(|ui| {
                if ui.button("Duplicate route").clicked() {
                    dup_idx = Some(idx);
                    ui.close();
                }
                if route_count > 1 && ui.button("Remove route").clicked() {
                    remove_idx = Some(idx);
                    ui.close();
                }
            });
            ui.add_space(5.0);
        }

        if let Some(i) = select_idx {
            app.select_route(i);
        }
        if let Some(i) = dup_idx {
            let mut copy = app.project.routes[i].clone();
            copy.id = uuid::Uuid::new_v4().to_string();
            copy.name = format!("{} copy", copy.name);
            copy.path = format!("{}-copy", copy.path);
            app.project.routes.push(copy);
            app.select_route(app.project.routes.len() - 1);
            app.mark_dirty();
        }
        if let Some(i) = remove_idx {
            app.project.routes.remove(i);
            let next = app
                .selected_route_idx
                .min(app.project.routes.len().saturating_sub(1));
            app.select_route(next);
            app.mark_dirty();
        }

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        // Listen address settings
        kit::section_card(ui, "Listener", |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Host").small().color(p.muted));
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut app.project.listen_host).desired_width(130.0))
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Port").small().color(p.muted));
                let mut port_val = app.project.listen_port;
                if ui
                    .add(egui::DragValue::new(&mut port_val).range(1..=65535))
                    .changed()
                {
                    app.project.listen_port = port_val;
                    changed = true;
                }
            });
            if changed {
                app.mark_dirty();
            }
        });

        ui.add_space(10.0);

        // Secrets manager
        kit::section_card(ui, "Secrets", |ui| {
            ui.label(
                RichText::new("Env var is used in production; local value is for testing.")
                    .small()
                    .color(p.muted),
            );
            ui.add_space(4.0);
            let mut changed = false;
            let mut del_secret: Option<usize> = None;
            for i in 0..app.project.secrets.len() {
                let sec = &mut app.project.secrets[i];
                let revealed = app.reveal_secrets.contains(&sec.name);
                egui::Frame::new()
                    .fill(p.window_bg)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut sec.name)
                                        .hint_text("name")
                                        .desired_width(130.0),
                                )
                                .changed();
                            if kit::icon_button_sized(
                                ui,
                                if revealed { icons::EYE_SLASH } else { icons::EYE },
                                "Show or hide local dev secret",
                                14.0,
                                true,
                                None,
                            )
                            .clicked()
                            {
                                if revealed {
                                    app.reveal_secrets.remove(&sec.name);
                                } else {
                                    app.reveal_secrets.insert(sec.name.clone());
                                }
                            }
                            if kit::icon_button_sized(
                                ui,
                                icons::TRASH,
                                "Remove secret",
                                14.0,
                                true,
                                None,
                            )
                            .clicked()
                            {
                                del_secret = Some(i);
                            }
                        });
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut sec.env_var)
                                    .hint_text("ENV_VAR_NAME")
                                    .desired_width(f32::INFINITY),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut sec.local_value)
                                    .password(!revealed)
                                    .hint_text("Local dev secret")
                                    .desired_width(f32::INFINITY),
                            )
                            .changed();
                    });
                ui.add_space(4.0);
            }
            if let Some(idx) = del_secret {
                app.project.secrets.remove(idx);
                changed = true;
            }
            if ui.button(format!("{}  Add secret", icons::PLUS)).clicked() {
                let n = app.project.secrets.len() + 1;
                app.project.secrets.push(SecretDef {
                    name: format!("secret_{n}"),
                    env_var: format!("LATCH_SECRET_{n}"),
                    local_value: String::new(),
                });
                changed = true;
            }
            if changed {
                app.mark_dirty();
            }
        });
    });
}

fn stage_arrow(ui: &mut Ui, p: &kit::Palette) {
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        ui.label(RichText::new(icons::ARROW_DOWN).size(15.0).color(p.muted));
    });
}

fn show_pipeline_editor(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    if app.project.routes.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No routes yet. Add a route from the left panel.").color(p.muted));
        });
        return;
    }

    let idx = app
        .selected_route_idx
        .min(app.project.routes.len().saturating_sub(1));
    let secret_names: Vec<String> = app.project.secrets.iter().map(|s| s.name.clone()).collect();
    let mut changed = false;
    let mut load_sample_to_bench: Option<String> = None;

    ScrollArea::vertical().show(ui, |ui| {
        let route = &mut app.project.routes[idx];

        ui.horizontal(|ui| {
            ui.label(kit::display(&route.name, 24.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                changed |= ui.checkbox(&mut route.enabled, "Route enabled").changed();
            });
        });
        ui.add_space(8.0);

        // Stage 1: Incoming endpoint
        kit::section_card(ui, "1 · Incoming endpoint", |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name").color(p.muted));
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut route.name).desired_width(180.0))
                    .changed();
                ui.label(RichText::new("Path").color(p.muted));
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut route.path).desired_width(210.0))
                    .changed();
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Methods").color(p.muted));
                for m in ["POST", "PUT", "PATCH"] {
                    let has = route.methods.iter().any(|x| x.eq_ignore_ascii_case(m));
                    if kit::pill_small(ui, has, m).clicked() {
                        if has && route.methods.len() > 1 {
                            route.methods.retain(|x| !x.eq_ignore_ascii_case(m));
                        } else if !has {
                            route.methods.push(m.to_string());
                        }
                        changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Sample JSON payload").small().color(p.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Use in test bench").clicked() {
                        load_sample_to_bench = Some(route.sample_payload.clone());
                    }
                    if ui.small_button("Format JSON").clicked()
                        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&route.sample_payload)
                        && let Ok(pretty) = serde_json::to_string_pretty(&v)
                    {
                        route.sample_payload = pretty;
                        changed = true;
                    }
                });
            });
            changed |= ui
                .add(
                    egui::TextEdit::multiline(&mut route.sample_payload)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                )
                .changed();
        });

        stage_arrow(ui, p);

        // Stage 2: Verify signature
        kit::section_card(ui, "2 · Verify signature", |ui| {
            ui.horizontal_wrapped(|ui| {
                for scheme in SignatureScheme::ALL {
                    let selected = route.verify.scheme == *scheme;
                    if kit::pill_small(ui, selected, scheme.short_label()).clicked() && !selected {
                        route.verify.scheme = *scheme;
                        if route.verify.header.trim().is_empty()
                            || SignatureScheme::ALL
                                .iter()
                                .any(|s| s.default_header() == route.verify.header)
                        {
                            route.verify.header = scheme.default_header().to_string();
                        }
                        route.verify.prefix = scheme.default_prefix().to_string();
                        changed = true;
                    }
                }
            });
            ui.label(
                RichText::new(route.verify.scheme.label())
                    .small()
                    .color(p.muted),
            );

            if route.verify.scheme != SignatureScheme::None {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if route.verify.scheme != SignatureScheme::StandardWebhooks {
                        ui.label(RichText::new("Header").small().color(p.muted));
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut route.verify.header).desired_width(160.0))
                            .changed();
                        ui.label(RichText::new("Prefix").small().color(p.muted));
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut route.verify.prefix).desired_width(80.0))
                            .changed();
                    }
                    ui.label(RichText::new("Secret").small().color(p.muted));
                    egui::ComboBox::from_id_salt("verify-secret-select")
                        .selected_text(if route.verify.secret_name.is_empty() {
                            "Pick secret…"
                        } else {
                            &route.verify.secret_name
                        })
                        .show_ui(ui, |ui| {
                            for name in &secret_names {
                                if ui
                                    .selectable_label(route.verify.secret_name == *name, name)
                                    .clicked()
                                {
                                    route.verify.secret_name = name.clone();
                                    changed = true;
                                }
                            }
                        });
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if route.verify.scheme.uses_timestamp() {
                        ui.label(RichText::new("Replay window (sec)").small().color(p.muted));
                        changed |= ui
                            .add(egui::DragValue::new(&mut route.verify.tolerance_secs).range(0..=86400))
                            .changed();
                    }
                    ui.label(RichText::new("Idempotency header").small().color(p.muted));
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut route.verify.idempotency_header)
                                .desired_width(140.0),
                        )
                        .changed();
                });
            }
        });

        stage_arrow(ui, p);

        // Stage 3: Filter events
        kit::section_card(ui, "3 · Filter events", |ui| {
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut route.filter.enabled, "Enable filter").changed();
                if route.filter.enabled {
                    ui.add_space(10.0);
                    let mut mode = route.filter.mode;
                    ui.allocate_ui_with_layout(
                        Vec2::new(220.0, 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            if kit::segmented(
                                ui,
                                "filter-mode",
                                &mut mode,
                                &[(FilterMode::All, "All rules"), (FilterMode::Any, "Any rule")],
                            ) {
                                route.filter.mode = mode;
                                changed = true;
                            }
                        },
                    );
                }
            });
            if route.filter.enabled {
                ui.add_space(6.0);
                let mut del_rule: Option<usize> = None;
                for r_idx in 0..route.filter.rules.len() {
                    let rule = &mut route.filter.rules[r_idx];
                    ui.horizontal(|ui| {
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut rule.path)
                                    .hint_text("event or customer.tier")
                                    .desired_width(140.0),
                            )
                            .changed();
                        egui::ComboBox::from_id_salt(("filter-op", r_idx))
                            .selected_text(rule.op.label())
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for op in FilterOp::ALL {
                                    if ui.selectable_label(rule.op == *op, op.label()).clicked() {
                                        rule.op = *op;
                                        changed = true;
                                    }
                                }
                            });
                        if rule.op != FilterOp::Exists {
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut rule.value)
                                        .hint_text("value")
                                        .desired_width(130.0),
                                )
                                .changed();
                        }
                        if kit::icon_button_sized(
                            ui,
                            icons::TRASH,
                            "Remove rule",
                            14.0,
                            true,
                            None,
                        )
                        .clicked()
                        {
                            del_rule = Some(r_idx);
                        }
                    });
                }
                if let Some(i) = del_rule {
                    route.filter.rules.remove(i);
                    changed = true;
                }
                if ui.button(format!("{}  Add rule", icons::PLUS)).clicked() {
                    route.filter.rules.push(FilterRule::default());
                    changed = true;
                }
            }
        });

        stage_arrow(ui, p);

        // Stage 4: Transform payload (with live preview!)
        kit::section_card(ui, "4 · Transform payload", |ui| {
            let mut mode = route.transform.mode;
            ui.allocate_ui_with_layout(
                Vec2::new(360.0, 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    if kit::segmented(
                        ui,
                        "transform-mode",
                        &mut mode,
                        &[
                            (TransformMode::PassThrough, "Pass through"),
                            (TransformMode::FieldMap, "Field map"),
                            (TransformMode::JsonTemplate, "JSON template"),
                        ],
                    ) {
                        route.transform.mode = mode;
                        changed = true;
                    }
                },
            );
            ui.add_space(6.0);

            match route.transform.mode {
                TransformMode::PassThrough => {
                    ui.label(
                        RichText::new("Forwards the incoming body exactly as received.")
                            .small()
                            .color(p.muted),
                    );
                }
                TransformMode::FieldMap => {
                    let mut del_map: Option<usize> = None;
                    for m_idx in 0..route.transform.mappings.len() {
                        let m = &mut route.transform.mappings[m_idx];
                        ui.horizontal(|ui| {
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut m.key)
                                        .hint_text("output_key")
                                        .desired_width(140.0),
                                )
                                .changed();
                            ui.label(RichText::new("←").color(p.muted));
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut m.template)
                                        .hint_text("{{body.id}}")
                                        .desired_width(240.0),
                                )
                                .changed();
                            if kit::icon_button_sized(
                                ui,
                                icons::TRASH,
                                "Remove field",
                                14.0,
                                true,
                                None,
                            )
                            .clicked()
                            {
                                del_map = Some(m_idx);
                            }
                        });
                    }
                    if let Some(i) = del_map {
                        route.transform.mappings.remove(i);
                        changed = true;
                    }
                    if ui.button(format!("{}  Add field", icons::PLUS)).clicked() {
                        route.transform.mappings.push(FieldMapping::default());
                        changed = true;
                    }
                }
                TransformMode::JsonTemplate => {
                    ui.label(
                        RichText::new("Placeholders: {{body.path}}, {{header.name}}, {{now}}, {{uuid}}")
                            .small()
                            .color(p.muted),
                    );
                    changed |= ui
                        .add(
                            egui::TextEdit::multiline(&mut route.transform.template_json)
                                .font(egui::TextStyle::Monospace)
                                .desired_rows(5)
                                .desired_width(f32::INFINITY),
                        )
                        .changed();
                }
            }

            if route.transform.mode != TransformMode::PassThrough {
                ui.add_space(6.0);
                ui.label(RichText::new("Live preview (from sample payload)").small().color(p.muted));
                let preview = apply_transform(
                    &route.transform,
                    &route.sample_payload,
                    &BTreeMap::new(),
                );
                egui::Frame::new()
                    .fill(p.window_bg)
                    .corner_radius(CornerRadius::same(8))
                    .stroke(Stroke::new(1.0, p.line))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| match preview {
                        Ok(out) => {
                            ui.label(RichText::new(out).monospace().size(12.0));
                        }
                        Err(err) => {
                            ui.label(
                                RichText::new(err)
                                    .size(12.0)
                                    .color(Color32::from_rgb(0xb4, 0x41, 0x2f)),
                            );
                        }
                    });
            }
        });

        stage_arrow(ui, p);

        // Stage 5: Destinations & retries
        kit::section_card(ui, "5 · Destinations & retries", |ui| {
            let mut del_dest: Option<usize> = None;
            for d_idx in 0..route.destinations.len() {
                let dest = &mut route.destinations[d_idx];
                egui::Frame::new()
                    .fill(p.window_bg)
                    .corner_radius(CornerRadius::same(10))
                    .stroke(Stroke::new(1.0, p.line))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            changed |= ui.checkbox(&mut dest.enabled, "").changed();
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut dest.name)
                                        .hint_text("Destination name")
                                        .desired_width(150.0),
                                )
                                .changed();
                            egui::ComboBox::from_id_salt(("dest-method", d_idx))
                                .selected_text(&dest.method)
                                .width(72.0)
                                .show_ui(ui, |ui| {
                                    for m in ["POST", "PUT", "PATCH"] {
                                        if ui.selectable_label(dest.method == m, m).clicked() {
                                            dest.method = m.to_string();
                                            changed = true;
                                        }
                                    }
                                });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if kit::icon_button_sized(
                                    ui,
                                    icons::TRASH,
                                    "Remove destination",
                                    14.0,
                                    true,
                                    None,
                                )
                                .clicked()
                                {
                                    del_dest = Some(d_idx);
                                }
                            });
                        });
                        ui.add_space(4.0);
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut dest.url)
                                    .hint_text("https://example.org/webhook")
                                    .desired_width(f32::INFINITY),
                            )
                            .changed();
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Timeout ms").small().color(p.muted));
                            changed |= ui
                                .add(egui::DragValue::new(&mut dest.timeout_ms).range(250..=60000))
                                .changed();
                            ui.label(RichText::new("Attempts").small().color(p.muted));
                            changed |= ui
                                .add(egui::DragValue::new(&mut dest.retry.max_attempts).range(1..=10))
                                .changed();
                            ui.label(RichText::new("Backoff ms").small().color(p.muted));
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut dest.retry.initial_backoff_ms)
                                        .range(20..=30000),
                                )
                                .changed();
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            changed |= ui
                                .checkbox(&mut dest.outbound_sign.enabled, "Re-sign outbound")
                                .changed();
                            if dest.outbound_sign.enabled {
                                egui::ComboBox::from_id_salt(("out-scheme", d_idx))
                                    .selected_text(dest.outbound_sign.scheme.short_label())
                                    .show_ui(ui, |ui| {
                                        for s in SignatureScheme::ALL {
                                            if *s != SignatureScheme::None
                                                && ui
                                                    .selectable_label(
                                                        dest.outbound_sign.scheme == *s,
                                                        s.short_label(),
                                                    )
                                                    .clicked()
                                            {
                                                dest.outbound_sign.scheme = *s;
                                                dest.outbound_sign.header =
                                                    s.default_header().to_string();
                                                dest.outbound_sign.prefix =
                                                    s.default_prefix().to_string();
                                                changed = true;
                                            }
                                        }
                                    });
                                egui::ComboBox::from_id_salt(("out-secret", d_idx))
                                    .selected_text(&dest.outbound_sign.secret_name)
                                    .show_ui(ui, |ui| {
                                        for name in &secret_names {
                                            if ui
                                                .selectable_label(
                                                    dest.outbound_sign.secret_name == *name,
                                                    name,
                                                )
                                                .clicked()
                                            {
                                                dest.outbound_sign.secret_name = name.clone();
                                                changed = true;
                                            }
                                        }
                                    });
                            }
                        });

                        // Custom headers
                        let mut del_hdr: Option<usize> = None;
                        for h_idx in 0..dest.headers.len() {
                            let h = &mut dest.headers[h_idx];
                            ui.horizontal(|ui| {
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut h.name)
                                            .hint_text("Header-Name")
                                            .desired_width(130.0),
                                    )
                                    .changed();
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut h.value)
                                            .hint_text("value")
                                            .desired_width(160.0),
                                    )
                                    .changed();
                                if kit::icon_button_sized(
                                    ui,
                                    icons::X,
                                    "Remove header",
                                    13.0,
                                    true,
                                    None,
                                )
                                .clicked()
                                {
                                    del_hdr = Some(h_idx);
                                }
                            });
                        }
                        if let Some(hi) = del_hdr {
                            dest.headers.remove(hi);
                            changed = true;
                        }
                        if ui.small_button("+ Add header").clicked() {
                            dest.headers.push(HeaderPair::default());
                            changed = true;
                        }
                    });
                ui.add_space(6.0);
            }
            if let Some(di) = del_dest {
                route.destinations.remove(di);
                changed = true;
            }
            if ui.button(format!("{}  Add destination", icons::PLUS)).clicked() {
                route.destinations.push(Destination::default());
                changed = true;
            }
        });

        ui.add_space(20.0);
    });

    if let Some(sample) = load_sample_to_bench {
        app.test_bench.payload = sample;
    }
    if changed {
        app.mark_dirty();
    }
}

fn show_test_inspector(ui: &mut Ui, app: &mut LatchApp, p: &kit::Palette) {
    ScrollArea::vertical().show(ui, |ui| {
        ui.label(kit::display("Test & re-sign", 19.0));
        ui.label(
            RichText::new("Edit JSON below and fire a signed webhook through this route.")
                .small()
                .color(p.muted),
        );
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            if ui.small_button("Load sample").clicked()
                && let Some(r) = app.project.routes.get(app.selected_route_idx)
            {
                app.test_bench.payload = r.sample_payload.clone();
            }
            if ui.small_button("Load last event").clicked()
                && let Some(ev) = app.store.list().first()
            {
                app.test_bench.payload = ev.raw_body.clone();
            }
        });
        ui.add_space(4.0);

        ui.add(
            egui::TextEdit::multiline(&mut app.test_bench.payload)
                .font(egui::TextStyle::Monospace)
                .desired_rows(9)
                .desired_width(f32::INFINITY),
        );

        ui.add_space(8.0);
        kit::section_card(ui, "Chaos checks", |ui| {
            ui.checkbox(
                &mut app.test_bench.chaos.tamper_signature,
                "Tamper signature (tests 401 rejection)",
            );
            ui.checkbox(
                &mut app.test_bench.chaos.expire_timestamp,
                "Expire timestamp (tests replay guard)",
            );
            ui.checkbox(
                &mut app.test_bench.chaos.send_duplicate,
                "Send duplicate event ID",
            );
        });

        ui.add_space(10.0);
        let send_label = if app.test_bench.running {
            "Sending…"
        } else if app.engine.is_some() {
            "Send to local relay"
        } else {
            "Run pipeline dry-run"
        };
        if ui
            .add_enabled(
                !app.test_bench.running && !app.project.routes.is_empty(),
                egui::Button::new(
                    RichText::new(format!("{}  {send_label}", icons::PAPER_PLANE_TILT))
                        .color(p.accent_fg)
                        .strong(),
                )
                .fill(p.accent_bg)
                .corner_radius(CornerRadius::same(10))
                .min_size(Vec2::new(ui.available_width(), 34.0)),
            )
            .clicked()
        {
            app.start_test_send(ui.ctx());
        }

        if let Some(err) = &app.test_bench.last_error {
            ui.add_space(8.0);
            ui.label(
                RichText::new(err)
                    .small()
                    .color(Color32::from_rgb(0xb4, 0x41, 0x2f)),
            );
        }

        if let Some(rec) = app.test_bench.last_result.clone() {
            ui.add_space(12.0);
            kit::section_card(ui, "Latest run trace", |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("HTTP {}", rec.response_status)).strong());
                    ui.label(RichText::new(format!("{} ms", rec.total_latency_ms)).small().color(p.muted));
                    if rec.is_duplicate {
                        kit::badge(ui, "Duplicate");
                    }
                });
                ui.add_space(4.0);
                trace_row(
                    ui,
                    "Signature",
                    rec.verify_status != VerifyStatus::Failed,
                    &rec.verify_detail,
                    p,
                );
                trace_row(
                    ui,
                    "Filter",
                    rec.filter_status != FilterStatus::Rejected,
                    &rec.filter_detail,
                    p,
                );
                if let Some(tx) = &rec.transformed_body {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Transformed body").small().color(p.muted));
                    ui.label(
                        RichText::new(tx.chars().take(240).collect::<String>())
                            .monospace()
                            .size(11.5),
                    );
                }
                for d in &rec.deliveries {
                    ui.add_space(4.0);
                    let desc = if d.success {
                        format!(
                            "{} -> HTTP {} ({}x, {} ms)",
                            d.destination_name,
                            d.status_code.unwrap_or(200),
                            d.attempts,
                            d.latency_ms
                        )
                    } else {
                        format!(
                            "{} failed after {}x: {}",
                            d.destination_name,
                            d.attempts,
                            d.error.as_deref().unwrap_or("error")
                        )
                    };
                    trace_row(ui, "Delivery", d.success, &desc, p);
                }
                ui.add_space(6.0);
                if ui.small_button("Inspect in Live log →").clicked() {
                    app.log_view.selected_id = Some(rec.id);
                    app.tab = WorkspaceTab::LiveLog;
                }
            });
        }

        // Quick preview of filter against current test payload
        if let Some(route) = app.project.routes.get(app.selected_route_idx)
            && route.filter.enabled
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&app.test_bench.payload)
        {
            let res = evaluate_filter(&route.filter, &val);
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("Filter preview: {}", res.status.label()))
                    .small()
                    .color(p.muted),
            );
        }
    });
}

fn trace_row(ui: &mut Ui, stage: &str, ok: bool, detail: &str, p: &kit::Palette) {
    let icon = if ok { icons::CHECK_CIRCLE } else { icons::WARNING_CIRCLE };
    let color = if ok {
        p.accent
    } else {
        Color32::from_rgb(0xb4, 0x41, 0x2f)
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(icon).color(color));
        ui.label(RichText::new(stage).strong().size(12.5));
        ui.label(RichText::new(detail).size(12.0).color(p.muted));
    });
}
