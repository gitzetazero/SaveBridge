//! The program: a window, and an icon beside the clock that keeps it alive.
#![windows_subsystem = "windows"]

use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

use eframe::egui::{self, Context, IconData, ViewportBuilder, ViewportCommand};
use savebridge_pc::{
    demo::Demo,
    fritchii,
    instance::Instance,
    system,
    text::Lang,
    theme,
    ui::{Action, Extra, Screen, tooltip},
    worker::{Command, Event, Options, View, Worker},
};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

const ICON: &[u8] = include_bytes!("../../../assets/brand/icon.png");

/// Things that happen outside the window.
enum Signal {
    Show,
    Check,
    Quit,
    Worker(Event),
    Folder(PathBuf),
}

struct App {
    lang: Lang,
    worker: Worker,
    view: View,
    screen: Screen,
    extra: Extra,
    demo: Option<Demo>,
    signals: Receiver<Signal>,
    sender: Sender<Signal>,
    tray: TrayIcon,
    picking: bool,
    quitting: bool,
    /// Started with Windows, so the window waits to be asked for.
    hide: bool,
}

fn data_folder() -> PathBuf {
    if let Some(folder) = std::env::var_os("SAVEBRIDGE_DATA") {
        return folder.into();
    }
    let local = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    local.join("SaveBridge")
}

fn main() {
    let lang = match system::is_spanish() {
        true => Lang::Es,
        false => Lang::En,
    };
    if let Err(e) = run(lang) {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("SaveBridge")
            .set_description(format!(
                "{}\n\n{e}",
                lang.pick(
                    "SaveBridge no ha podido abrirse. Tus partidas no se han tocado.",
                    "SaveBridge could not start. Your saves were not touched.",
                )
            ))
            .show();
        std::process::exit(1);
    }
}

fn run(lang: Lang) -> Result<(), Box<dyn std::error::Error>> {
    let has = |wanted| std::env::args().skip(1).any(|a| a == wanted);
    let (demo, options, root) = if has("--demo") {
        let root = std::env::temp_dir().join(format!("SaveBridge-demo-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let (demo, options) = Demo::start(&root)?;
        (Some(demo), options, Some(root))
    } else {
        (None, Options::new(data_folder()), None)
    };
    let Some(instance) = Instance::claim(&options.data) else {
        return Ok(());
    };
    let icon = eframe::icon_data::from_png_bytes(ICON)?;
    let viewport = ViewportBuilder::default()
        .with_title("SaveBridge")
        .with_inner_size([940.0, 620.0])
        .with_min_inner_size([760.0, 460.0])
        .with_icon(icon.clone());
    let background = has("--background");
    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let result = eframe::run_native(
        "SaveBridge",
        native,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            let mut app = App::new(lang, &cc.egui_ctx, demo, options, instance, icon)?;
            app.hide = background;
            Ok(Box::new(app))
        }),
    );
    if let Some(root) = root {
        // Only what this run of the demo created.
        let _ = std::fs::remove_dir_all(root);
    }
    Ok(result?)
}

impl App {
    fn new(
        lang: Lang,
        ctx: &Context,
        demo: Option<Demo>,
        options: Options,
        instance: Instance,
        icon: IconData,
    ) -> Result<App, Box<dyn std::error::Error + Send + Sync>> {
        let (sender, signals) = mpsc::channel();
        // The window may be hidden, so it has to be woken up.
        let signal = {
            let (sender, ctx) = (sender.clone(), ctx.clone());
            move |s| {
                let _ = sender.send(s);
                ctx.request_repaint();
            }
        };
        let send = signal.clone();
        let worker = Worker::start(options, Box::new(move |e| send(Signal::Worker(e))))?;
        let send = signal.clone();
        instance.on_show(move || send(Signal::Show));

        let open = MenuItem::new(lang.pick("Abrir", "Open"), true, None);
        let check = MenuItem::new(lang.pick("Comprobar ahora", "Check now"), true, None);
        let quit = MenuItem::new(lang.pick("Salir", "Quit"), true, None);
        let line = PredefinedMenuItem::separator();
        let menu = Menu::with_items(&[&open, &check, &line, &quit])?;
        let send = signal.clone();
        let ids = [&open, &check, &quit].map(|item| item.id().clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if e.id == ids[0] {
                send(Signal::Show);
            } else if e.id == ids[1] {
                send(Signal::Check);
            } else if e.id == ids[2] {
                send(Signal::Quit);
            }
        })));
        TrayIconEvent::set_event_handler(Some(move |e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                signal(Signal::Show);
            }
        }));
        let view = worker.view();
        let tray = TrayIconBuilder::new()
            .with_icon(tray_icon::Icon::from_rgba(
                icon.rgba,
                icon.width,
                icon.height,
            )?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(tooltip(lang, &view))
            .build()?;
        if demo.is_none() {
            // Without it Windows shows no notices; nothing else needs it.
            let _ = system::register_notices();
        }
        let mut app = App {
            lang,
            extra: Extra {
                autostart: system::autostart(),
                demo: demo.as_ref().map(Demo::code),
                ..Extra::default()
            },
            worker,
            view,
            screen: Screen::new(lang),
            demo,
            signals,
            sender,
            tray,
            picking: false,
            quitting: false,
            hide: false,
        };
        app.refresh();
        Ok(app)
    }

    /// Takes what the worker published.
    fn refresh(&mut self) {
        self.view = self.worker.view();
        let install = self.view.config.emulator.as_deref();
        self.extra.profiles = install.map(fritchii::profiles).unwrap_or_default();
        let _ = self.tray.set_tooltip(Some(tooltip(self.lang, &self.view)));
        if self.view.phase == savebridge_pc::worker::Phase::Unpaired
            && let Some(demo) = &self.demo
        {
            self.extra.demo = Some(demo.code());
        }
    }

    fn act(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::Send(command) => self.worker.send(command),
            Action::Autostart(on) => {
                // In the demo this must not change the real computer.
                if self.demo.is_none() {
                    let _ = system::set_autostart(on);
                }
                self.extra.autostart = system::autostart();
            }
            Action::PickEmulator if !self.picking => {
                self.picking = true;
                let (sender, ctx) = (self.sender.clone(), ctx.clone());
                let title = self.lang.pick("Carpeta de Fritchii", "Fritchii folder");
                let title = title.to_string();
                // The dialog must not stop the window.
                std::thread::spawn(move || {
                    let folder = rfd::FileDialog::new().set_title(title).pick_folder();
                    let _ = sender.send(Signal::Folder(folder.unwrap_or_default()));
                    ctx.request_repaint();
                });
            }
            Action::PickEmulator => {}
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if std::mem::take(&mut self.hide) {
            // eframe shows the window after the first frame, whatever the
            // viewport says, and obeys this afterwards.
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        while let Ok(signal) = self.signals.try_recv() {
            match signal {
                Signal::Show => {
                    self.screen.go_to_question(&self.view);
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Signal::Check => self.worker.send(Command::Check),
                Signal::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                Signal::Worker(Event::Changed) => self.refresh(),
                Signal::Worker(Event::Notice(notice)) => {
                    self.refresh();
                    if self.view.config.notify && self.demo.is_none() {
                        let (sender, ctx) = (self.sender.clone(), ctx.clone());
                        system::notify(&self.lang.notice(&notice), move || {
                            let _ = sender.send(Signal::Show);
                            ctx.request_repaint();
                        });
                    }
                }
                Signal::Folder(folder) => {
                    self.picking = false;
                    // Empty if the dialog was cancelled.
                    if !folder.as_os_str().is_empty() {
                        self.worker.send(Command::SetEmulator(folder));
                    }
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let actions = self.screen.show(ui, &self.view, &self.extra);
        for action in actions {
            self.act(&ui.ctx().clone(), action);
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.worker.stop(Duration::from_secs(5));
    }
}
