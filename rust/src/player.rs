use crate::{
    desktop::{self, Action},
    passage::Kind,
    reader::Reader,
};
use gpui::{prelude::*, *};
use sqlly_textbox::TextBox;
use std::{
    cell::Cell,
    ops::Range,
    rc::Rc,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy)]
enum Button {
    Home,
    Play,
    Previous,
    Next,
    Full,
    Close,
    Edit,
    Mode,
    Opacity,
}
struct Tip(&'static str);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(0x25354a))
            .text_color(rgb(0xffffff))
            .rounded_md()
            .px_2()
            .py_1()
            .text_xs()
            .child(self.0)
    }
}

#[derive(Default)]
struct CardVisibility {
    expanded: bool,
    collapse_at: Option<Instant>,
}

impl CardVisibility {
    fn update(&mut self, now: Instant, hovered: bool, keep_open: bool) -> bool {
        let was_expanded = self.expanded;
        if hovered || keep_open {
            self.collapse_at = None;
            self.expanded = true;
        } else if self.expanded {
            let deadline = self
                .collapse_at
                .get_or_insert(now + Duration::from_millis(140));
            if now >= *deadline {
                self.expanded = false;
                self.collapse_at = None;
            }
        }
        self.expanded != was_expanded
    }
}

// Match the original five bars, each with a different rise time in the same cycle.
const WAVE_CYCLE_MS: u64 = 442;

fn wave_heights(phase: f32) -> [f32; 5] {
    let cycle = WAVE_CYCLE_MS as f32;
    let elapsed = phase * cycle;
    let peaks = [6., 10., 14., 10., 6.];
    std::array::from_fn(|i| {
        let rise = 165. + 28. * i as f32;
        let progress = if elapsed < rise {
            elapsed / rise
        } else {
            (cycle - elapsed) / (cycle - rise)
        };
        let eased = 0.5 - 0.5 * (std::f32::consts::PI * progress).cos();
        3. + (peaks[i] - 3.) * eased
    })
}

fn waveform() -> impl IntoElement {
    div().flex().items_center().gap(px(2.)).with_animation(
        "speech-wave",
        Animation::new(Duration::from_millis(WAVE_CYCLE_MS)).repeat(),
        |row, phase| {
            row.children(wave_heights(phase).map(|height| {
                div()
                    .w(px(2.))
                    .h(px(height))
                    .rounded_full()
                    .bg(rgb(0x78d958))
            }))
        },
    )
}

pub struct Player {
    reader: Reader,
    rx: Receiver<Action>,
    editor: Option<Entity<TextBox>>,
    focus: FocusHandle,
    visibility: CardVisibility,
    card: (f32, f32),
    resizing: bool,
    full: bool,
    dark: bool,
    radius: f32,
    appearance: Instant,
    mode: usize,
    scroll: ScrollHandle,
    follow: Option<(usize, usize)>,
    opacity: bool,
    slider_bounds: Rc<Cell<Bounds<Pixels>>>,
    slider_focus: FocusHandle,
    dragging_speed: Option<u8>,
    choosing_voice: bool,
    choosing_language: bool,
    voice_group: &'static str,
    saved_speaker: Option<String>,
}
impl Player {
    pub fn new(
        reader: Reader,
        rx: Receiver<Action>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        win.set_window_title("BvOs Intelligence Read Aloud");
        win.focus(&focus);
        let dark = desktop::dark().unwrap_or(matches!(
            win.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        cx.spawn_in(win, async move |view, cx| {
            let mut interval = 30;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(interval))
                    .await;
                let Ok(next) = view.update_in(cx, |p, w, cx| p.tick(w, cx)) else {
                    break;
                };
                interval = next;
            }
        })
        .detach();
        Self {
            reader,
            rx,
            editor: None,
            focus,
            visibility: CardVisibility::default(),
            card: desktop::dimensions(),
            resizing: false,
            full: false,
            dark,
            radius: desktop::rounding(),
            appearance: Instant::now(),
            mode: 1,
            scroll: ScrollHandle::new(),
            follow: None,
            opacity: desktop::opacity_available(),
            slider_bounds: Rc::default(),
            slider_focus: cx.focus_handle().tab_stop(true),
            dragging_speed: None,
            choosing_voice: false,
            choosing_language: false,
            voice_group: "en-us",
            saved_speaker: None,
        }
    }
    fn sync_size(&self, w: &mut Window) {
        if !w.is_fullscreen() {
            let h = if self.visibility.expanded {
                self.card.1
            } else {
                32.
            };
            w.resize(size(px(self.card.0), px(h)));
            desktop::size(self.card.0, h);
        }
    }
    fn finish_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.take() {
            let value = editor.read(cx).text().to_owned();
            if value != self.reader.source {
                self.reader.load(value, false);
            }
        }
    }
    fn act(&mut self, b: Button, w: &mut Window, cx: &mut Context<Self>) {
        match b {
            Button::Home => cx.open_url("https://blueview.ai"),
            Button::Close => {
                w.remove_window();
                cx.quit();
            }
            Button::Play => {
                self.finish_edit(cx);
                if self.reader.playing {
                    self.reader.pause()
                } else {
                    self.reader.start()
                }
            }
            Button::Next => self.reader.next(),
            Button::Previous => self.reader.previous(),
            Button::Mode => {
                self.mode = (self.mode + 1) % 3;
                self.follow = None;
            }
            Button::Opacity => {
                std::thread::spawn(|| {
                    if let Err(e) = desktop::opacity() {
                        eprintln!("{e:#}");
                    }
                });
            }
            Button::Edit => {
                if self.editor.is_some() {
                    self.finish_edit(cx);
                    w.focus(&self.focus);
                } else {
                    self.reader.pause();
                    let editor =
                        cx.new(|cx| TextBox::multi_line(3, cx).value(self.reader.source.clone()));
                    w.focus(editor.read(cx).focus_handle_ref());
                    self.editor = Some(editor);
                }
            }
            Button::Full => {
                if self.editor.is_none() {
                    w.focus(&self.focus);
                }
                self.resizing = false;
                if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
                    let actions = if w.is_fullscreen() {
                        "hl.dispatch(hl.dsp.window.fullscreen({action='unset',window=w})); hl.dispatch(hl.dsp.window.pin({action='on',window=w}))"
                    } else {
                        "hl.dispatch(hl.dsp.window.pin({action='off',window=w})); hl.dispatch(hl.dsp.window.fullscreen({action='set',window=w}))"
                    };
                    desktop::geometry(actions);
                } else {
                    w.toggle_fullscreen();
                }
            }
        }
        cx.notify();
    }
    fn tick(&mut self, w: &mut Window, cx: &mut Context<Self>) -> u64 {
        let mut changed = false;
        while let Ok(action) = self.rx.try_recv() {
            changed = true;
            match action {
                Action::Read(s) => {
                    self.editor = None;
                    self.reader.load(s, true);
                    self.follow = None;
                }
                Action::Copy(s) => {
                    if !s.trim().is_empty() && s != self.reader.last_copy {
                        self.reader.last_copy = s.clone();
                        if self.editor.is_some() {
                            continue;
                        }
                        self.reader.load(s, false);
                        self.follow = None;
                    }
                }
                Action::Control(s) => match s.as_str() {
                    "pause" => self.reader.pause(),
                    "next" => self.reader.next(),
                    "previous" => self.reader.previous(),
                    "start" => {
                        self.finish_edit(cx);
                        self.reader.start();
                    }
                    _ => {}
                },
                Action::Start(copy, selection) => {
                    let use_current = self.editor.is_some()
                        || (!self.reader.fresh
                            && !self.reader.playing
                            && !self.reader.complete
                            && self.reader.playable());
                    self.finish_edit(cx);
                    if !use_current && !copy.trim().is_empty() && copy != self.reader.last_copy {
                        self.reader.load(copy.clone(), true);
                    } else if !use_current
                        && !selection.trim().is_empty()
                        && selection != self.reader.last_selection
                        && !(self.reader.fresh && self.reader.source == copy.trim())
                    {
                        self.reader.load(selection.clone(), true);
                    } else if !self.reader.playable() {
                        self.reader.load(
                            if selection.trim().is_empty() {
                                copy.clone()
                            } else {
                                selection.clone()
                            },
                            true,
                        );
                    } else {
                        self.reader.start();
                    }
                    self.reader.last_copy = copy;
                    self.reader.last_selection = selection;
                }
            }
        }
        // GPUI's element hover listener only runs on mouse movement. A Wayland
        // pointer leave can be the last event the window receives.
        let fullscreen_changed = self.full != w.is_fullscreen();
        self.full = w.is_fullscreen();
        let keep_open = self.full || self.editor.is_some() || self.dragging_speed.is_some();
        if self
            .visibility
            .update(Instant::now(), w.is_window_hovered(), keep_open)
            || fullscreen_changed
        {
            self.resizing = false;
            self.sync_size(w);
            changed = true;
        }
        if self.appearance.elapsed() > Duration::from_secs(2) {
            let dark = desktop::dark().unwrap_or(self.dark);
            let r = desktop::rounding();
            changed |= self.dark != dark || self.radius != r;
            self.dark = dark;
            self.radius = r;
            self.appearance = Instant::now();
        }
        changed |= self.reader.tick();
        if changed || (self.reader.playing && self.mode == 0 && self.visibility.expanded) {
            cx.notify();
        }
        if self.reader.playing || self.visibility.collapse_at.is_some() {
            25
        } else {
            100
        }
    }
    fn button(
        &self,
        b: Button,
        label: impl IntoElement,
        tip: &'static str,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(tip)
            .h(px(24.))
            .min_w(px(23.))
            .px(px(3.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .when(!enabled, |d| d.opacity(0.38))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(rgba(0x72a8d930)))
                    .on_click(cx.listener(move |p, _, w, cx| p.act(b, w, cx)))
            })
            .tooltip(move |_, cx| cx.new(|_| Tip(tip)).into())
            .child(label)
    }
    fn speed_at(&self, x: Pixels) -> u8 {
        let bounds = self.slider_bounds.get();
        let offset = f32::from(x - bounds.left()) - 5.;
        let width = (f32::from(bounds.size.width) - 10.).max(1.);
        5 + (15. * (offset / width).clamp(0., 1.)).round() as u8
    }
    fn commit_speed(&mut self, step: u8, cx: &mut Context<Self>) {
        if self.reader.speed_step != step {
            self.reader.set_speed(step);
            desktop::save_speed(step);
        }
        cx.notify();
    }
    fn finish_speed(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging_speed.take().is_some() {
            self.commit_speed(self.speed_at(e.position.x), cx);
        }
    }
    fn speed_slider(&self, cx: &Context<Self>) -> impl IntoElement {
        let step = self.dragging_speed.unwrap_or(self.reader.speed_step);
        let bounds = self.slider_bounds.clone();
        let track = div()
            .id("speech-speed")
            .track_focus(&self.slider_focus)
            .w(px(88.))
            .h(px(22.))
            .rounded_md()
            .cursor_pointer()
            .focus(|d| d.bg(rgba(0x72a8d930)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, e: &MouseDownEvent, w, cx| {
                    w.focus(&p.slider_focus);
                    p.dragging_speed = Some(p.speed_at(e.position.x));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|p, e: &MouseMoveEvent, _, cx| {
                if p.dragging_speed.is_some() {
                    p.dragging_speed = Some(p.speed_at(e.position.x));
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_speed))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_speed))
            .on_key_down(cx.listener(|p, e: &KeyDownEvent, _, cx| {
                if e.keystroke.modifiers != Modifiers::default() {
                    return;
                }
                let value = p.reader.speed_step;
                let value = match e.keystroke.key.as_str() {
                    "left" | "down" => value.saturating_sub(1).max(5),
                    "right" | "up" => (value + 1).min(20),
                    "home" => 5,
                    "end" => 20,
                    _ => return,
                };
                p.commit_speed(value, cx);
                cx.stop_propagation();
            }))
            .tooltip(|_, cx| {
                cx.new(|_| Tip("Speech speed · use Left or Right to adjust"))
                    .into()
            })
            .child(
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |b, _, w, _| {
                        let left = b.left() + px(5.);
                        let width = b.size.width - px(10.);
                        let x = left + width * (f32::from(step - 5) / 15.);
                        let y = b.center().y;
                        let bar = |width| Bounds::new(point(left, y - px(2.)), size(width, px(4.)));
                        w.paint_quad(fill(bar(width), rgb(0x8593a3)).corner_radii(px(2.)));
                        w.paint_quad(fill(bar(x - left), rgb(0x519ad8)).corner_radii(px(2.)));
                        w.paint_quad(
                            fill(
                                Bounds::centered_at(point(x, y), size(px(10.), px(10.))),
                                rgb(0x519ad8),
                            )
                            .corner_radii(px(5.)),
                        );
                    },
                )
                .size_full(),
            );
        div()
            .flex()
            .items_center()
            .px_2()
            .gap_1()
            .text_size(px(11.))
            .flex_none()
            .child("Speed")
            .child(track)
            .child(format!("{:.1}×", f32::from(step) / 10.))
            .child(div().flex_1())
            .when(!self.reader.speakers.is_empty(), |d| {
                d.child(
                    div()
                        .id("choose-voice")
                        .cursor_pointer()
                        .rounded_md()
                        .px_1()
                        .hover(|d| d.bg(rgba(0x72a8d930)))
                        .child(if self.choosing_voice {
                            "Back"
                        } else {
                            "Voices ▾"
                        })
                        .tooltip(|_, cx| cx.new(|_| Tip("Choose narration voice")).into())
                        .on_click(cx.listener(|p, _, _, cx| {
                            p.reader.stop_sample(true);
                            p.choosing_voice = !p.choosing_voice;
                            p.choosing_language = false;
                            p.voice_group = p.reader.voice_group();
                            p.saved_speaker = desktop::preferred_speaker(p.voice_group);
                            cx.notify();
                        })),
                )
            })
    }
    fn voice_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let groups = [
            ("en-us", "English"),
            ("es", "Spanish"),
            ("fr-fr", "French"),
            ("it", "Italian"),
            ("pt-br", "Portuguese"),
            ("hi", "Hindi"),
            ("ja", "Japanese"),
            ("cmn", "Mandarin Chinese"),
        ];
        let name = groups
            .iter()
            .find(|g| g.0 == self.voice_group)
            .map_or("Languages", |g| g.1);
        let switch = div()
            .id("voice-language")
            .flex_none()
            .px_2()
            .cursor_pointer()
            .text_size(px(12.))
            .child(if self.choosing_language {
                "Choose a language".to_owned()
            } else {
                format!("{name} ▾")
            })
            .on_click(cx.listener(|p, _, _, cx| {
                p.choosing_language = !p.choosing_language;
                cx.notify();
            }));
        let mut list = div()
            .id(if self.choosing_language {
                "voice-languages"
            } else {
                self.voice_group
            })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2();
        if self.choosing_language {
            for (key, title) in groups {
                if !self.reader.speakers.iter().any(|s| s.group() == key) {
                    continue;
                }
                list = list.child(
                    div()
                        .id(title)
                        .h(px(24.))
                        .px_2()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgba(0x72a8d930)))
                        .child(title)
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.voice_group = key;
                            p.saved_speaker = desktop::preferred_speaker(key);
                            p.choosing_language = false;
                            cx.notify();
                        })),
                );
            }
        } else {
            for (i, speaker) in self
                .reader
                .speakers
                .iter()
                .enumerate()
                .filter(|(_, s)| s.group() == self.voice_group)
            {
                let selected = self.saved_speaker.as_deref() == Some(&speaker.id)
                    || (self.reader.voice_group() == self.voice_group
                        && self.reader.speaker_index() == Some(i));
                let choose = div()
                    .id(("speaker", i))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0x72a8d930)))
                    .child(format!(
                        "{}{} · {}",
                        if selected { "✓ " } else { "" },
                        speaker.name,
                        speaker.label()
                    ))
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.reader.select_speaker(i);
                        p.choosing_voice = false;
                        cx.notify();
                    }));
                let preview = div()
                    .id(("hear", i))
                    .px_2()
                    .h(px(24.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0x72a8d930)))
                    .child(if self.reader.sampling() == Some(i) {
                        "Stop"
                    } else {
                        "Hear"
                    })
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.reader.hear(i);
                        cx.notify();
                    }));
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(24.))
                        .text_size(px(12.))
                        .rounded_md()
                        .when(selected, |d| d.bg(rgba(0x519ad830)))
                        .child(choose)
                        .child(preview),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(switch)
            .child(list)
    }
    fn current_range(&self) -> Option<(usize, Range<usize>)> {
        if self.reader.complete
            || (self.reader.audio.is_none() && (self.reader.fresh || self.reader.playing))
        {
            return None;
        }
        let chunk = self.reader.doc.chunks.get(self.reader.index)?;
        let block = &self.reader.doc.blocks[chunk.block];
        let r = match self.mode {
            2 => 0..block.text.len(),
            0 => {
                let a = self.reader.audio.as_ref()?;
                let part = &block.text[chunk.range.clone()];
                let pos = (a.position().as_secs_f64() / a.duration.as_secs_f64().max(0.001))
                    .clamp(0., 1.);
                let weight = part
                    .unicode_words()
                    .map(|w| w.chars().count() + 2)
                    .sum::<usize>();
                let mut target = pos * weight as f64;
                let mut range = chunk.range.clone();
                for (offset, word) in part.unicode_word_indices() {
                    range = chunk.range.start + offset..chunk.range.start + offset + word.len();
                    target -= (word.chars().count() + 2) as f64;
                    if target < 0. {
                        break;
                    }
                }
                range
            }
            _ => chunk.range.clone(),
        };
        Some((chunk.block, r))
    }
    fn preview(&mut self) -> Stateful<Div> {
        let mut preview = div()
            .id("passage")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_2();
        let active = self.current_range();
        let mut i = 0;
        let mut row_index = 0;
        while i < self.reader.doc.blocks.len() {
            let kind = self.reader.doc.blocks[i].kind;
            let table = matches!(kind, Kind::Cell(..));
            let mut row = div()
                .flex()
                .w_full()
                .pb(px(if self.full { 12. } else { 5. }))
                .when(table, |d| {
                    d.gap_2().border_b_1().border_color(rgba(0x70809035))
                });
            loop {
                let b = &self.reader.doc.blocks[i];
                let mut marks = Vec::new();
                let current = active.as_ref().filter(|(idx, _)| *idx == i).map(|(_, r)| r);
                for run in &b.runs {
                    let mut cuts = vec![run.range.start, run.range.end];
                    if let Some(r) = current {
                        for edge in [r.start, r.end] {
                            if run.range.contains(&edge) {
                                cuts.push(edge);
                            }
                        }
                    }
                    cuts.sort_unstable();
                    cuts.dedup();
                    for pair in cuts.windows(2) {
                        let mut style = HighlightStyle::default();
                        if run.bold {
                            style.font_weight = Some(FontWeight::BOLD);
                        }
                        if run.italic {
                            style.font_style = Some(FontStyle::Italic);
                        }
                        if run.link {
                            style.color =
                                Some(rgb(if self.dark { 0x8cc4ff } else { 0x2861b8 }).into());
                        }
                        if run.mono {
                            style.background_color = Some(rgba(0x8793a528).into());
                        }
                        if current.is_some_and(|r| r.contains(&pair[0])) {
                            style.background_color =
                                Some(rgb(if self.dark { 0x29486a } else { 0xdbeaff }).into());
                        }
                        marks.push((pair[0]..pair[1], style));
                    }
                }
                if let Some(r) = current
                    && self.follow != Some((i, r.start))
                {
                    self.scroll.scroll_to_item(row_index);
                    self.follow = Some((i, r.start));
                }
                if kind == Kind::Item {
                    row = row.child("• ");
                }
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(kind == Kind::Heading, |d| {
                            d.font_weight(FontWeight::BOLD).text_size(px(if self.full {
                                26.
                            } else {
                                15.
                            }))
                        })
                        .when(kind == Kind::Code, |d| d.font_family("monospace"))
                        .child(StyledText::new(b.text.clone()).with_highlights(marks)),
                );
                i += 1;
                if !table || self.reader.doc.blocks.get(i).is_none_or(|b| b.kind != kind) {
                    break;
                }
            }
            preview = preview.child(row);
            row_index += 1;
        }
        preview
    }
}
impl Render for Player {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fg = if self.dark { 0xeef3fb } else { 0x0f2a44 };
        let bg = if self.dark { 0x0f1724 } else { 0xffffff };
        let muted = if self.dark { 0xb6c3d4 } else { 0x4a6079 };
        let mut root = div()
            .id("reader")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(if self.full { 0. } else { self.radius }))
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .font_family("Inter")
            .text_size(px(13.))
            .capture_key_down(cx.listener(|p, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    if p.choosing_voice {
                        p.reader.stop_sample(true);
                        p.choosing_voice = false;
                        cx.notify();
                    } else if w.is_fullscreen() {
                        p.act(Button::Full, w, cx)
                    } else {
                        p.act(Button::Close, w, cx)
                    }
                }
            }));
        let brand = div()
            .id("brand")
            .cursor_pointer()
            .w(px(23.))
            .h(px(22.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(div().w(px(17.)).h(px(8.)).rounded_full().bg(rgb(0xe2ae43)))
            .child(div().w(px(17.)).h(px(8.)).rounded_full().bg(rgb(0x519ad8)))
            .on_click(cx.listener(|p, _, w, cx| p.act(Button::Home, w, cx)));
        let active = self.reader.playing;
        let indicator = if active && self.reader.audio.is_some() {
            waveform().into_any_element()
        } else if active {
            "Ⅱ".into_any_element()
        } else {
            "▸".into_any_element()
        };
        let mut header = div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(3.))
            .px(px(4.))
            .child(brand)
            .child(
                div()
                    .id("title-drag")
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .when(!self.full, |d| {
                        d.cursor(CursorStyle::OpenHand)
                            .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                    })
                    .child("BvOs")
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(muted))
                            .child(concat!("v", env!("CARGO_PKG_VERSION"))),
                    ),
            )
            .child(
                self.button(
                    Button::Play,
                    indicator,
                    if active {
                        "Pause reading"
                    } else {
                        "Start reading"
                    },
                    self.reader.playable(),
                    cx,
                )
                .w(px(24.))
                .flex_none(),
            )
            .child(div().flex_1().h_full().when(!self.full, |d| {
                d.cursor(CursorStyle::OpenHand)
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
            }));
        if !self.reader.doc.chunks.is_empty() {
            header = header.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(muted))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(format!(
                        "{} / {}",
                        self.reader.index + 1,
                        self.reader.doc.chunks.len()
                    )),
            );
        }
        header = header
            .when(self.opacity, |d| {
                d.child(self.button(Button::Opacity, "◐", "Window opacity", true, cx))
            })
            .child(self.button(
                Button::Full,
                if self.full { "❐" } else { "⛶" },
                if self.full {
                    "Exit fullscreen"
                } else {
                    "Fullscreen"
                },
                true,
                cx,
            ))
            .child(self.button(Button::Close, "×", "Close", true, cx));
        root = root.child(header);
        if self.visibility.expanded {
            let in_table = self.reader.doc.table(self.reader.index).is_some();
            let control = div()
                .flex()
                .items_center()
                .gap(px(2.))
                .px_2()
                .h(px(29.))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_size(px(11.))
                        .text_color(rgb(muted))
                        .child(self.reader.status().to_owned()),
                )
                .child(self.button(
                    Button::Previous,
                    "│◂",
                    "Previous sentence",
                    self.reader.playable(),
                    cx,
                ))
                .child(self.button(
                    Button::Play,
                    if active { "Ⅱ" } else { "▸" },
                    "Play or pause",
                    self.reader.playable(),
                    cx,
                ))
                .child(self.button(
                    Button::Next,
                    "▸│",
                    if in_table {
                        "Skip table"
                    } else {
                        "Next sentence"
                    },
                    self.reader.playable()
                        && !self.reader.complete
                        && (in_table || self.reader.index + 1 < self.reader.doc.chunks.len()),
                    cx,
                ))
                .child(self.button(Button::Close, "■", "Stop and close", true, cx));
            root = root.child(control).child(self.speed_slider(cx));
            if self.choosing_voice {
                root = root.child(self.voice_list(cx));
            } else if !self.reader.source.is_empty() || self.editor.is_some() {
                let tools = div()
                    .flex()
                    .justify_end()
                    .px_2()
                    .text_size(px(11.))
                    .text_color(rgb(if self.dark { 0x8cc4ff } else { 0x2861b8 }))
                    .when(self.full && self.editor.is_none(), |d| {
                        d.child(self.button(
                            Button::Mode,
                            ["Word", "Sentence", "Paragraph"][self.mode],
                            "Change highlight mode",
                            true,
                            cx,
                        ))
                    })
                    .child(self.button(
                        Button::Edit,
                        if self.editor.is_some() {
                            "Done"
                        } else {
                            "Edit"
                        },
                        "Edit passage",
                        true,
                        cx,
                    ));
                root = root.child(tools);
                if let Some(editor) = &self.editor {
                    root = root.child(
                        div()
                            .id("editor")
                            .overflow_y_scroll()
                            .flex_1()
                            .px_2()
                            .child(editor.clone()),
                    );
                } else {
                    let preview = self.preview();
                    root = root.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .text_size(px(if self.full { 21. } else { 12. }))
                            .when(self.full, |d| d.font_family("Noto Serif").px_4())
                            .child(preview),
                    );
                }
            }
            if !self.full {
                root = root.child(
                    div()
                        .id("resize")
                        .w(px(20.))
                        .h(px(16.))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(rgb(muted))
                        .pl(px(3.))
                        .child("◣")
                        .tooltip(|_, cx| cx.new(|_| Tip("Resize player")).into())
                        .cursor(CursorStyle::ResizeUpRightDownLeft)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|player, _, w, _| {
                                player.resizing = true;
                                w.start_window_resize(ResizeEdge::BottomLeft)
                            }),
                        ),
                );
                let s = w.viewport_size();
                let actual = (f32::from(s.width), f32::from(s.height));
                if self.resizing
                    && !w.is_fullscreen()
                    && actual.0 >= 242.
                    && actual.1 >= 150.
                    && actual != self.card
                {
                    // The compositor can take pointer focus during a native resize.
                    self.visibility.collapse_at = None;
                    self.card = actual;
                    desktop::save_size(actual.0, actual.1);
                }
            }
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{CardVisibility, wave_heights};
    use std::time::{Duration, Instant};

    #[test]
    fn window_leave_rolls_up_without_an_element_hover_event() {
        let mut card = CardVisibility::default();
        let now = Instant::now();
        assert!(card.update(now, true, false));
        assert!(!card.update(now, false, false));
        assert!(!card.update(now + Duration::from_millis(139), false, false));
        assert!(card.update(now + Duration::from_millis(140), false, false));
        assert!(!card.expanded);
        assert!(card.collapse_at.is_none());
    }

    #[test]
    fn reentry_and_interactions_cancel_pending_rollup() {
        for (hovered, keep_open) in [(true, false), (false, true)] {
            let mut card = CardVisibility::default();
            let now = Instant::now();
            card.update(now, true, false);
            card.update(now, false, false);
            card.update(now + Duration::from_millis(100), hovered, keep_open);
            let later = now + Duration::from_secs(1);
            assert!(!card.update(later, false, false));
            assert!(card.expanded);
            assert!(card.update(later + Duration::from_millis(140), false, false));
            assert!(!card.expanded);
        }
    }

    #[test]
    fn waveform_loops_and_peaks_at_the_center() {
        assert_eq!(wave_heights(0.), [3.; 5]);
        assert_eq!(wave_heights(1.), [3.; 5]);
        let bars = wave_heights(0.5);
        assert_eq!(bars[2], 14.);
        assert!(bars[0] < bars[1] && bars[1] < bars[2]);
        assert_eq!(bars[0], bars[4]);
        assert_eq!(bars[1], bars[3]);
    }
}
