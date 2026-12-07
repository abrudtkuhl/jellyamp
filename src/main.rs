//! JellyAmp: a Winamp-flavoured Jellyfin music player.

#![forbid(unsafe_code)]

mod api;
mod app;
mod audio;
mod view;

use rune::AppSpec;

type Scene = (&'static str, fn(&mut app::State));

#[cfg(debug_assertions)]
const SCENES: &[Scene] = &[
    ("connect", |s: &mut app::State| {
        s.screen = app::Screen::Connect;
        s.session = None;
        s.error = None;
    }),
    ("demo", app::demo),
];

#[cfg(not(debug_assertions))]
const SCENES: &[Scene] = &[("connect", |s: &mut app::State| {
    s.screen = app::Screen::Connect;
    s.session = None;
    s.error = None;
})];

fn main() {
    rune::run(AppSpec::<app::State> {
        min_size: Some((860.0, 560.0)),
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        scenes: SCENES,
        ..AppSpec::new("JellyAmp", (1080.0, 700.0), app::init, view::view)
    });
}
