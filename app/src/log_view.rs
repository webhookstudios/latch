//! Live log view: searchable event history, status pills, payload diffing, and edit-and-replay.

use egui::{
    Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2,
};
use latch_core::store::{EventRecord, FilterStatus, VerifyStatus};
use sedge_kit::{self as kit, icons};
use similar::{ChangeTag, TextDiff};

use crate::app::{LatchApp, LogDetailTab, LogFilter, copy_btn};
use crate::assistant;

pub fn show_log(ui: &mut Ui, app: &mut LatchApp) {
    let p = kit::palette(ui.ctx());

    // Top filter bar
    egui::Panel::top("latch-log-toolbar")
        .exact_size(46.0)
        .frame(
            egui::Frame::new()
                .fill(p.window_bg)
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(Margin::symmetric(14, 8)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.log_view.search)
                        .hint_text("Search path, route, event ID, or body…")
                        .desired_width(240.0),
                );
                ui.add_space(8.0);
                for (filt, label) in [
                    (LogFilter::All, "All"),
                    (LogFilter::Delivered, "Delivered"),
                    (LogFilter::Failed, "Failed"),
                    (LogFilter::Filtered, "Filtered"),
                    (LogFilter::DeadLetter, "Dead letter"),
                ] {
                    if kit::pill_small(ui, app.log_view.filter == filt, label).clicked() {
                        app.log_view.filter = filt;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !app.store.is_empty(),
                            egui::Button::new(format!("{}  Clear log", icons::TRASH)),
                        )
                        .on_hover_text("Remove all recorded events from the local log")
                        .clicked()
                    {
                        app.store.clear();
                        app.log_view.selected_id = None;
                        app.toast("Event log cleared");
                    }
                });
            });
        });

    let all_events = app.store.list();
    let needle = app.log_view.search.trim().to_ascii_lowercase();
    let filtered: Vec<EventRecord> = all_events
        .into_iter()
        .filter(|ev| match app.log_view.filter {
            LogFilter::All => true,
            LogFilter::Delivered => {
                !ev.dead_letter
                    && ev.verify_status != VerifyStatus::Failed
                    && ev.filter_status != FilterStatus::Rejected
                    && (ev.deliveries.is_empty() || ev.deliveries.iter().all(|d| d.success))
            }
            LogFilter::Failed => {
                ev.verify_status == VerifyStatus::Failed
                    || ev.response_status >= 400
                    || ev.deliveries.iter().any(|d| !d.success)
            }
            LogFilter::Filtered => ev.filter_status == FilterStatus::Rejected,
            LogFilter::DeadLetter => ev.dead_letter,
        })
        .filter(|ev| {
            needle.is_empty()
                || ev.path.to_ascii_lowercase().contains(&needle)
                || ev.route_name.to_ascii_lowercase().contains(&needle)
                || ev.id.to_ascii_lowercase().contains(&needle)
                || ev.raw_body.to_ascii_lowercase().contains(&needle)
        })
        .collect();

    // Left event list
    egui::Panel::left("latch-log-list")
        .exact_size(320.0)
        .frame(
            egui::Frame::new()
                .fill(p.sidebar_bg)
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(Margin::same(8)),
        )
        .show(ui, |ui| {
            if filtered.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No matching events yet").color(p.muted));
                    ui.label(
                        RichText::new("Start the local relay or click Send test in the header.")
                            .small()
                            .color(p.muted),
                    );
                });
                return;
            }
            ScrollArea::vertical().show(ui, |ui| {
                for ev in &filtered {
                    let selected = app.log_view.selected_id.as_deref() == Some(ev.id.as_str());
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
                                let status_col = if ev.dead_letter || ev.response_status >= 400 {
                                    Color32::from_rgb(0xb4, 0x41, 0x2f)
                                } else if ev.filter_status == FilterStatus::Rejected {
                                    Color32::from_rgb(0xc9, 0x9a, 0x2e)
                                } else {
                                    p.accent
                                };
                                ui.label(
                                    RichText::new(format!("{} {}", ev.method, ev.response_status))
                                        .monospace()
                                        .size(11.5)
                                        .strong()
                                        .color(status_col),
                                );
                                ui.label(RichText::new(&ev.path).monospace().size(12.0));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!("{} ms", ev.total_latency_ms))
                                            .small()
                                            .color(p.muted),
                                    );
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&ev.route_name).small().color(p.muted));
                                if ev.is_duplicate {
                                    kit::badge(ui, "Dup");
                                }
                                if ev.is_test {
                                    ui.label(RichText::new("test").small().color(p.muted));
                                }
                            });
                        })
                        .response
                        .interact(Sense::click());
                    if resp.clicked() {
                        app.log_view.selected_id = Some(ev.id.clone());
                        app.log_view.replay_event_id = Some(ev.id.clone());
                        app.log_view.replay_payload = ev.raw_body.clone();
                    }
                    ui.add_space(5.0);
                }
            });
        });

    // Optional right Assistant panel
    if app.show_assistant {
        egui::Panel::right("latch-log-assistant")
            .exact_size(340.0)
            .frame(
                egui::Frame::new()
                    .fill(p.card_bg)
                    .stroke(Stroke::new(1.0, p.line))
                    .inner_margin(Margin::same(12)),
            )
            .show(ui, |ui| assistant::show_assistant_pane(ui, app));
    }

    // Right detail panel
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(p.view_bg)
                .inner_margin(Margin::same(16)),
        )
        .show(ui, |ui| {
            let selected = app
                .log_view
                .selected_id
                .as_deref()
                .and_then(|id| filtered.iter().find(|e| e.id == id))
                .or_else(|| filtered.first())
                .cloned();

            let Some(ev) = selected else {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new("Select an event on the left to inspect its headers, payload, and deliveries.").color(p.muted));
                });
                return;
            };

            if app.log_view.replay_event_id.as_deref() != Some(ev.id.as_str()) {
                app.log_view.replay_event_id = Some(ev.id.clone());
                app.log_view.replay_payload = ev.raw_body.clone();
            }

            ui.horizontal(|ui| {
                ui.label(kit::display(&ev.route_name, 22.0));
                ui.label(RichText::new(&ev.path).monospace().color(p.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(340.0, 32.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let mut dtab = app.log_view.detail_tab;
                            if kit::segmented(
                                ui,
                                "log-detail-tabs",
                                &mut dtab,
                                &[
                                    (LogDetailTab::Summary, "Summary"),
                                    (LogDetailTab::Payloads, "Raw & diff"),
                                    (LogDetailTab::Replay, "Edit & replay"),
                                ],
                            ) {
                                app.log_view.detail_tab = dtab;
                            }
                        },
                    );
                });
            });
            ui.label(
                RichText::new(format!("Event ID: {}  ·  Received: {}", ev.id, ev.received_at))
                    .small()
                    .color(p.muted),
            );
            ui.add_space(10.0);

            ScrollArea::vertical().show(ui, |ui| match app.log_view.detail_tab {
                LogDetailTab::Summary => show_summary_tab(ui, &ev, &p),
                LogDetailTab::Payloads => show_payloads_tab(ui, app, &ev, &p),
                LogDetailTab::Replay => show_replay_tab(ui, app, &ev, &p),
            });
        });
}

fn show_summary_tab(ui: &mut Ui, ev: &EventRecord, p: &kit::Palette) {
    kit::section_card(ui, "Pipeline summary", |ui| {
        ui.label(format!(
            "HTTP {}  ·  {}  ·  {}  ·  {} ms",
            ev.response_status,
            ev.verify_status.label(),
            ev.filter_status.label(),
            ev.total_latency_ms
        ));
        if !ev.verify_detail.is_empty() {
            ui.label(RichText::new(format!("Signature: {}", ev.verify_detail)).small().color(p.muted));
        }
        if !ev.filter_detail.is_empty() {
            ui.label(RichText::new(format!("Filter: {}", ev.filter_detail)).small().color(p.muted));
        }
    });
    ui.add_space(10.0);

    kit::section_card(ui, "Deliveries", |ui| {
        if ev.deliveries.is_empty() {
            ui.label(RichText::new("No outbound deliveries were run for this event.").color(p.muted));
        } else {
            for d in &ev.deliveries {
                egui::Frame::new()
                    .fill(p.window_bg)
                    .corner_radius(CornerRadius::same(8))
                    .stroke(Stroke::new(1.0, p.line))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let icon = if d.success {
                                icons::CHECK_CIRCLE
                            } else {
                                icons::X_CIRCLE
                            };
                            let color = if d.success {
                                p.accent
                            } else {
                                Color32::from_rgb(0xb4, 0x41, 0x2f)
                            };
                            ui.label(RichText::new(icon).color(color));
                            ui.label(RichText::new(&d.destination_name).strong());
                            ui.label(RichText::new(&d.url).monospace().small().color(p.muted));
                        });
                        ui.label(
                            RichText::new(format!(
                                "Status: {}  ·  Attempts: {}  ·  Latency: {} ms",
                                d.status_code
                                    .map(|c| c.to_string())
                                    .unwrap_or_else(|| "none".to_string()),
                                d.attempts,
                                d.latency_ms
                            ))
                            .small()
                            .color(p.muted),
                        );
                        if let Some(err) = &d.error {
                            ui.label(
                                RichText::new(err)
                                    .small()
                                    .color(Color32::from_rgb(0xb4, 0x41, 0x2f)),
                            );
                        }
                        if !d.response_preview.is_empty() {
                            ui.label(RichText::new(&d.response_preview).monospace().size(11.5));
                        }
                    });
                ui.add_space(6.0);
            }
        }
    });
    ui.add_space(10.0);

    kit::section_card(ui, "Incoming headers", |ui| {
        for (k, v) in &ev.headers {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(k).monospace().size(12.0).color(p.accent));
                ui.label(RichText::new(v).monospace().size(12.0));
            });
        }
    });
}

fn show_payloads_tab(ui: &mut Ui, app: &mut LatchApp, ev: &EventRecord, p: &kit::Palette) {
    ui.horizontal(|ui| {
        copy_btn(ui, app, &ev.raw_body, "Copy raw body");
        if let Some(tx) = &ev.transformed_body {
            copy_btn(ui, app, tx, "Copy transformed body");
        }
    });
    ui.add_space(8.0);

    ui.columns(2, |cols| {
        kit::section_card(&mut cols[0], "Raw incoming body", |ui| {
            ui.label(RichText::new(&ev.raw_body).monospace().size(12.0));
        });
        kit::section_card(&mut cols[1], "Transformed output", |ui| {
            if let Some(tx) = &ev.transformed_body {
                ui.label(RichText::new(tx).monospace().size(12.0));
            } else {
                ui.label(RichText::new("No transformed output produced.").color(p.muted));
            }
        });
    });

    if let Some(tx) = &ev.transformed_body
        && tx != &ev.raw_body
    {
        ui.add_space(10.0);
        kit::section_card(ui, "Line diff (raw → transformed)", |ui| {
            let diff = TextDiff::from_lines(&ev.raw_body, tx);
            for change in diff.iter_all_changes() {
                let (prefix, color) = match change.tag() {
                    ChangeTag::Delete => ("- ", Color32::from_rgb(0xb4, 0x41, 0x2f)),
                    ChangeTag::Insert => ("+ ", p.accent),
                    ChangeTag::Equal => ("  ", p.muted),
                };
                ui.label(
                    RichText::new(format!("{prefix}{}", change.value().trim_end_matches('\n')))
                        .monospace()
                        .size(12.0)
                        .color(color),
                );
            }
        });
    }
}

fn show_replay_tab(ui: &mut Ui, app: &mut LatchApp, ev: &EventRecord, p: &kit::Palette) {
    kit::section_card(ui, "Edit & re-sign replay", |ui| {
        ui.label(
            RichText::new(
                "Tweak the JSON payload below. Auto-re-sign recomputes the signature and timestamp using the route's secret before sending.",
            )
            .small()
            .color(p.muted),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut app.log_view.auto_resign, "Auto-re-sign with route secret");
            if ui.small_button("Format JSON").clicked()
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&app.log_view.replay_payload)
                && let Ok(pretty) = serde_json::to_string_pretty(&v)
            {
                app.log_view.replay_payload = pretty;
            }
            if ui.small_button("Reset to original").clicked() {
                app.log_view.replay_payload = ev.raw_body.clone();
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::multiline(&mut app.log_view.replay_payload)
                .font(egui::TextStyle::Monospace)
                .desired_rows(12)
                .desired_width(f32::INFINITY),
        );
        ui.add_space(8.0);
        let btn_text = if app.log_view.running_replay {
            "Replaying…"
        } else {
            "Replay now"
        };
        if ui
            .add_enabled(
                !app.log_view.running_replay,
                egui::Button::new(
                    RichText::new(format!("{}  {btn_text}", icons::ARROWS_CLOCKWISE))
                        .color(p.accent_fg)
                        .strong(),
                )
                .fill(p.accent_bg)
                .corner_radius(CornerRadius::same(10)),
            )
            .clicked()
        {
            app.start_replay(ui.ctx(), ev.clone());
        }
    });
}
