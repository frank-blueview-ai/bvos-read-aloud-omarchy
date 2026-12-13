mod audio;
mod desktop;
mod narration;
mod passage;
mod player;
mod reader;
mod voice;

use anyhow::{Result, ensure};
use gpui::{prelude::*, *};
use std::sync::mpsc;

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args == ["--version"] {
        println!("omarchy-read-aloud {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    ensure!(
        matches!(args.as_slice(), [] | [_]) || matches!(args.as_slice(),[flag,_] if flag=="--text"),
        "Expected --text PASSAGE, --clipboard, --start, --pause, --previous, or --next"
    );
    if let [flag] = args.as_slice() {
        ensure!(
            matches!(
                flag.as_str(),
                "--clipboard"
                    | "--start"
                    | "--pause"
                    | "--previous"
                    | "--next"
                    | "--clipboard-event"
            ),
            "Unknown option {flag}"
        );
    }
    let bus = zbus::blocking::Connection::session()?;
    if desktop::remote(&bus, &args)? {
        return Ok(());
    }
    if let [s] = args.as_slice()
        && matches!(
            s.as_str(),
            "--pause" | "--previous" | "--next" | "--clipboard-event"
        )
    {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    if let Err(e) = desktop::serve(&bus, tx) {
        if desktop::remote(&bus, &args)? {
            return Ok(());
        }
        return Err(e);
    }
    gstreamer::init()?;
    let copy = desktop::clipboard(false);
    let selection = desktop::clipboard(true);
    let initial = match args.as_slice() {
        [f, s] if f == "--text" => s.clone(),
        [f] if f == "--clipboard" || (f == "--start" && !copy.trim().is_empty()) => copy.clone(),
        _ if !selection.trim().is_empty() => selection.clone(),
        _ => copy.clone(),
    };
    let mut reader = reader::Reader::new(copy, selection);
    reader.load(initial, true);
    let _watch = desktop::Watch::start().ok();
    Application::new().run(move |cx| {
        sqlly_textbox::install_text_box_keybindings(cx);
        let (width, _) = desktop::dimensions();
        let bounds = Bounds::centered(None, size(px(width), px(32.)), cx);
        let opts = WindowOptions {
            app_id: Some("omarchy-read-aloud".into()),
            focus: false,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("BvOs Intelligence Read Aloud".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            window_min_size: Some(size(px(242.), px(32.))),
            ..Default::default()
        };
        if let Err(e) = cx.open_window(opts, move |win, cx| {
            cx.new(|cx| player::Player::new(reader, rx, win, cx))
        }) {
            eprintln!("Could not open Read Aloud: {e}");
            cx.quit();
        }
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
    Ok(())
}
