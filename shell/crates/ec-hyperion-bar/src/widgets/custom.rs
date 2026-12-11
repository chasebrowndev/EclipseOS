// SPDX-License-Identifier: AGPL-3.0-only
//! A `widget "<name>" { … }` block: an icon and a line of text as the core,
//! the first detail line as the revealed section.
//!
//! The text is a command's output and therefore **untrusted**: it is drawn as
//! plain text (iced has no markup to inject), cut to one line with control
//! characters dropped, and it is never logged — not here, not on failure.
//! The `on-click`/`on-scroll-*` argv are the user's own config and run through
//! the custom service, never a shell.
//!
//! A `source` block runs nothing: it is resolved here, from the state the
//! other widgets already hold ([`resolve`]). A block with an icon and an
//! empty line shows the icon alone; one with neither takes no room.

use iced::mouse::ScrollDelta;
use iced::widget::{mouse_area, text, Row};
use iced::Alignment;

use ec_services::custom::{Output, WidgetSpec};
use ec_ui::tokens::{bar, color, font, size};
use ec_ui::widget::{self as parts, ShellFrame};

use super::{Action, Feed as Routed, Parts, Spans};
use crate::app::Message;

#[derive(Debug, Default)]
pub struct State {
    /// The last good output. A failure clears it: stale output presented as
    /// current is worse than none.
    pub out: Option<Output>,
    /// The wheel over this block, counted in notches.
    pub wheel: super::Notches,
}

#[derive(Debug, Clone)]
pub enum Feed {
    Output(Output),
    Failed,
    /// Run one of the block's own argv.
    Run(Vec<String>),
    /// The wheel moved over the block: `up` or `down` runs, once a whole
    /// notch has turned.
    Wheel {
        delta: ScrollDelta,
        up: Vec<String>,
        down: Vec<String>,
    },
}

pub fn update(state: &mut State, feed: Feed) -> Option<Action> {
    match feed {
        Feed::Output(o) => state.out = Some(o),
        Feed::Failed => state.out = None,
        Feed::Run(argv) => return (!argv.is_empty()).then_some(Action::Run(argv)),
        Feed::Wheel { delta, up, down } => {
            let argv = match state.wheel.count(delta, std::time::Instant::now()) {
                0 => return None,
                n if n > 0 => up,
                _ => down,
            };
            return (!argv.is_empty()).then_some(Action::Run(argv));
        }
    }
    None
}

/// The most text a custom cell will hold.
const MAX_CHARS: usize = (bar::MEDIA_TEXT_W / bar::CHAR_W) as usize;

/// One printable line of untrusted output, at most [`MAX_CHARS`].
fn line(s: &str) -> String {
    let first = s.lines().next().unwrap_or_default();
    let clean: String = first.chars().filter(|c| !c.is_control()).collect();
    parts::elide(clean.trim(), MAX_CHARS)
}

/// The width a line of text takes, within the cell's bounds.
fn text_w(s: &str) -> f32 {
    (s.chars().count() as f32 * bar::CHAR_W).clamp(bar::MARK, bar::MEDIA_TEXT_W)
}

fn icon_w(spec: &WidgetSpec) -> f32 {
    if spec.icon.is_some() {
        bar::MARK + bar::WIDGET_GAP
    } else {
        0.0
    }
}

fn detail(out: &Output) -> Option<String> {
    out.detail.first().map(|d| line(d)).filter(|d| !d.is_empty())
}

/// A `source` block's line: the shipped source's reading through `format`
/// (`{}` is the value). `None` while the source has nothing to say.
pub fn resolve(source: &str, format: &str, widgets: &super::State) -> Option<String> {
    let sample = widgets.usage.sample.as_ref();
    let np = widgets.now_playing.player.as_ref();
    let readings = ec_ui::reading::Readings {
        cpu: sample.map(|s| s.cpu),
        mem: sample.and_then(|s| s.mem),
        gpu: sample.and_then(|s| s.gpu),
        disk: sample.and_then(|s| s.disk),
        volume: widgets.volume.sink.as_ref().map(|s| (s.volume, s.muted)),
        title: np.map(|p| p.title.clone()),
        artist: np.and_then(|p| p.artist.clone()),
    };
    ec_ui::reading::line(source, format, &readings)
}

pub fn spans(out: Option<&Output>, spec: &WidgetSpec) -> Spans {
    let Some(out) = out else {
        return Spans::default();
    };
    let body = line(&out.text);
    if body.is_empty() && spec.icon.is_none() {
        return Spans::default();
    }
    let text = if body.is_empty() { 0.0 } else { text_w(&body) };
    Spans {
        core: (icon_w(spec) + text).max(bar::MARK),
        revealed: detail(out).map_or(0.0, |d| text_w(&d)),
        lead: 0.0,
        present: true,
    }
}

/// The block's icon: a path if it looks like one, else a theme name.
fn icon(name: &str) -> Option<std::path::PathBuf> {
    if name.contains('/') {
        Some(std::path::PathBuf::from(name))
    } else {
        crate::icons::symbolic(name)
    }
}

fn msg(name: &str, f: Feed) -> Message {
    Message::Widget(Routed::Custom(name.to_owned(), f))
}

pub fn view<'a>(out: Option<Output>, spec: &'a WidgetSpec, frame: ShellFrame) -> Parts<'a> {
    let Some(out) = out else {
        return Parts::empty();
    };
    let base = if out.state.as_deref() == Some("critical") {
        color::danger()
    } else {
        color::text_secondary()
    };
    let alpha = frame.core_alpha();
    let body = line(&out.text);
    // Only a widget with a click action steps brighter under the pointer.
    let clickable = spec.on_click.is_some();
    let face = |lit: bool| {
        let ink = parts::hover_ink(base, lit && clickable).scale_alpha(alpha);
        let mut core = Row::new().spacing(bar::WIDGET_GAP).align_y(Alignment::Center);
        if let Some(name) = &spec.icon {
            core = core.push(parts::mark(icon(name), bar::MARK, ink));
        }
        if !body.is_empty() {
            core = core.push(
                text(body.clone())
                    .font(font::DATA)
                    .size(size::MONO)
                    .color(ink)
                    .wrapping(text::Wrapping::None),
            );
        }
        core.into()
    };
    let core = if clickable {
        parts::hover_lit(face)
    } else {
        face(false)
    };
    let mut area = mouse_area(core);
    if let Some(argv) = &spec.on_click {
        area = area.on_press(msg(&spec.name, Feed::Run(argv.clone())));
    }
    if spec.on_scroll_up.is_some() || spec.on_scroll_down.is_some() {
        let (name, up, down) = (
            spec.name.clone(),
            spec.on_scroll_up.clone().unwrap_or_default(),
            spec.on_scroll_down.clone().unwrap_or_default(),
        );
        area = area.on_scroll(move |delta| {
            msg(
                &name,
                Feed::Wheel {
                    delta,
                    up: up.clone(),
                    down: down.clone(),
                },
            )
        });
    }
    let revealed = detail(&out).map(|d| {
        text(d)
            .font(font::DATA)
            .size(size::MICRO)
            .color(color::text_tertiary().scale_alpha(frame.revealed_alpha()))
            .wrapping(text::Wrapping::None)
            .into()
    });
    Parts {
        core: area.into(),
        revealed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ec_services::custom::Kind;

    fn spec() -> WidgetSpec {
        WidgetSpec {
            name: "weather".into(),
            kind: Kind::Stream {
                argv: vec!["x".into()],
            },
            icon: None,
            on_click: None,
            on_scroll_up: None,
            on_scroll_down: None,
        }
    }

    fn out(text: &str) -> Output {
        Output {
            text: text.into(),
            detail: Vec::new(),
            tooltip: None,
            state: None,
        }
    }

    /// Untrusted output is one printable line, bounded, whatever it sent.
    #[test]
    fn output_is_one_bounded_printable_line() {
        let s = line("18°C\x1b[31m red\nsecond line");
        assert!(!s.contains('\n'));
        assert!(!s.chars().any(char::is_control));
        assert!(line(&"x".repeat(500)).chars().count() <= MAX_CHARS);
    }

    #[test]
    fn empty_or_failed_output_takes_no_room() {
        let mut st = State::default();
        update(&mut st, Feed::Output(out("   ")));
        assert!(!spans(st.out.as_ref(), &spec()).present);
        let iconic = WidgetSpec {
            icon: Some("weather-clear".into()),
            ..spec()
        };
        assert!(
            spans(st.out.as_ref(), &iconic).present,
            "an icon alone still shows"
        );
        update(&mut st, Feed::Output(out("18°C")));
        assert!(spans(st.out.as_ref(), &spec()).present);
        update(&mut st, Feed::Failed);
        assert!(!spans(st.out.as_ref(), &spec()).present);
    }

    #[test]
    fn a_source_reads_the_other_widgets_state() {
        let mut w = super::super::State::default();
        assert_eq!(resolve("usage.cpu", "{}", &w), None);
        w.usage.sample = Some(ec_services::usage::Sample {
            cpu: 0.42,
            mem: None,
            gpu: None,
            disk: None,
        });
        assert_eq!(resolve("usage.cpu", "CPU {}", &w).as_deref(), Some("CPU 42%"));
        assert_eq!(resolve("usage.mem", "{}", &w), None);
    }

    /// A zero delta is not a scroll down, and one click is one run.
    #[test]
    fn the_wheel_runs_once_per_notch() {
        let mut st = State::default();
        let wheel = |y: f32, lines: bool| Feed::Wheel {
            delta: if lines {
                ScrollDelta::Lines { x: 0.0, y }
            } else {
                ScrollDelta::Pixels { x: 0.0, y }
            },
            up: vec!["up".into()],
            down: vec!["down".into()],
        };
        let runs: Vec<_> = [wheel(0.0, false), wheel(1.0, true), wheel(15.0, false)]
            .into_iter()
            .filter_map(|f| update(&mut st, f))
            .collect();
        assert_eq!(runs, [Action::Run(vec!["up".into()])]);
    }

    #[test]
    fn an_empty_argv_runs_nothing() {
        assert_eq!(update(&mut State::default(), Feed::Run(Vec::new())), None);
    }
}
