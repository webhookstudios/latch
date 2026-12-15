//! Root Latch application state, Sedge theming, background relay/test workers, and dialogs.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use egui::{CornerRadius, Key, KeyboardShortcut, Margin, Modifiers, RichText, Stroke, Ui, Vec2};
use latch_core::config::RelayProject;
use latch_core::engine::{
    ChaosOptions, RelayEngine, dispatch_test_request, replay_event,
};
use latch_core::settings::{Paths, Settings};
use latch_core::store::{EventRecord, EventStore};
use latch_core::templates::build_template;
use latch_core::verify::{ContractCheck, run_contract_checks};
use sedge_kit::{self as kit, SharedTheme, icons};

use crate::assistant;
use crate::header;
use crate::home;
use crate::log_view;
use crate::routes_view;
use crate::ship_view;

pub const APP_ID: &str = "io.github.webhookstudios.Latch";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    Workspace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTab {
    Routes,
    LiveLog,
    Ship,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    About,
    Shortcuts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogFilter {
    All,
    Delivered,
    Failed,
    Filtered,
    DeadLetter,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogDetailTab {
    Summary,
    Payloads,
    Replay,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShipSubTab {
    Config,
    Deploy,
    Code,
    Verify,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CodeLang {
    Rust,
    TypeScript,
    Python,
}

pub enum Action {
    NewFromTemplate(&'static str),
    OpenDialog,
    OpenPath(PathBuf),
    Save,
    SaveAs,
    ToggleRelay,
    SendTest,
}

#[derive(Default)]
pub struct TestBenchState {
    pub payload: String,
    pub chaos: ChaosOptions,
    pub running: bool,
    pub last_result: Option<EventRecord>,
    pub last_error: Option<String>,
    pub rx: Option<Receiver<Result<EventRecord, String>>>,
}

pub struct LogViewState {
    pub search: String,
    pub filter: LogFilter,
    pub selected_id: Option<String>,
    pub detail_tab: LogDetailTab,
    pub replay_event_id: Option<String>,
    pub replay_payload: String,
    pub auto_resign: bool,
    pub running_replay: bool,
    pub rx: Option<Receiver<Result<EventRecord, String>>>,
}

impl Default for LogViewState {
    fn default() -> Self {
        Self {
            search: String::new(),
            filter: LogFilter::All,
            selected_id: None,
            detail_tab: LogDetailTab::Summary,
            replay_event_id: None,
            replay_payload: String::new(),
            auto_resign: true,
            running_replay: false,
            rx: None,
        }
    }
}

pub struct ShipState {
    pub subtab: ShipSubTab,
    pub lang: CodeLang,
    pub verify_route_idx: usize,
    pub verify_target: String,
    pub verify_running: bool,
    pub verify_results: Vec<ContractCheck>,
    pub rx: Option<Receiver<Vec<ContractCheck>>>,
}

impl Default for ShipState {
    fn default() -> Self {
        Self {
            subtab: ShipSubTab::Config,
            lang: CodeLang::Rust,
            verify_route_idx: 0,
            verify_target: "http://127.0.0.1:8787/hooks/orders".to_string(),
            verify_running: false,
            verify_results: Vec::new(),
            rx: None,
        }
    }
}

pub struct LatchApp {
    pub screen: Screen,
    pub tab: WorkspaceTab,
    pub has_opened_workspace: bool,
    pub project: RelayProject,
    pub shared_project: Arc<RwLock<RelayProject>>,
    pub project_path: Option<PathBuf>,
    pub dirty: bool,
    pub selected_route_idx: usize,
    pub reveal_secrets: HashSet<String>,

    pub engine: Option<RelayEngine>,
    pub store: EventStore,
    pub dry_run_seen: Arc<Mutex<HashSet<String>>>,

    pub test_bench: TestBenchState,
    pub log_view: LogViewState,
    pub ship: ShipState,

    pub settings: Settings,
    pub paths: Paths,
    pub look: (String, String, String, bool),
    pub icon: Option<egui::TextureHandle>,
    pub dialog: Option<Dialog>,
    pub theme_section_open: bool,
    pub show_assistant: bool,
    pub actions: Vec<Action>,
    toast: Option<(String, Instant)>,
    last_shared_check: Instant,
}

impl LatchApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_file: Option<PathBuf>) -> Self {
        kit::install_fonts(&cc.egui_ctx);
        let paths = Paths::get();
        let mut settings = Settings::load(&paths.config);
        if settings.apply_to_all
            && let Some(shared) = SharedTheme::load()
        {
            settings.theme = shared.theme;
            settings.scheme = shared.scheme;
            settings.accent = shared.accent;
            settings.apply_to_all = shared.apply_to_all;
        }

        let system_dark = cc
            .egui_ctx
            .system_theme()
            .map(|t| t == egui::Theme::Dark)
            .unwrap_or(false);
        let look = (
            settings.theme.clone(),
            settings.scheme.clone(),
            settings.accent.clone(),
            system_dark,
        );
        let p = kit::Palette::resolve(&look.0, &look.1, &look.2, look.3);
        kit::apply(&cc.egui_ctx, &p);

        let icon = image::load_from_memory(include_bytes!("../assets/latch-256.png"))
            .ok()
            .map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let ci = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                cc.egui_ctx
                    .load_texture("latch-icon", ci, egui::TextureOptions::LINEAR)
            });

        let mut screen = Screen::Home;
        let mut has_opened = false;
        let mut project_path = None;
        let mut project = build_template("catch-inspect");

        if let Some(file) = initial_file
            && let Ok(loaded) = RelayProject::load_toml(&file)
        {
            project = loaded;
            project_path = Some(file.clone());
            settings.push_recent(&file);
            settings.save(&paths.config);
            screen = Screen::Workspace;
            has_opened = true;
        }

        let initial_payload = project
            .routes
            .first()
            .map(|r| r.sample_payload.clone())
            .unwrap_or_else(|| "{}".to_string());
        let initial_target = project
            .routes
            .first()
            .map(|r| format!("http://{}:{}{}", project.listen_host, project.listen_port, r.path))
            .unwrap_or_else(|| "http://127.0.0.1:8787/hooks/orders".to_string());

        let shared_project = Arc::new(RwLock::new(project.clone()));
        let store = EventStore::with_file(paths.events_log.clone());

        let app = Self {
            screen,
            tab: WorkspaceTab::Routes,
            has_opened_workspace: has_opened,
            project,
            shared_project,
            project_path,
            dirty: false,
            selected_route_idx: 0,
            reveal_secrets: HashSet::new(),
            engine: None,
            store,
            dry_run_seen: Arc::new(Mutex::new(HashSet::new())),
            test_bench: TestBenchState {
                payload: initial_payload,
                ..Default::default()
            },
            log_view: LogViewState::default(),
            ship: ShipState {
                verify_target: initial_target,
                ..Default::default()
            },
            settings,
            paths,
            look,
            icon,
            dialog: None,
            theme_section_open: false,
            show_assistant: false,
            actions: Vec::new(),
            toast: None,
            last_shared_check: Instant::now(),
        };
        app.sync_live_project();
        app
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_secs(3)));
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.sync_live_project();
    }

    pub fn sync_live_project(&self) {
        if let Ok(mut guard) = self.shared_project.write() {
            *guard = self.project.clone();
            guard.normalize_paths();
        }
    }

    pub fn on_theme_changed(&mut self, ctx: &egui::Context) {
        self.settings.save(&self.paths.config);
        if self.settings.apply_to_all {
            SharedTheme {
                theme: self.settings.theme.clone(),
                scheme: self.settings.scheme.clone(),
                accent: self.settings.accent.clone(),
                apply_to_all: true,
            }
            .save();
        }
        self.apply_theme(ctx);
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let system_dark = ctx
            .system_theme()
            .map(|t| t == egui::Theme::Dark)
            .unwrap_or(false);
        let look = (
            self.settings.theme.clone(),
            self.settings.scheme.clone(),
            self.settings.accent.clone(),
            system_dark,
        );
        if look != self.look {
            let p = kit::Palette::resolve(&look.0, &look.1, &look.2, look.3);
            kit::apply(ctx, &p);
            self.look = look;
        }
    }

    fn poll_shared_theme(&mut self, ctx: &egui::Context) {
        if self.last_shared_check.elapsed() < Duration::from_millis(900) {
            return;
        }
        self.last_shared_check = Instant::now();
        if self.settings.apply_to_all
            && let Some(shared) = SharedTheme::load()
            && (shared.theme != self.settings.theme
                || shared.scheme != self.settings.scheme
                || shared.accent != self.settings.accent)
        {
            self.settings.theme = shared.theme;
            self.settings.scheme = shared.scheme;
            self.settings.accent = shared.accent;
            self.apply_theme(ctx);
        }
    }

    pub fn select_route(&mut self, idx: usize) {
        if idx < self.project.routes.len() {
            self.selected_route_idx = idx;
            let route = &self.project.routes[idx];
            self.test_bench.payload = route.sample_payload.clone();
            self.test_bench.last_result = None;
            self.test_bench.last_error = None;
        }
    }

    pub fn start_test_send(&mut self, ctx: &egui::Context) {
        if self.test_bench.running {
            return;
        }
        let Some(route) = self.project.routes.get(self.selected_route_idx).cloned() else {
            self.toast("Add a route first");
            return;
        };
        let payload = if self.test_bench.payload.trim().is_empty() {
            route.sample_payload.clone()
        } else {
            self.test_bench.payload.clone()
        };
        let project = self.project.clone();
        let chaos = self.test_bench.chaos;
        let base_url = self.engine.as_ref().map(|e| e.base_url());
        let store = self.store.clone();
        let seen = self
            .engine
            .as_ref()
            .map(|e| e.seen_ids())
            .unwrap_or_else(|| Arc::clone(&self.dry_run_seen));

        let (tx, rx) = mpsc::channel();
        self.test_bench.running = true;
        self.test_bench.rx = Some(rx);
        self.test_bench.last_error = None;
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = dispatch_test_request(
                base_url.as_deref(),
                &project,
                &route,
                &payload,
                chaos,
                &store,
                &seen,
            );
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    pub fn start_replay(&mut self, ctx: &egui::Context, event: EventRecord) {
        if self.log_view.running_replay {
            return;
        }
        let project = self.project.clone();
        let edited = self.log_view.replay_payload.clone();
        let auto_resign = self.log_view.auto_resign;
        let base_url = self.engine.as_ref().map(|e| e.base_url());
        let store = self.store.clone();
        let seen = self
            .engine
            .as_ref()
            .map(|e| e.seen_ids())
            .unwrap_or_else(|| Arc::clone(&self.dry_run_seen));

        let (tx, rx) = mpsc::channel();
        self.log_view.running_replay = true;
        self.log_view.rx = Some(rx);
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let res = replay_event(
                base_url.as_deref(),
                &project,
                &event,
                &edited,
                auto_resign,
                &store,
                &seen,
            );
            let _ = tx.send(res);
            ctx_clone.request_repaint();
        });
    }

    pub fn start_contract_verify(&mut self, ctx: &egui::Context) {
        if self.ship.verify_running {
            return;
        }
        let Some(route) = self.project.routes.get(self.ship.verify_route_idx).cloned() else {
            self.toast("Select a route to verify");
            return;
        };
        let target = self.ship.verify_target.trim().to_string();
        if target.is_empty() {
            self.toast("Enter a target endpoint URL");
            return;
        }
        let project = self.project.clone();
        let (tx, rx) = mpsc::channel();
        self.ship.verify_running = true;
        self.ship.rx = Some(rx);
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let results = run_contract_checks(&project, &route, &target);
            let _ = tx.send(results);
            ctx_clone.request_repaint();
        });
    }

    fn poll_workers(&mut self) {
        if let Some(rx) = &self.test_bench.rx
            && let Ok(res) = rx.try_recv()
        {
            self.test_bench.running = false;
            self.test_bench.rx = None;
            match res {
                Ok(rec) => {
                    self.log_view.selected_id = Some(rec.id.clone());
                    self.test_bench.last_result = Some(rec);
                }
                Err(err) => {
                    self.test_bench.last_error = Some(err);
                }
            }
        }
        if let Some(rx) = &self.log_view.rx
            && let Ok(res) = rx.try_recv()
        {
            self.log_view.running_replay = false;
            self.log_view.rx = None;
            match res {
                Ok(rec) => {
                    self.log_view.selected_id = Some(rec.id.clone());
                    self.toast(format!("Replayed -> HTTP {}", rec.response_status));
                }
                Err(err) => {
                    self.toast(format!("Replay failed: {err}"));
                }
            }
        }
        if let Some(rx) = &self.ship.rx
            && let Ok(results) = rx.try_recv()
        {
            self.ship.verify_running = false;
            self.ship.rx = None;
            self.ship.verify_results = results;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        let sc = |m, k| KeyboardShortcut::new(m, k);
        let in_ws = self.screen == Screen::Workspace;
        let modal = self.dialog.is_some();

        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                self.dialog = None;
                return;
            }
            if modal {
                return;
            }
            if i.consume_shortcut(&sc(cmd, Key::O)) {
                self.actions.push(Action::OpenDialog);
            }
            if i.consume_shortcut(&sc(cmd, Key::N)) {
                self.actions.push(Action::NewFromTemplate("catch-inspect"));
            }
            if in_ws && i.consume_shortcut(&sc(cmd | Modifiers::SHIFT, Key::S)) {
                self.actions.push(Action::SaveAs);
            } else if in_ws && i.consume_shortcut(&sc(cmd, Key::S)) {
                self.actions.push(Action::Save);
            }
            if in_ws && i.consume_shortcut(&sc(cmd, Key::Enter)) {
                self.actions.push(Action::SendTest);
            }
        });

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if let Some(path) = dropped.into_iter().next() {
            self.actions.push(Action::OpenPath(path));
        }
    }

    fn process_actions(&mut self, ctx: &egui::Context) {
        let actions = std::mem::take(&mut self.actions);
        for act in actions {
            match act {
                Action::NewFromTemplate(id) => {
                    if let Some(eng) = self.engine.take() {
                        eng.stop();
                    }
                    self.project = build_template(id);
                    self.project_path = None;
                    self.dirty = false;
                    self.selected_route_idx = 0;
                    self.has_opened_workspace = true;
                    self.screen = Screen::Workspace;
                    self.tab = WorkspaceTab::Routes;
                    self.test_bench.payload = self
                        .project
                        .routes
                        .first()
                        .map(|r| r.sample_payload.clone())
                        .unwrap_or_default();
                    self.test_bench.last_result = None;
                    self.test_bench.last_error = None;
                    self.ship.verify_route_idx = 0;
                    if let Some(r) = self.project.routes.first() {
                        self.ship.verify_target = format!(
                            "http://{}:{}{}",
                            self.project.listen_host, self.project.listen_port, r.path
                        );
                    }
                    self.sync_live_project();
                }
                Action::OpenDialog => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Latch relay config", &["toml"])
                        .pick_file()
                    {
                        self.open_path(path);
                    }
                }
                Action::OpenPath(path) => {
                    self.open_path(path);
                }
                Action::Save => {
                    if let Some(path) = self.project_path.clone() {
                        match self.project.save_toml(&path) {
                            Ok(()) => {
                                self.dirty = false;
                                self.toast(format!("Saved {}", path.display()));
                            }
                            Err(e) => self.toast(e),
                        }
                    } else {
                        self.save_as();
                    }
                }
                Action::SaveAs => {
                    self.save_as();
                }
                Action::ToggleRelay => {
                    if let Some(eng) = self.engine.take() {
                        eng.stop();
                        self.toast("Relay server stopped");
                    } else {
                        self.sync_live_project();
                        let ctx_cb = ctx.clone();
                        let cb = Arc::new(move || {
                            ctx_cb.request_repaint();
                        });
                        match RelayEngine::start(
                            Arc::clone(&self.shared_project),
                            self.store.clone(),
                            Some(cb),
                        ) {
                            Ok(eng) => {
                                let url = eng.base_url();
                                self.engine = Some(eng);
                                self.toast(format!("Listening on {url}"));
                            }
                            Err(e) => self.toast(e),
                        }
                    }
                }
                Action::SendTest => {
                    self.start_test_send(ctx);
                }
            }
        }
    }

    fn open_path(&mut self, path: PathBuf) {
        match RelayProject::load_toml(&path) {
            Ok(loaded) => {
                if let Some(eng) = self.engine.take() {
                    eng.stop();
                }
                self.project = loaded;
                self.project_path = Some(path.clone());
                self.dirty = false;
                self.selected_route_idx = 0;
                self.has_opened_workspace = true;
                self.screen = Screen::Workspace;
                self.test_bench.payload = self
                    .project
                    .routes
                    .first()
                    .map(|r| r.sample_payload.clone())
                    .unwrap_or_default();
                self.test_bench.last_result = None;
                self.settings.push_recent(&path);
                self.settings.save(&self.paths.config);
                self.sync_live_project();
                self.toast(format!("Opened {}", path.display()));
            }
            Err(e) => self.toast(e),
        }
    }

    fn save_as(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Latch relay config", &["toml"])
            .set_file_name("relay.toml")
            .save_file()
        {
            match self.project.save_toml(&path) {
                Ok(()) => {
                    self.project_path = Some(path.clone());
                    self.dirty = false;
                    self.settings.push_recent(&path);
                    self.settings.save(&self.paths.config);
                    self.toast(format!("Saved {}", path.display()));
                }
                Err(e) => self.toast(e),
            }
        }
    }

    fn show_dialogs(&mut self, ctx: &egui::Context) {
        let Some(active) = self.dialog else {
            return;
        };
        let p = kit::palette(ctx);
        let title = match active {
            Dialog::About => "About Latch",
            Dialog::Shortcuts => "Keyboard shortcuts",
        };
        let mut open = true;
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(match active {
                Dialog::About => 380.0,
                Dialog::Shortcuts => 460.0,
            })
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(p.popover_bg)
                    .stroke(Stroke::new(1.0, p.line))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| match active {
                Dialog::About => {
                    ui.vertical_centered(|ui| {
                        if let Some(tex) = &self.icon {
                            ui.image(egui::load::SizedTexture::new(tex.id(), Vec2::splat(72.0)));
                            ui.add_space(8.0);
                        }
                        ui.label(kit::display("Latch", 28.0));
                        ui.label(
                            RichText::new(format!("Version {}", latch_core::VERSION)).color(p.muted),
                        );
                        ui.add_space(8.0);
                        ui.label("Build, test, verify, and deploy webhook relays on your own computer.");
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui.button("Website").clicked() {
                                let _ = open::that_detached("https://webhookstudioapps.netlify.app");
                            }
                            if ui.button("Source & issues").clicked() {
                                let _ = open::that_detached("https://github.com/webhookstudios/latch");
                            }
                        });
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("Part of the Sedge family by webhookstudios · MIT License")
                                .small()
                                .color(p.muted),
                        );
                    });
                }
                Dialog::Shortcuts => {
                    for (heading, rows) in [
                        (
                            "Project & Relay",
                            vec![
                                ("Ctrl+N", "New project from starter template"),
                                ("Ctrl+O", "Open relay .toml project"),
                                ("Ctrl+S", "Save project"),
                                ("Ctrl+Shift+S", "Save a copy"),
                                ("Ctrl+Enter", "Send test event to selected route"),
                                ("Esc", "Close active dialog"),
                            ],
                        ),
                    ] {
                        ui.label(RichText::new(heading).strong().color(p.accent));
                        ui.add_space(4.0);
                        for (k, desc) in rows {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(k).monospace().strong());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(RichText::new(desc).color(p.muted));
                                    },
                                );
                            });
                        }
                    }
                }
            });
        if !open {
            self.dialog = None;
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((msg, until)) = &self.toast else {
            return;
        };
        if Instant::now() >= *until {
            self.toast = None;
            return;
        }
        let p = kit::palette(ctx);
        egui::Area::new(egui::Id::unique("latch-toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -24.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.popover_bg)
                    .stroke(Stroke::new(1.0, p.accent))
                    .corner_radius(CornerRadius::same(99))
                    .inner_margin(Margin::symmetric(16, 8))
                    .show(ui, |ui| {
                        ui.label(RichText::new(msg).size(13.0));
                    });
            });
    }
}

impl eframe::App for LatchApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.apply_theme(&ctx);
        self.poll_shared_theme(&ctx);
        self.poll_workers();
        assistant::tick(self, &ctx);
        self.handle_shortcuts(&ctx);

        let p = kit::palette(&ctx);

        egui::Panel::top("latch-header")
            .exact_size(52.0)
            .frame(
                egui::Frame::new()
                    .fill(p.header_bg)
                    .stroke(Stroke::new(1.0, p.line))
                    .inner_margin(Margin::symmetric(12, 6)),
            )
            .show(ui, |ui| {
                header::show_header(ui, self);
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.window_bg).inner_margin(Margin::ZERO))
            .show(ui, |ui| match self.screen {
                Screen::Home => home::show_home(ui, self),
                Screen::Workspace => match self.tab {
                    WorkspaceTab::Routes => routes_view::show_routes(ui, self),
                    WorkspaceTab::LiveLog => log_view::show_log(ui, self),
                    WorkspaceTab::Ship => ship_view::show_ship(ui, self),
                },
            });

        self.process_actions(&ctx);
        self.show_dialogs(&ctx);
        self.show_toast(&ctx);

        let size = ctx.content_rect().size();
        if (size.x - self.settings.width).abs() > 8.0
            || (size.y - self.settings.height).abs() > 8.0
        {
            self.settings.width = size.x;
            self.settings.height = size.y;
            self.settings.save(&self.paths.config);
        }
    }
}

pub fn copy_btn(ui: &mut Ui, app: &mut LatchApp, text: &str, label: &str) {
    if ui.button(format!("{}  {label}", icons::COPY)).clicked() {
        ui.ctx().copy_text(text.to_string());
        app.toast(format!("Copied {label}"));
    }
}
