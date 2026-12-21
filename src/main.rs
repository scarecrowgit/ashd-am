//! ashd-am — activity monitor: htop and btop, with history (GPUI). See ARCHITECTURE.md.

mod app;
mod assets;
mod columns;
mod format;
mod history;
mod keymap;
mod model;
mod power;
mod sampler;
mod settings;
mod store;
mod sys;
mod table;
mod theme;

use gpui::{App, Application, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};

use crate::theme::{Theme, ThemeName};

const USAGE: &str = "usage: ashd-am [--theme ash|ink|midnight|moss|lumen] [--record | --record-power [SECONDS]]

  --theme NAME          fixed theme (default: follow $XDG_STATE_HOME/ashd/theme)
  --record              no window: sample everything and keep the on-disk history
                        ($XDG_STATE_HOME/ashd-am/), e.g. from a user service
  --record-power [S]    no window, laptops: record only the battery, charger, panel and
                        RAPL every S seconds (default 30, aligned to the clock) into the
                        same store, for the battery usage view; yields to the app";

fn main() {
    let mut forced: Option<ThemeName> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--theme" => match args.next().as_deref().and_then(ThemeName::from_label) {
                Some(t) => forced = Some(t),
                None => {
                    eprintln!("{USAGE}");
                    std::process::exit(2);
                }
            },
            "--record" => {
                sampler::record_forever();
                return;
            }
            "--record-power" => {
                let secs = match args.next() {
                    None => 30.0,
                    Some(v) => match v.parse::<f64>() {
                        Ok(s) if (5.0..=600.0).contains(&s) => s,
                        _ => {
                            eprintln!("ashd-am: --record-power takes 5..600 seconds\n{USAGE}");
                            std::process::exit(2);
                        }
                    },
                };
                sampler::record_power_forever(secs);
                return;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            "-V" | "--version" => {
                println!("ashd-am {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                eprintln!("ashd-am: unknown argument {other}\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    let name = forced.or_else(theme::read_state_theme).unwrap_or(ThemeName::Ash);

    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        cx.set_global(Theme::resolved(name, cx));
        let bounds = Bounds::centered(None, size(px(1600.), px(1000.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                app_id: Some("ashd-am".into()),
                window_min_size: Some(size(px(900.), px(560.))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Activity Monitor");
                cx.new(|cx| app::AmApp::new(forced.is_some(), window, cx))
            },
        )
        .expect("open window");
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
