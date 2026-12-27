//! The Winamp-flavoured skin: connect panel, library browser, album view and transport bar.

use rune::{Color, Cx, El, GrowthSpec, ScrollSpec, TextStyle, col, el, row, text, text_input};

use crate::api::{Album, Track};
use crate::app::{self, LibraryTab, Screen, State};

fn hex(value: &str) -> Color {
    rune::color::hex(value).expect("valid hex colour")
}

fn ui(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

fn mono(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).mono()
}

#[derive(Clone)]
#[allow(dead_code)]
struct Pal {
    bg: Color,
    panel: Color,
    raised: Color,
    sunken: Color,
    bevel_mid: Color,
    bevel_dark: Color,
    text: Color,
    green: Color,
    green_bright: Color,
    green_dim: Color,
    dim: Color,
    faint: Color,
    red: Color,
    // Winamp signature colors
    amber: Color,
    amber_bright: Color,
    amber_dim: Color,
    // UI accents
    accent: Color,
    accent_bright: Color,
    muted: Color,
    // LCD display colors
    lcd: Color,
    lcd_bg: Color,
    lcd_line: Color,
}

impl Pal {
    fn dark() -> Self {
        Pal {
            bg: hex("#0d0d0d"),
            panel: hex("#1a1a1a"),
            raised: hex("#2d2d2d"),
            sunken: hex("#121212"),
            bevel_mid: hex("#353535"),
            bevel_dark: hex("#050505"),
            text: hex("#e8e8e8"),
            green: hex("#7dff5a"),
            green_bright: hex("#a7ff8d"),
            green_dim: hex("#4f9a43"),
            red: hex("#ff5546"),
            dim: hex("#6a6a6a"),
            faint: hex("#444444"),
            // Winamp signature amber/orange
            amber: hex("#ffbf00"),
            amber_bright: hex("#ffd851"),
            amber_dim: hex("#b36e00"),
            // UI accent cyan/blue
            accent: hex("#00d4ff"),
            accent_bright: hex("#51e8ff"),
            muted: hex("#2a2a2a"),
            // LCD display
            lcd: hex("#061008"),
            lcd_bg: hex("#050505"),
            lcd_line: hex("#133617"),
        }
    }

    #[allow(dead_code)]
    fn winamp_modern() -> Self {
        Pal {
            bg: hex("#050505"),
            panel: hex("#121212"),
            raised: hex("#1e1e1e"),
            sunken: hex("#0a0a0a"),
            bevel_mid: hex("#252525"),
            bevel_dark: hex("#000000"),
            text: hex("#ffffff"),
            green: hex("#7dff5a"),
            green_bright: hex("#a7ff8d"),
            green_dim: hex("#4f9a43"),
            red: hex("#ff5546"),
            dim: hex("#888888"),
            faint: hex("#555555"),
            amber: hex("#ffbf00"),
            amber_bright: hex("#ffd851"),
            amber_dim: hex("#b36e00"),
            accent: hex("#00ff88"),
            accent_bright: hex("#51ffaa"),
            muted: hex("#1a1a1a"),
            lcd: hex("#061008"),
            lcd_bg: hex("#050505"),
            lcd_line: hex("#133617"),
        }
    }
}

pub fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let p = Pal::dark();
    let body = match s.screen {
        Screen::Connect => connect_screen(s, &p),
        Screen::Library => library_screen(s, &p),
    };
    col()
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(titlebar(&p, _cx))
        .child(body.grow(1.0).min_h(0.0))
        .child(player_bar(s, &p))
        .child(connection_footer(s, &p))
}

// ---------------------------------------------------------------- chrome

fn titlebar(p: &Pal, cx: &Cx<State>) -> El {
    row()
        .w_full()
        .h(30.0)
        .px(12.0)
        .pl(cx.titlebar_inset() + 10.0)
        .center_y()
        .justify_between()
        .fill(hex("#222320"))
        .border(1.0, p.bevel_dark)
        .child(
            row()
                .key("play-random")
                .h(20.0)
                .px(8.0)
                .gap(5.0)
                .radius(2.0)
                .fill(p.raised)
                .border(1.0, p.bevel_mid)
                .center_y()
                .hover(p.green_dim.alpha(0.3))
                .on_press(|s: &mut State| app::play_random(s))
                .child(text("▶").font(ui(8.0, 700.0)).color(p.green))
                .child(
                    text("PLAY RANDOM")
                        .font(ui(8.5, 700.0).tracking(0.8))
                        .color(p.green),
                ),
        )
        .child(el().grow(1.0))
        .child(
            text("JELLYAMP")
                .font(TextStyle::new(11.0, 800.0).tracking(2.0))
                .color(p.green),
        )
}

// ---------------------------------------------------------------- connect

fn connect_screen(s: &State, p: &Pal) -> El {
    let mut card = col()
        .w(452.0)
        .gap(14.0)
        .padding(26.0)
        .radius(6.0)
        .fill(p.panel)
        .border(1.0, p.bevel_mid)
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(
                    el().size(42.0, 42.0)
                        .radius(21.0)
                        .fill(p.lcd)
                        .border(1.0, p.green_dim)
                        .center()
                        .child(text("♪").font(ui(20.0, 700.0)).color(p.green)),
                )
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text("JELLYAMP")
                                .font(TextStyle::new(16.0, 800.0).tracking(2.2))
                                .color(p.green),
                        )
                        .child(
                            text("JELLYFIN MUSIC. WINAMP SOUL.")
                                .font(mono(10.0, 500.0))
                                .color(p.faint),
                        ),
                ),
        )
        .child(el().w_full().h(1.0).fill(p.bevel_dark))
        .child(field(
            "SERVER ADDRESS",
            &s.server,
            p,
            false,
            |s: &mut State| &mut s.server,
        ))
        .child(field("USERNAME", &s.user, p, false, |s: &mut State| {
            &mut s.user
        }))
        .child(password_field(s, p));

    if let Some(error) = &s.error {
        card = card.child(text(error.clone()).font(ui(11.0, 500.0)).color(p.red));
    }

    let label = if s.busy { "CONNECTING…" } else { "CONNECT" };
    card = card.child(
        el().key("connect")
            .w_full()
            .h(36.0)
            .radius(3.0)
            .fill(if s.busy { p.green_dim } else { p.green })
            .center()
            .on_press(|s: &mut State| app::connect(s))
            .child(
                text(label)
                    .font(ui(12.0, 800.0).tracking(1.2))
                    .color(hex("#08120a")),
            ),
    );
    card = card.child(
        text("Sign in with your Jellyfin account. The access token stays on this device.")
            .font(ui(10.0, 400.0))
            .color(p.faint),
    );

    col().w_full().h_full().fill(p.bg).center().child(card)
}

fn field(
    label: &str,
    edit: &rune::TextEdit,
    p: &Pal,
    secure: bool,
    access: fn(&mut State) -> &mut rune::TextEdit,
) -> El {
    let mut input = text_input(edit, ui(13.0, 400.0))
        .key(label.to_lowercase().replace(' ', "-"))
        .w_full()
        .h(48.0)
        .px(10.0)
        .py(8.0)
        .radius(3.0)
        .fill(p.sunken)
        .border(1.0, p.bevel_dark)
        .color(p.text)
        .placeholder(
            if label == "SERVER ADDRESS" {
                "http://your-server:8096"
            } else {
                ""
            },
            p.faint,
        )
        // Route every keystroke back into state; without this the field is read-only.
        .on_edit(access)
        .on_submit(|s: &mut State, _| app::connect(s));
    if secure {
        input = input.secure();
    }
    // Always a single line, and applied last so it resets `wrap_anywhere` set by `secure`.
    let input = input.single_line();
    col()
        .w_full()
        .gap(6.0)
        .child(text(label).font(ui(9.5, 700.0).tracking(1.0)).color(p.dim))
        .child(input)
}

fn password_field(s: &State, p: &Pal) -> El {
    let mut input = text_input(&s.pass, ui(13.0, 400.0))
        .key("password")
        .w_full()
        .h(34.0)
        .px(10.0)
        .py(8.0)
        .radius(3.0)
        .fill(p.sunken)
        .border(1.0, p.bevel_dark)
        .color(p.text)
        .placeholder("", p.faint)
        .on_edit(|s: &mut State| &mut s.pass)
        .on_submit(|s: &mut State, _| app::connect(s))
        .secure()
        .single_line();
    if s.show_password {
        // `Masking::Shown`: plain characters, all other secure protections kept.
        input = input.revealed(true);
    }
    let label = if s.show_password { "HIDE" } else { "SHOW" };
    let show = s.show_password;
    col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .justify_between()
                .center_y()
                .child(
                    text("PASSWORD")
                        .font(ui(9.5, 700.0).tracking(1.0))
                        .color(p.dim),
                )
                .child(
                    text(label)
                        .font(ui(9.0, 600.0).tracking(0.5))
                        .color(p.faint)
                        .on_press(move |s: &mut State| s.show_password = !show),
                ),
        )
        .child(input)
}

// ---------------------------------------------------------------- library

fn library_screen(s: &State, p: &Pal) -> El {
    if !s.sidebar_collapsed {
        row()
            .w_full()
            .h_full()
            .child(sidebar(s, p))
            .child(main_panel(s, p).grow(1.0).min_w(0.0))
    } else {
        row().w_full().h_full().child(
            col()
                .w_full()
                .h_full()
                .child(
                    row()
                        .w_full()
                        .h(36.0)
                        .px(12.0)
                        .center_y()
                        .fill(p.panel)
                        .border(1.0, p.bevel_mid)
                        .child(
                            text("☰  MENU")
                                .font(ui(11.0, 700.0))
                                .color(p.accent)
                                .on_press(|s: &mut State| s.sidebar_collapsed = false),
                        ),
                )
                .child(main_panel(s, p).grow(1.0).min_h(0.0)),
        )
    }
}

fn connection_footer(s: &State, p: &Pal) -> El {
    let (label, detail, online) = match &s.session {
        Some(session) => (
            "CONNECTED",
            format!(
                "{}     {}     {}",
                session
                    .server
                    .trim_start_matches("http://")
                    .trim_start_matches("https://"),
                session.user_name,
                if s.using_transcode {
                    format!("▶ {}kbps", s.transcode_bitrate / 1000)
                } else {
                    "♫ Direct".to_string()
                }
            ),
            true,
        ),
        None => (
            "OFFLINE",
            "Connect to your Jellyfin server".to_string(),
            false,
        ),
    };
    let mut footer = row()
        .w_full()
        .h(24.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(hex("#20211e"))
        .border(1.0, p.bevel_dark)
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(if online { p.green } else { p.faint }),
        )
        .child(
            text(label)
                .font(mono(9.0, 700.0).tracking(0.7))
                .color(if online { p.green_dim } else { p.faint }),
        )
        .child(text(detail).font(mono(9.0, 400.0)).color(p.dim));
    if online {
        footer = footer.child(el().grow(1.0)).child(
            text("DISCONNECT")
                .font(mono(9.0, 700.0).tracking(0.7))
                .color(p.faint)
                .on_press(|s: &mut State| app::disconnect(s)),
        );
        footer = footer.child(
            el().w(80.0).h(24.0)
                .px(8.0)
                .radius(3.0)
                .fill(p.panel)
                .border(1.0, p.bevel_mid)
                .center_y()
                .on_press(|s: &mut State| app::refresh_library(s))
                .child(
                    text("REFRESH")
                        .font(mono(9.0, 700.0).tracking(0.7))
                        .color(p.green_dim),
                ),
        );
    }
    footer
}

fn sidebar(s: &State, p: &Pal) -> El {
    let header = row()
        .h(28.0)
        .px(10.0)
        .center_y()
        .fill(p.raised)
        .border(1.0, p.bevel_dark)
        .child(
            text("‹")
                .font(ui(14.0, 700.0))
                .color(p.dim)
                .on_press(|s: &mut State| s.sidebar_collapsed = true),
        );

    let tab_button = |label: &'static str, tab: LibraryTab, active: bool| {
        row()
            .w_full()
            .h(28.0)
            .px(8.0)
            .center_y()
            .radius(3.0)
            .fill(if active { p.raised } else { p.panel })
            .child(
                text(label)
                    .font(ui(10.0, if active { 650.0 } else { 450.0 }).tracking(0.8))
                    .color(if active { p.text } else { p.dim }),
            )
            .on_press(move |s: &mut State| {
                s.library_tab = tab;
                if tab == LibraryTab::Songs {
                    app::load_songs(s);
                } else {
                    s.open_album = None;
                }
            })
    };
    let nav = col()
        .w_full()
        .padding(6.0)
        .gap(2.0)
        .fill(p.panel)
        .child(tab_button(
            "ALBUMS",
            LibraryTab::Albums,
            s.library_tab == LibraryTab::Albums,
        ))
        .child(tab_button(
            "SONGS",
            LibraryTab::Songs,
            s.library_tab == LibraryTab::Songs,
        ));

    // Long lists are virtualized: only the rows on screen are built and laid out.
    let mut list = col().w_full().gap(1.0).scroll(ScrollSpec::default());
    if s.library_tab == LibraryTab::Albums && s.albums.is_empty() {
        let message = if s.busy { "Loading…" } else { "No albums." };
        list = list.child(
            col()
                .w_full()
                .padding(16.0)
                .gap(6.0)
                .child(text(message).font(ui(11.0, 400.0)).color(p.faint)),
        );
    }
    if s.library_tab == LibraryTab::Albums {
        if !s.albums.is_empty() {
            let pal = p.clone();
            list = list.child(
                col()
                    .key("album-rows")
                    .w_full()
                    .gap(1.0)
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        s.albums.len(),
                        54.0,
                        |s: &State, i| s.albums[i].id.clone().into(),
                        move |s: &State, i| album_row(s, &s.albums[i], &pal),
                    ),
            );
        }
    } else if s.tracks.is_empty() {
        list = list.child(
            col().w_full().padding(16.0).gap(8.0).child(
                text(if s.busy {
                    "Loading songs…"
                } else {
                    "No songs found."
                })
                .font(ui(11.0, 400.0))
                .color(p.faint),
            ),
        );
    } else {
        let pal = p.clone();
        list = list.child(
            col()
                .key("song-rows")
                .w_full()
                .gap(1.0)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    s.tracks.len(),
                    34.0,
                    |s: &State, i| s.tracks[i].id.clone().into(),
                    move |s: &State, i| track_row(s, &s.tracks[i], &pal),
                ),
        );
    }

    let mut sidebar_col = col()
        .w(292.0)
        .h_full()
        .fill(p.panel)
        .border(1.0, p.bevel_dark)
        .child(header)
        .child(nav)
        .child(list.grow(1.0).min_h(0.0));
    if let Some(error) = &s.error {
        sidebar_col = sidebar_col.child(
            col()
                .w_full()
                .px(12.0)
                .py(8.0)
                .fill(p.sunken)
                .border(1.0, p.bevel_dark)
                .child(text(error.clone()).font(ui(10.0, 400.0)).color(p.red)),
        );
    }
    sidebar_col
}

fn album_row(s: &State, album: &Album, p: &Pal) -> El {
    let selected = s.open_album.as_deref() == Some(album.id.as_str());
    let id = album.id.clone();
    let art = match album
        .has_art
        .then(|| app::album_art(s, &album.id))
        .flatten()
    {
        Some(image) => el().size(38.0, 38.0).radius(2.0).pixels(image.pixels()),
        None => el()
            .size(38.0, 38.0)
            .radius(2.0)
            .fill(p.sunken)
            .center()
            .child(text("♪").font(ui(14.0, 400.0)).color(p.faint)),
    };
    let mut row_el = row()
        .key(format!("album-{}", album.id))
        .h(54.0)
        .px(9.0)
        .gap(10.0)
        .center_y()
        .fill(if selected { p.raised } else { p.panel })
        .hover(p.raised.alpha(0.6))
        .press(p.green_dim.alpha(0.25))
        .on_press(move |s: &mut State| app::open_album(s, id.clone()))
        .child(art)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(album.name.clone())
                        .font(ui(12.5, 600.0))
                        .color(if selected { p.green_bright } else { p.text })
                        .truncate(),
                )
                .child(
                    text(album.artist.clone())
                        .font(ui(10.5, 400.0))
                        .color(p.dim)
                        .truncate(),
                ),
        );
    if selected {
        row_el = row_el.border(0.0, p.green);
    }
    row_el
}

fn main_panel(s: &State, p: &Pal) -> El {
    let content = match &s.open_album {
        Some(id) => match s.albums.iter().find(|a| &a.id == id) {
            Some(album) => album_view(s, album, p),
            None => placeholder(p, "Loading album…"),
        },
        None if s.albums.is_empty() => placeholder(
            p,
            if s.busy {
                "Loading library…"
            } else {
                "No albums found."
            },
        ),
        None => home_screen(s, p),
    };
    col().h_full().fill(p.bg).child(content.key("main-content"))
}

fn home_screen(s: &State, p: &Pal) -> El {
    let count = s.albums.len();
    let lead = s.albums.first();
    let mut recent = col().w_full().gap(2.0);
    for album in s.albums.iter().take(5) {
        recent = recent.child(album_row(s, album, p));
    }
    let mut hero = col()
        .grow(1.0)
        .gap(8.0)
        .justify_center()
        .child(
            text("JELLYAMP  /  MUSIC LIBRARY")
                .font(mono(10.0, 700.0).tracking(1.2))
                .color(p.green_dim),
        )
        .child(
            text("Welcome back.")
                .font(TextStyle::new(28.0, 800.0))
                .color(p.text),
        )
        .child(
            text(format!("{} albums ready to play", count))
                .font(ui(12.0, 400.0))
                .color(p.dim),
        );
    if lead.is_some() {
        hero = hero.child(
            el().key("home-feature-play")
                .h(34.0)
                .w(150.0)
                .mt(10.0)
                .radius(3.0)
                .fill(p.green)
                .center()
                .on_press(|s: &mut State| app::play_first_album(s))
                .child(
                    text("▶  PLAY SOMETHING")
                        .font(ui(10.0, 800.0).tracking(0.5))
                        .color(hex("#08120a")),
                ),
        );
    }
    let feature_art = lead
        .filter(|a| a.has_art)
        .and_then(|a| app::album_art(s, &a.id))
        .map(|image| el().size(142.0, 142.0).radius(3.0).pixels(image.pixels()))
        .unwrap_or_else(|| {
            el().size(142.0, 142.0)
                .radius(3.0)
                .fill(p.lcd)
                .border(1.0, p.lcd_line)
                .center()
                .child(text("♫").font(ui(44.0, 700.0)).color(p.green_dim))
        });
    let mut content = col()
        .w_full()
        .h_full()
        .gap(20.0)
        .padding(24.0)
        .fill(p.bg)
        .child(
            row()
                .w_full()
                .h(180.0)
                .gap(22.0)
                .padding(18.0)
                .radius(4.0)
                .fill(p.panel)
                .border(1.0, p.bevel_dark)
                .child(feature_art)
                .child(hero),
        );
    if count > 0 {
        content = content.child(
            col()
                .w_full()
                .gap(10.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(
                            text("RECENTLY IN YOUR LIBRARY")
                                .font(ui(10.0, 700.0).tracking(1.1))
                                .color(p.dim),
                        )
                        .child(
                            text(format!("{} ALBUMS", count))
                                .font(mono(9.0, 500.0))
                                .color(p.faint),
                        ),
                )
                .child(recent),
        );
    } else if s.busy {
        content = content.child(
            text("Loading your albums…")
                .font(ui(12.0, 400.0))
                .color(p.faint),
        );
    }
    content.scroll(ScrollSpec::default())
}

fn placeholder(p: &Pal, message: &str) -> El {
    el().w_full().h_full().center().child(
        col()
            .center()
            .gap(8.0)
            .child(text("♪").font(ui(40.0, 300.0)).color(p.bevel_mid))
            .child(
                text(message.to_string())
                    .font(ui(12.0, 400.0))
                    .color(p.faint),
            ),
    )
}

fn album_view(s: &State, album: &Album, p: &Pal) -> El {
    let art = match album
        .has_art
        .then(|| app::album_art(s, &album.id))
        .flatten()
    {
        Some(image) => el().size(112.0, 112.0).radius(3.0).pixels(image.pixels()),
        None => el()
            .size(112.0, 112.0)
            .radius(3.0)
            .fill(p.sunken)
            .center()
            .child(text("♪").font(ui(34.0, 300.0)).color(p.faint)),
    };

    let facts = row()
        .gap(10.0)
        .center_y()
        .child(
            text(album.year.map(|y| y.to_string()).unwrap_or_default())
                .key("year")
                .font(mono(10.0, 500.0))
                .color(p.faint),
        )
        .child(el().key("fact-div").w(1.0).h(10.0).fill(p.bevel_mid))
        .child(
            text(format!(
                "{} TRACK{}",
                s.tracks.len(),
                if s.tracks.len() == 1 { "" } else { "S" }
            ))
            .key("track-count")
            .font(mono(10.0, 500.0))
            .color(p.faint),
        );

    let header = row().w_full().gap(16.0).padding(20.0).child(art).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(5.0)
            .child(
                text(album.name.clone())
                    .font(TextStyle::new(20.0, 700.0))
                    .color(p.text),
            )
            .child(
                text(album.artist.clone())
                    .font(ui(13.0, 400.0))
                    .color(p.dim),
            )
            .child(facts)
            .child(
                el().key("play-all")
                    .h(28.0)
                    .px(16.0)
                    .radius(3.0)
                    .fill(p.raised)
                    .border(1.0, p.bevel_mid)
                    .center()
                    .on_press(|s: &mut State| app::play_index(s, 0))
                    .child(
                        text("PLAY ALL")
                            .font(ui(10.0, 700.0).tracking(0.8))
                            .color(p.green),
                    ),
            ),
    );

    let mut list = col().w_full().gap(1.0).scroll(ScrollSpec::default());
    if s.tracks.is_empty() {
        list = list.child(
            col().padding(20.0).child(
                text(if s.busy {
                    "Loading tracks…"
                } else {
                    "No tracks in this album."
                })
                .font(ui(11.0, 400.0))
                .color(p.faint),
            ),
        );
    } else {
        let pal = p.clone();
        list = list.child(
            col()
                .key("album-tracks")
                .w_full()
                .gap(1.0)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    s.tracks.len(),
                    34.0,
                    |s: &State, i| s.tracks[i].id.clone().into(),
                    move |s: &State, i| track_row(s, &s.tracks[i], &pal),
                ),
        );
    }

    col()
        .w_full()
        .h_full()
        .child(header.key("album-header"))
        .child(el().key("album-divider").w_full().h(1.0).fill(p.bevel_dark))
        .child(list.key("album-list").grow(1.0).min_h(0.0))
}

fn track_row(s: &State, track: &Track, p: &Pal) -> El {
    let playing = s.current.as_ref().is_some_and(|c| c.id == track.id);
    let id = track.id.clone();
    row()
        .key(format!("track-{}", track.id))
        .h(34.0)
        .px(18.0)
        .gap(12.0)
        .center_y()
        .fill(if playing { p.raised } else { p.bg })
        .hover(p.raised.alpha(0.5))
        .press(p.green_dim.alpha(0.2))
        .on_press(move |s: &mut State| app::play_track_id(s, &id))
        .child(
            text(format!("{:02}", track.index))
                .font(mono(10.5, 500.0))
                .color(if playing { p.green } else { p.faint })
                .w(24.0),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(track.name.clone())
                        .font(ui(12.0, if playing { 600.0 } else { 400.0 }))
                        .color(if playing { p.green_bright } else { p.text })
                        .truncate(),
                )
                .child(
                    text(track.artist.clone())
                        .font(ui(10.0, 400.0))
                        .color(p.dim)
                        .truncate(),
                ),
        )
        .child(
            text(clock(track.duration()))
                .font(mono(10.5, 500.0))
                .color(p.dim)
                .w(46.0),
        )
}

// ---------------------------------------------------------------- transport

fn player_bar(s: &State, p: &Pal) -> El {
    let playing = s.player.as_ref().map(|pl| pl.is_playing()).unwrap_or(false);
    let duration = app::playback_duration(s);

    let track = app::now_playing(s);
    let title = track
        .map(|t| t.name.clone())
        .unwrap_or_else(|| "NOTHING PLAYING".to_string());
    let subtitle = match track {
        Some(track) => {
            let album = s
                .albums
                .iter()
                .find(|a| a.id == track.album_id)
                .map(|a| a.name.clone())
                .unwrap_or_default();
            if album.is_empty() {
                track.artist.clone()
            } else {
                format!("{} · {}", track.artist, album)
            }
        }
        None => "Pick a track, an album, or PLAY RANDOM".to_string(),
    };
    let status = match &s.player {
        None => "STOPPED",
        Some(pl) if pl.is_playing() => "PLAYING",
        Some(_) => "PAUSED",
    };

    let art = track
        .filter(|t| s.albums.iter().any(|a| a.id == t.album_id && a.has_art))
        .and_then(|t| app::album_art(s, &t.album_id))
        .map(|image| el().size(44.0, 44.0).radius(2.0).pixels(image.pixels()))
        .unwrap_or_else(|| {
            el().size(44.0, 44.0)
                .radius(2.0)
                .fill(p.sunken)
                .border(1.0, p.bevel_dark)
                .center()
                .child(text("♪").font(ui(16.0, 400.0)).color(p.faint))
        });

    row()
        .w_full()
        .h(84.0)
        .px(16.0)
        .py(10.0)
        .gap(18.0)
        .center_y()
        .fill(hex("#222320"))
        .border(1.0, p.bevel_dark)
        .child(
            row().w(300.0).gap(10.0).center_y().child(art).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(title)
                            .font(ui(12.5, 600.0))
                            .color(if playing { p.green_bright } else { p.text })
                            .truncate(),
                    )
                    .child(text(subtitle).font(ui(10.0, 400.0)).color(p.dim).truncate())
                    .child(
                        text(status)
                            .font(mono(8.5, 600.0).tracking(1.0))
                            .color(if playing { p.green } else { p.faint }),
                    ),
            ),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(5.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(s.position_text.get().to_string())
                                .font(mono(10.0, 500.0))
                                .color(p.green)
                                .w(40.0)
                                .live_text(&s.position_text),
                        )
                        .child(progress_bar(s, playing, p))
                        .child(
                            text(winamp_clock(duration))
                                .font(mono(10.0, 400.0))
                                .color(p.dim)
                                .w(40.0),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text("SPACE PLAY/PAUSE")
                                .font(mono(8.0, 400.0).tracking(0.5))
                                .color(p.faint),
                        )
                        .child(
                            text("←/→ SEEK · N/P TRACK")
                                .font(mono(8.0, 400.0).tracking(0.5))
                                .color(p.faint),
                        ),
                ),
        )
        .child(transport(p, playing))
        .child(volume(s, p))
}

fn transport(p: &Pal, playing: bool) -> El {
    row()
        .gap(6.0)
        .center_y()
        .child(control("PREV", p).on_press(|s: &mut State| app::prev_track(s)))
        .child(
            el().key("playpause")
                .h(34.0)
                .px(18.0)
                .radius(3.0)
                .fill(p.raised)
                .border(1.0, p.bevel_mid)
                .center()
                .hover(p.green_dim.alpha(0.25))
                .on_press(|s: &mut State| app::toggle(s))
                .child(
                    text(if playing { "PAUSE" } else { "PLAY" })
                        .font(ui(10.0, 800.0).tracking(1.0))
                        .color(p.green),
                ),
        )
        .child(control("NEXT", p).on_press(|s: &mut State| app::next_track(s)))
}

fn control(label: &str, p: &Pal) -> El {
    el().h(34.0)
        .px(12.0)
        .radius(3.0)
        .fill(p.raised)
        .border(1.0, p.bevel_mid)
        .center()
        .hover(p.green_dim.alpha(0.2))
        .child(text(label).font(ui(9.0, 700.0).tracking(0.8)).color(p.text))
}

fn volume(s: &State, p: &Pal) -> El {
    let current = s.volume;
    let percent = (s.volume * 100.0).round() as i32;
    col()
        .w(132.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("VOLUME")
                        .font(mono(8.5, 600.0).tracking(1.0))
                        .color(p.faint),
                )
                .child(
                    text(format!("{percent}%"))
                        .font(mono(9.0, 500.0))
                        .color(p.dim),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    vol_step("−", p)
                        .on_press(move |s: &mut State| app::set_volume(s, current - 0.1)),
                )
                .child(
                    row()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(6.0)
                        .radius(3.0)
                        .fill(p.sunken)
                        .border(1.0, p.bevel_dark)
                        .child(
                            el().grow(current.max(0.0001))
                                .h_full()
                                .radius(2.0)
                                .fill(p.green),
                        )
                        .child(el().grow((1.0 - current).max(0.0001)).h_full()),
                )
                .child(
                    vol_step("+", p)
                        .on_press(move |s: &mut State| app::set_volume(s, current + 0.1)),
                ),
        )
}

fn vol_step(label: &str, p: &Pal) -> El {
    el().size(22.0, 22.0)
        .radius(3.0)
        .fill(p.raised)
        .border(1.0, p.bevel_mid)
        .center()
        .hover(p.green_dim.alpha(0.2))
        .child(text(label).font(ui(11.0, 700.0)).color(p.text))
}

/// Slim read-only progress bar; seeking is done with ←/→. The fill is bound to the live
/// progress value so playback updates it without rebuilding the view.
fn progress_bar(s: &State, playing: bool, p: &Pal) -> El {
    row()
        .grow(1.0)
        .min_w(0.0)
        .h(6.0)
        .radius(3.0)
        .fill(p.sunken)
        .border(1.0, p.bevel_dark)
        .child(
            el().w_full()
                .h_full()
                .radius(2.0)
                .origin(0.0, 0.5)
                .fill(if playing { p.green } else { p.green_dim })
                .live_w_frac(&s.progress),
        )
}

// ---------------------------------------------------------------- formatting

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

/// Format seconds as MM:SS for Winamp-style display
pub(crate) fn winamp_clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    if total >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total % 3600) / 60,
            total % 60
        )
    } else {
        format!("{}:{:02}", total / 60, total % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_formats_short_durations() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(-3.0), "0:00");
    }

    #[test]
    fn winamp_clock_adds_hours_only_when_needed() {
        assert_eq!(winamp_clock(65.9), "1:05");
        assert_eq!(winamp_clock(3600.0), "1:00:00");
        assert_eq!(winamp_clock(3725.0), "1:02:05");
    }
}
