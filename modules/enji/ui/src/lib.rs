//! The interface of Enji's core: the player bar and the small player, the
//! playing song with its lyrics following the music, the lists of songs
//! and playlists, the account's pages, the local music, the history and
//! the settings. The shell places them; the modules use them for their
//! own pages.

use bern::prelude::*;
use enji_protocol::enji::{
    self, DesktopLyricValue, Detail, Login, LowPowerMode, LyricAlign, LyricLine, LyricSize, Panel,
    PlayMode, Quality, SongOrder, Source, TopRange,
};

/// What a phone's own tab shows: its overview, or one of the lists it
/// leads to.
#[bern::value]
pub enum Shelf {
    #[label(tr! { "zh-Hans" => "我的", "en" => "Mine" })]
    Mine,
    #[label(tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" })]
    Local,
    #[label(tr! { "zh-Hans" => "播放记录", "en" => "History" })]
    History,
}

#[bern::value]
pub enum SettingsRoute {
    Playback,
    Lyrics,
    DesktopLyrics,
    LocalMusic,
    Appearance,
    Fonts,
    MiniWindow,
    Features,
    Plugins,
    WebUi,
}

#[bern::session]
pub struct MiniDraft {
    /// Active queue index to scroll into view when the Mini playlist drawer opens.
    pub queue_pos: i64,
}

#[bern::session]
pub struct MainDraft {
    /// The playing song is shown over everything.
    pub now: bool,
    /// Close a queue popover when one of its songs opens a modal chooser.
    /// The window bar and the full player may both be mounted, so their
    /// presentation bindings must not be shared.
    pub bar_queue_open: bool,
    pub now_queue_open: bool,
    pub renewal_retry: bool,
    /// The lyric size and alignment popover in the full-screen player.
    pub lyric_display_open: bool,
    /// The lyric line the lyrics stand at.
    pub line: i64,
    /// The lyrics are being scrolled by hand.
    pub browsing: bool,
    /// On a phone, what its own tab shows.
    pub shelf: Shelf,
    /// Navigation stack for Settings subpages.
    pub settings_path: Vec<SettingsRoute>,
    /// A folder chosen to add to the local library.
    pub folder: MediaSource,
    /// A plugin package chosen to install.
    pub plugin_file: MediaSource,
    /// A custom font file chosen to import.
    pub font_file: MediaSource,
    /// A new playlist's name.
    pub new_name: String,
    /// Other words to find the NetEase song a local song is.
    pub match_words: String,
    /// An invitation pasted to listen together.
    pub together_link: String,
    /// Port edited for the embedded WebUI.
    pub web_ui_port: String,
}

// MARK: - Sidebar

#[component]
pub fn account(app: enji::Client) -> impl View {
    ui! {
        if app.login == Login::In {
            Row(gap: if window.rail { 4 } else { 10 }, align: center) {
                Image(source: app.avatar, width: 30, height: 30, fit: cover, corner: 15)
                if !window.rail {
                    Text(content: app.nickname, style: headline, lines: 1)
                    Spacer
                }
                IconButton(id: sign_out, icon: "rectangle.portrait.and.arrow.right", prominence: plain, label: tr! { "zh-Hans" => "退出登录", "en" => "Sign Out" }) => app.sign_out()
            }
        } else if window.rail {
            IconButton(id: sign_in_rail, icon: "person.crop.circle", prominence: prominent, height: 48, font_size: 20, label: tr! { "zh-Hans" => "登录网易云音乐", "en" => "Sign In" }) => app.sign_in()
        } else {
            Button(id: sign_in, label: tr! { "zh-Hans" => "登录网易云音乐", "en" => "Sign In" }, icon: "person.crop.circle", prominence: prominent, width: fill) => app.sign_in()
        }
    }
}

/// Signing in with the NetEase app: the code on a white card, who scanned
/// it once someone has, and a fresh code once it has run out.
#[component]
pub fn sign_in(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_sign_in(app: app)
        } else {
            Modal(width: if window.tv { 720 } else if window.short { 640 } else { 380 }) {
                Stack(align: top_trailing) {
                    // On a phone on its side, the code beside the words.
                    if window.short && !window.tv {
                        Row(gap: 28, padding_x: 28, padding_y: 24, align: center) {
                            sign_in_picture(app: app)
                            Column(gap: 16, align: leading) {
                                Image(source: "assets/mark.png", width: 36, height: 36, label: tr! { "zh-Hans" => "Enji Music", "en" => "Enji Music" })
                                Text(content: tr! { "zh-Hans" => "登录网易云音乐", "en" => "Sign In to NetEase Cloud Music" }, style: title3, bold: true)
                                sign_in_steps(app: app)
                            }
                        }
                    } else {
                        Row(padding_x: if window.compact { 20 } else { 32 }, padding_y: 32) {
                            Spacer
                            Column(gap: 20, align: center) {
                                Image(source: "assets/mark.png", width: 44, height: 44, label: tr! { "zh-Hans" => "Enji Music", "en" => "Enji Music" })
                                Text(content: tr! { "zh-Hans" => "登录网易云音乐", "en" => "Sign In to NetEase Cloud Music" }, style: title2, bold: true)
                                sign_in_code(app: app)
                            }
                            Spacer
                        }
                    }
                    Column(padding: 14) {
                        IconButton(id: close_sign_in, icon: "xmark", prominence: plain, label: tr! { "zh-Hans" => "关闭", "en" => "Close" }) => app.cancel_sign_in()
                    }
                    Shortcut(key: "escape") => app.cancel_sign_in()
                }
            }
        }
    }
}

#[component]
pub fn watch_sign_in(app: enji::Client) -> impl View {
    ui! {
        Modal(width: 220) {
            ScrollView {
                Column(gap: 8, variant: watch_modal, align: center) {
                    Text(content: tr! { "zh-Hans" => "扫码登录", "en" => "Sign In" }, style: headline, bold: true)
                    sign_in_picture(app: app)
                    sign_in_steps(app: app)
                    Button(id: close_sign_in, label: tr! { "zh-Hans" => "关闭", "en" => "Close" }, shape: capsule, height: 44, width: fill) => app.cancel_sign_in()
                }
            }
            Shortcut(key: "escape") => app.cancel_sign_in()
        }
    }
}

/// The QR code to scan with the NetEase app, and the steps to it: on a
/// phone, which cannot scan what it shows, saved to its photos for the app
/// to scan from the album.
#[component]
pub fn sign_in_code(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 20, align: center) {
            sign_in_picture(app: app)
            sign_in_steps(app: app)
        }
    }
}

/// The code, or who scanned it, on its white card.
#[component]
pub fn sign_in_picture(app: enji::Client) -> impl View {
    ui! {
        Stack(variant: qr, appearance: light) {
            Column(padding: if window.watch { 8 } else { 16 }) {
                match app.login {
                    Login::Waiting => {
                        Image(source: app.qr, width: if window.watch { 132 } else { 200 }, height: if window.watch { 132 } else { 200 }, label: tr! { "zh-Hans" => "登录二维码", "en" => "Sign-in code" }, appear: fade)
                    }
                    Login::Scanned => {
                        Column(gap: if window.watch { 6 } else { 10 }, width: if window.watch { 132 } else { 200 }, height: if window.watch { 132 } else { 200 }, align: center, appear: pop) {
                            Spacer
                            Image(source: app.scanner_avatar, width: if window.watch { 48 } else { 76 }, height: if window.watch { 48 } else { 76 }, fit: cover, corner: if window.watch { 24 } else { 38 })
                            if window.watch {
                                Text(content: app.scanner, style: caption, lines: 1)
                            } else {
                                Text(content: app.scanner, style: headline, lines: 1)
                            }
                            Text(content: tr! { "zh-Hans" => "在手机上确认登录", "en" => "Confirm on your phone" }, style: caption, emphasis: secondary)
                            Spacer
                        }
                    }
                    Login::Expired => {
                        Stack {
                            Image(source: app.qr, width: if window.watch { 132 } else { 200 }, height: if window.watch { 132 } else { 200 }, blur: 10)
                            Column(gap: 8, align: center) {
                                if window.watch {
                                    Text(content: tr! { "zh-Hans" => "二维码已失效", "en" => "The code has expired" }, style: caption)
                                } else {
                                    Text(content: tr! { "zh-Hans" => "二维码已失效", "en" => "The code has expired" }, style: headline)
                                }
                                Button(id: refresh_code, label: tr! { "zh-Hans" => "刷新", "en" => "Refresh" }, icon: "arrow.clockwise", prominence: prominent) => app.sign_in()
                            }
                        }
                    }
                    _ => {
                        Column(width: if window.watch { 132 } else { 200 }, height: if window.watch { 132 } else { 200 }, align: center) {
                            Spacer
                            Progress(label: tr! { "zh-Hans" => "正在获取二维码", "en" => "Getting the code" })
                            Spacer
                        }
                    }
                }
            }
        }
    }
}

/// How to scan the code.
#[component]
pub fn sign_in_steps(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 0) {
            if app.saves_code && !window.watch {
                Column(gap: 10, align: center) {
                    if app.code_saved {
                        Button(id: code_saved, label: tr! { "zh-Hans" => "已存到相册", "en" => "Saved to Photos" }, icon: "checkmark.circle", shape: capsule, height: 40, enabled: false) => app.save_sign_in_code()
                    } else {
                        Button(id: save_code, label: tr! { "zh-Hans" => "存到相册", "en" => "Save to Photos" }, icon: "arrow.down.circle", prominence: prominent, shape: capsule, height: 40, enabled: app.login == Login::Waiting) => app.save_sign_in_code()
                    }
                    if app.save_error != "" {
                        Text(content: app.save_error, style: footnote, color: status.error, lines: 2)
                    }
                    Text(content: tr! { "zh-Hans" => "在网易云音乐 App 里扫一扫，从相册选这张图", "en" => "In the NetEase Cloud Music app, tap Scan and pick this picture from your photos" }, style: footnote, emphasis: secondary, lines: 2)
                }
            } else if window.watch {
                Text(content: tr! { "zh-Hans" => "用手机网易云扫码", "en" => "Scan on your phone" }, style: caption, emphasis: secondary)
            } else {
                // Across the sheet, so the way to close it stays in its corner.
                Row(gap: 18, align: center) {
                    Spacer
                    Label(title: tr! { "zh-Hans" => "打开 App", "en" => "Open the app" }, icon: "iphone", style: caption)
                    Label(title: tr! { "zh-Hans" => "扫一扫", "en" => "Scan" }, icon: "qrcode.viewfinder", style: caption)
                    Label(title: tr! { "zh-Hans" => "确认登录", "en" => "Confirm" }, icon: "checkmark.circle", style: caption)
                    Spacer
                }
            }
        }
    }
}

/// The account's playlists, with a way to make another.
#[component]
pub fn library_page(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "library") {
            Column(gap: 20, padding: if window.compact { 18 } else { 32 }) {
                Row(gap: 12, align: center) {
                    Text(content: tr! { "zh-Hans" => "我的歌单", "en" => "My Playlists" }, style: large_title)
                    Spacer
                    if app.login == Login::In {
                        Button(id: new_playlist, label: tr! { "zh-Hans" => "新建歌单", "en" => "New Playlist" }, icon: "plus", shape: capsule, height: 32) => app.begin_naming()
                    }
                }
                if app.login == Login::In {
                    // The songs it likes first, then the lists it made, then
                    // those it saved.
                    if let Some(liked) = app.liked_list {
                        liked_card(app: app, list: liked)
                    }
                    if app.has_created {
                    Column(gap: 14, align: leading) {
                        Text(content: tr! { "zh-Hans" => "创建的歌单", "en" => "Your Playlists" }, style: title3, bold: true)
                        Grid(min_width: 160, gap: 22, cell_ratio: 1, cell_extra: if window.tv { 124 } else { 58 }) {
                            ForEach(items: app.created, key: id, stagger: 0.03) |list| {
                                playlist_card(app: app, list: list)
                            }
                        }
                    }
                    }
                    if app.has_collected {
                    Column(gap: 14, align: leading) {
                        Text(content: tr! { "zh-Hans" => "收藏的歌单", "en" => "Saved Playlists" }, style: title3, bold: true)
                        Grid(min_width: 160, gap: 22, cell_ratio: 1, cell_extra: if window.tv { 124 } else { 58 }) {
                            ForEach(items: app.collected, key: id, stagger: 0.03) |list| {
                                playlist_card(app: app, list: list)
                            }
                        }
                    }
                    }
                } else {
                    sign_in_card(app: app)
                }
            }
        }
    }
}

/// A phone's own tab: the local music and the history at the top, the
/// account's playlists under them; each list opens in its place.
#[component]
pub fn mine_page(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        match draft.shelf {
            Shelf::Local => {
                Stack(align: top_leading) {
                    local_page(app: app)
                    if !window.watch {
                        shelf_back()
                    }
                }
                Shortcut(key: "escape", enabled: !app.detail_overlay) => draft.shelf.set(Shelf::Mine)
            }
            Shelf::History => {
                Stack(align: top_leading) {
                    history_page(app: app)
                    if !window.watch {
                        shelf_back()
                    }
                }
                Shortcut(key: "escape", enabled: !app.detail_overlay) => draft.shelf.set(Shelf::Mine)
            }
            Shelf::Mine => {
                if window.watch {
                    watch_mine_page(app: app)
                } else {
                    ScrollView(restore_key: "mine") {
                        Column(gap: 22, padding: 18) {
                            Text(content: tr! { "zh-Hans" => "我的", "en" => "Mine" }, style: large_title)
                            Stack(variant: card) {
                                Column(gap: 0) {
                                    Button(id: open_local, label: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" }, variant: row) {
                                        Row(gap: 12, padding_x: 16, padding_y: 13, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: tint) {
                                                    Label(title: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" }, icon: "music.note", display: icon, font_size: 16)
                                                }
                                            }
                                            Text(content: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" })
                                            Spacer
                                            Text(content: tr! { "zh-Hans" => "{count} 首", "en" => "{count} songs"; count: app.local_count }, emphasis: secondary)
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "打开", "en" => "Open" }, icon: "chevron.right", display: icon, font_size: 13)
                                            }
                                        }
                                    } => draft.shelf.set(Shelf::Local)
                                    Column(padding_x: 16) { Divider }
                                    Button(id: open_history, label: tr! { "zh-Hans" => "播放记录", "en" => "History" }, variant: row) {
                                        Row(gap: 12, padding_x: 16, padding_y: 13, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: tint) {
                                                    Label(title: tr! { "zh-Hans" => "播放记录", "en" => "History" }, icon: "clock.arrow.circlepath", display: icon, font_size: 16)
                                                }
                                            }
                                            Text(content: tr! { "zh-Hans" => "播放记录", "en" => "History" })
                                            Spacer
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "打开", "en" => "Open" }, icon: "chevron.right", display: icon, font_size: 13)
                                            }
                                        }
                                    } => draft.shelf.set(Shelf::History)
                                }
                            }
                            if app.netease {
                                if app.login == Login::In {
                                    Row(gap: 12, align: center) {
                                        Text(content: tr! { "zh-Hans" => "我的歌单", "en" => "My Playlists" }, style: title2, bold: true)
                                        Spacer
                                        IconButton(id: new_playlist_phone, icon: "plus", font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "新建歌单", "en" => "New Playlist" }) => app.begin_naming()
                                    }
                                }
                                if app.login == Login::In {
                                    if let Some(liked) = app.liked_list {
                                        liked_card(app: app, list: liked)
                                    }
                                    if app.has_created {
                                    Column(gap: 14, align: leading) {
                            Text(content: tr! { "zh-Hans" => "创建的歌单", "en" => "Your Playlists" }, style: title3, bold: true)
                            Grid(min_width: 150, gap: 18, cell_ratio: 1, cell_extra: if window.tv { 124 } else { 58 }) {
                                ForEach(items: app.created, key: id, stagger: 0.03) |list| {
                                    playlist_card(app: app, list: list)
                                }
                            }
                        }
                                    }
                                    if app.has_collected {
                                    Column(gap: 14, align: leading) {
                            Text(content: tr! { "zh-Hans" => "收藏的歌单", "en" => "Saved Playlists" }, style: title3, bold: true)
                            Grid(min_width: 150, gap: 18, cell_ratio: 1, cell_extra: if window.tv { 124 } else { 58 }) {
                                ForEach(items: app.collected, key: id, stagger: 0.03) |list| {
                                    playlist_card(app: app, list: list)
                                }
                            }
                        }
                                    }
                                } else {
                                    sign_in_card(app: app)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn watch_mine_page(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "watch_mine") {
            Column(gap: 8, variant: watch_page) {
                if app.login == Login::In {
                    if let Some(liked) = app.liked_list {
                        watch_playlist_row(app: app, list: liked)
                    }
                }
                Button(id: watch_cached, label: tr! { "zh-Hans" => "已缓存", "en" => "Cached" }, variant: watch_album, width: fill) {
                    Row(gap: 9, variant: watch_row, align: center) {
                        Stack(variant: watch_cached_icon, width: 42, height: 42, align: center) {
                            Label(title: tr! { "zh-Hans" => "离线播放", "en" => "Offline" }, icon: "arrow.down.circle.fill", display: icon, font_size: 23)
                        }
                        Column(gap: 2, align: leading) {
                            Text(content: tr! { "zh-Hans" => "已缓存", "en" => "Cached" }, font_size: 16, bold: true, lines: 1)
                            Text(content: tr! { "zh-Hans" => "本机离线播放", "en" => "On this watch" }, font_size: 12, emphasis: secondary, lines: 1)
                        }
                        Spacer
                    }
                } => app.open_cached()
                if app.login == Login::In {
                    if app.has_created {
                        Column(padding_x: 4, padding_y: 2) {
                            Text(content: tr! { "zh-Hans" => "创建的歌单", "en" => "Your Playlists" }, style: caption, emphasis: secondary)
                        }
                        ForEach(items: app.created, key: id) |list| {
                            watch_playlist_row(app: app, list: list)
                        }
                    }
                    Column(padding_y: 6) {
                        Button(id: watch_refresh_playlists, label: tr! { "zh-Hans" => "刷新歌单", "en" => "Refresh" }, icon: "arrow.clockwise", shape: capsule, height: 44, width: fill) => app.refresh()
                    }
                } else {
                    Column(gap: 10, padding_y: 10, align: center) {
                        Text(content: tr! { "zh-Hans" => "登录后即可播放你的歌单", "en" => "Sign in to play your playlists" }, style: caption, emphasis: secondary)
                        Button(id: watch_retry_connection, label: tr! { "zh-Hans" => "重新连接", "en" => "Reconnect" }, icon: "arrow.clockwise", shape: capsule, height: 44, width: fill) => app.refresh()
                        Button(id: card_sign_in, label: tr! { "zh-Hans" => "扫码登录", "en" => "Sign In" }, icon: "qrcode", prominence: prominent, shape: capsule, height: 48, width: fill) => app.sign_in()
                    }
                }
            }
        }
    }
}

/// A record sliding out of its sleeve, for a library with no music yet.
#[component]
pub fn sleeve_art() -> impl View {
    ui! {
        Stack(align: center) {
            // The record black in a dark window too, as records are.
            Stack(appearance: light) {
                Canvas(width: 220, height: 160, label: tr! { "zh-Hans" => "唱片", "en" => "Record" }) {
                    Shape(kind: ellipse, x: 92, y: 26, width: 108, height: 108, fill: text.primary, opacity: 0.92)
                    Shape(kind: ellipse, x: 103, y: 37, width: 86, height: 86, stroke: surface.canvas, stroke_width: 1, opacity: 0.16)
                    Shape(kind: ellipse, x: 114, y: 48, width: 64, height: 64, stroke: surface.canvas, stroke_width: 1, opacity: 0.12)
                    Shape(kind: ellipse, x: 130, y: 64, width: 32, height: 32, fill: accent)
                    Shape(kind: ellipse, x: 143, y: 77, width: 6, height: 6, fill: surface.canvas)
                }
            }
            // The sleeve in the accent, lit from the top, its title in white.
            Canvas(width: 220, height: 160) {
                Shape(kind: rounded, x: 28, y: 22, width: 116, height: 116, corner: 16, fill: accent)
                Shape(kind: rounded, x: 28, y: 22, width: 116, height: 116, corner: 16, fill: on_accent, opacity: 0.18, fade: down)
                Shape(kind: capsule, x: 44, y: 104, width: 54, height: 7, fill: on_accent, opacity: 0.8)
                Shape(kind: capsule, x: 44, y: 117, width: 34, height: 7, fill: on_accent, opacity: 0.5)
            }
        }
    }
}

/// A turntable at rest, its arm off the record, for a history with nothing
/// in it.
#[component]
pub fn turntable_art() -> impl View {
    ui! {
        Stack(align: center) {
            Canvas(width: 220, height: 160, label: tr! { "zh-Hans" => "唱机", "en" => "Turntable" }) {
                Shape(kind: rounded, x: 26, y: 16, width: 168, height: 128, corner: 20, fill: surface.raised)
                Shape(kind: rounded, x: 26, y: 16, width: 168, height: 128, corner: 20, stroke: control.border, stroke_width: 1)
                Shape(kind: ellipse, x: 162, y: 28, width: 18, height: 18, fill: fill.strong)
                Shape(kind: capsule, x: 168, y: 38, width: 6, height: 72, fill: text.secondary, opacity: 0.55)
                Shape(kind: rounded, x: 163, y: 104, width: 16, height: 20, corner: 4, fill: text.secondary, opacity: 0.7)
            }
            Stack(appearance: light) {
                Canvas(width: 220, height: 160) {
                    Shape(kind: ellipse, x: 40, y: 26, width: 108, height: 108, fill: text.primary, opacity: 0.92)
                    Shape(kind: ellipse, x: 51, y: 37, width: 86, height: 86, stroke: surface.canvas, stroke_width: 1, opacity: 0.16)
                    Shape(kind: ellipse, x: 62, y: 48, width: 64, height: 64, stroke: surface.canvas, stroke_width: 1, opacity: 0.12)
                    Shape(kind: ellipse, x: 78, y: 64, width: 32, height: 32, fill: accent)
                    Shape(kind: ellipse, x: 91, y: 77, width: 6, height: 6, fill: surface.canvas)
                }
            }
        }
    }
}

/// Covers fanned behind one another, the front one with a heart: what the
/// account brings.
#[component]
pub fn covers_art() -> impl View {
    ui! {
        Stack(align: center) {
            Canvas(width: 240, height: 150, label: tr! { "zh-Hans" => "歌单", "en" => "Playlists" }) {
                Shape(kind: rounded, x: 106, y: 6, width: 100, height: 100, corner: 16, fill: accent, opacity: 0.16)
                Shape(kind: rounded, x: 87, y: 13, width: 106, height: 106, corner: 17, fill: accent, opacity: 0.32)
                Shape(kind: rounded, x: 65, y: 20, width: 110, height: 110, corner: 18, fill: accent)
            }
            Stack(appearance: dark) {
                Label(title: tr! { "zh-Hans" => "喜欢的音乐", "en" => "Liked Songs" }, icon: "heart.fill", display: icon, font_size: 40)
            }
        }
    }
}

/// Signing in, offered where the account's playlists would be: what it
/// brings, and the way in.
#[component]
pub fn sign_in_card(app: enji::Client) -> impl View {
    ui! {
        Stack(variant: card) {
            Row(padding_x: 24, padding_y: 32) {
                Spacer
                Column(gap: 22, align: center) {
                    covers_art()
                    Text(content: tr! { "zh-Hans" => "登录网易云音乐", "en" => "Sign In to NetEase Cloud Music" }, style: title2, bold: true)
                    Flow(gap: 8, align: center) {
                        Stack(variant: tag) {
                            Row(gap: 6, padding_x: 12, padding_y: 7, align: center) {
                                Stack(variant: tint) {
                                    Label(title: tr! { "zh-Hans" => "我喜欢的音乐", "en" => "Liked Songs" }, icon: "heart.fill", display: icon, font_size: 13)
                                }
                                Text(content: tr! { "zh-Hans" => "我喜欢的音乐", "en" => "Liked Songs" }, style: subheadline)
                            }
                        }
                        Stack(variant: tag) {
                            Row(gap: 6, padding_x: 12, padding_y: 7, align: center) {
                                Stack(variant: tint) {
                                    Label(title: tr! { "zh-Hans" => "创建的歌单", "en" => "Your Playlists" }, icon: "music.note.list", display: icon, font_size: 13)
                                }
                                Text(content: tr! { "zh-Hans" => "创建的歌单", "en" => "Your Playlists" }, style: subheadline)
                            }
                        }
                        Stack(variant: tag) {
                            Row(gap: 6, padding_x: 12, padding_y: 7, align: center) {
                                Stack(variant: tint) {
                                    Label(title: tr! { "zh-Hans" => "收藏的歌单", "en" => "Saved Playlists" }, icon: "star.fill", display: icon, font_size: 13)
                                }
                                Text(content: tr! { "zh-Hans" => "收藏的歌单", "en" => "Saved Playlists" }, style: subheadline)
                            }
                        }
                    }
                    Button(id: card_sign_in, label: tr! { "zh-Hans" => "登录", "en" => "Sign In" }, icon: "person.crop.circle", prominence: prominent, shape: capsule, height: 40) => app.sign_in()
                }
                Spacer
            }
        }
    }
}

/// The songs the account likes, wide above its other playlists.
#[component]
pub fn liked_card(app: enji::Client, list: enji::Playlist) -> impl View {
    ui! {
        Stack(variant: card) {
            Row(gap: 8, padding_x: 8, padding_y: 8, align: center) {
                Button(id: open_liked, label: list.name, variant: row) {
                    Row(gap: 18, padding_x: 8, padding_y: 8, align: center) {
                        Image(source: list.cover, width: 88, height: 88, fit: cover, corner: 12, glow: 1, glow_opacity: 0.3)
                        Column(gap: 6, align: leading) {
                            Row(gap: 8, align: center) {
                                Stack(variant: tint) {
                                    Label(title: list.name, icon: "heart.fill", display: icon, font_size: 18)
                                }
                                Text(content: tr! { "zh-Hans" => "我喜欢的音乐", "en" => "Liked Songs" }, style: title2, bold: true)
                            }
                            Text(content: list.detail, style: subheadline, emphasis: secondary)
                        }
                        Spacer
                    }
                } => app.show_playlist(list)
                IconButton(id: play_liked, icon: "play.fill", prominence: prominent, height: 48, font_size: 20, label: tr! { "zh-Hans" => "播放", "en" => "Play" }) => app.play_playlist(list.id)
                Column(width: 8) { Spacer }
            }
        }
    }
}

/// On a phone, the way back from a list of its own tab, over the list so
/// that it stays however far the list went.
#[component]
pub fn shelf_back(#[session] draft: MainDraft) -> impl View {
    ui! {
        Column(padding_x: 16, padding_y: 12) {
            IconButton(id: shelf_back, icon: "chevron.left", height: 44, font_size: 19, variant: round, label: tr! { "zh-Hans" => "返回", "en" => "Back" }) => draft.shelf.set(Shelf::Mine)
        }
    }
}

/// On a phone, the room for that way back above a list.
#[component]
pub fn shelf_room(#[session] draft: MainDraft) -> impl View {
    ui! {
        if window.watch {
            IconButton(id: watch_shelf_back, icon: "chevron.left", height: 32, font_size: 15, label: tr! { "zh-Hans" => "返回", "en" => "Back" }) => draft.shelf.set(Shelf::Mine)
        } else if window.compact || window.short && !window.tv {
            Column(height: 52) {
                Spacer
            }
        }
    }
}

/// The music in the local folders: how much there is, a way to play it
/// all and to add a folder, then its songs, the newest first.
#[component]
pub fn local_page(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        if window.watch {
            watch_local_page(app: app)
        } else {
            ScrollView(restore_key: "local") {
                Column(gap: 0, padding_x: if window.compact { 8 } else { 24 }, padding_y: if window.compact { 4 } else { 20 }) {
                    shelf_room()
                    Row(gap: 12, padding_x: 8, padding_y: 12, align: center) {
                        Column(gap: 6, align: leading) {
                            Text(content: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" }, style: large_title)
                            if app.has_local && app.local_hours > 0 {
                                Text(content: tr! { "zh-Hans" => "{count} 首 · {hours} 小时 {minutes} 分钟", "en" => "{count} songs · {hours} h {minutes} min"; count: app.local_count, hours: app.local_hours, minutes: app.local_minutes }, style: subheadline, emphasis: secondary)
                            } else if app.has_local {
                                Text(content: tr! { "zh-Hans" => "{count} 首 · {minutes} 分钟", "en" => "{count} songs · {minutes} min"; count: app.local_count, minutes: app.local_minutes }, style: subheadline, emphasis: secondary)
                            }
                        }
                        Spacer
                        if app.scanning && app.scan_total > 0 {
                            Progress(label: tr! { "zh-Hans" => "正在读取 {done}/{total}", "en" => "Reading {done} of {total}"; done: app.scan_done, total: app.scan_total })
                        } else if app.scanning {
                            Progress(label: tr! { "zh-Hans" => "正在读取文件夹", "en" => "Reading the folders" })
                        } else if app.auto_matching {
                            Progress(label: tr! { "zh-Hans" => "正在匹配网易云 {done}/{total}", "en" => "Matching on NetEase {done}/{total}"; done: app.match_done, total: app.match_total })
                        }
                    }
                    // What is downloading, each with how far along it is.
                    if app.has_downloads {
                        Column(gap: 6, padding_x: 8, padding_y: 8) {
                            Text(content: tr! { "zh-Hans" => "正在下载", "en" => "Downloading" }, style: footnote, bold: true, emphasis: secondary)
                            ForEach(items: app.downloads, key: id) |download| {
                                Row(gap: 12, padding_y: 4, align: center) {
                                    Column(gap: 2, align: leading) {
                                        Text(content: download.name, lines: 1)
                                        Text(content: download.artists, style: caption, emphasis: secondary, lines: 1)
                                    }
                                    Spacer
                                    Column(width: if window.compact { 96 } else { 200 }) {
                                        Progress(value: download.progress, total: 1, label: tr! { "zh-Hans" => "下载进度", "en" => "Download Progress" })
                                    }
                                }
                            }
                        }
                    }
                    if app.has_local {
                        Column(padding_x: 8, padding_y: 8) {
                            Flow(gap: 10) {
                                Button(id: play_local, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 36) => app.play(Source::Local, 0)
                                if app.phone_folder == "" && !window.tv {
                                    Button(id: add_folder, label: tr! { "zh-Hans" => "添加文件夹", "en" => "Add Folder" }, icon: "plus", shape: capsule, height: 36, pick: draft.folder, files: "folder") => app.add_folder(draft.folder)
                                    if app.desktop || app.android {
                                        Button(id: auto_scan_local, label: tr! { "zh-Hans" => "扫描本机音乐", "en" => "Scan Device Music" }, icon: "magnifyingglass", shape: capsule, height: 36) => app.auto_scan_local()
                                    }
                                }
                                Picker(id: local_order, label: tr! { "zh-Hans" => "排序", "en" => "Sort By" }, label_hidden: true, selected: app.order, style: menu, shape: capsule, height: 36) => app.set_order(app.order)
                                reverse_order_button(app: app)
                                IconButton(id: rescan, icon: "arrow.clockwise", font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "重新扫描", "en" => "Scan Again" }) => app.rescan()
                            }
                        }
                        song_header(app: app)
                        Column(gap: 2) {
                            ForEach(items: app.local, key: id) |song| {
                                song_row(app: app, song: song, source: Source::Local, full: true, removable: false)
                            }
                        }
                    } else if !app.scanning {
                        Row {
                            Spacer
                            Column(gap: 20, padding_y: 64, align: center, appear: rise) {
                                sleeve_art()
                                Text(content: tr! { "zh-Hans" => "添加你的音乐", "en" => "Bring In Your Music" }, style: title2, bold: true)
                                if app.phone_folder != "" {
                                    Text(content: tr! { "zh-Hans" => "放进「文件」App 的「我的 iPhone › Enji」", "en" => "Put it in “On My iPhone › Enji” in the Files app" }, style: subheadline, emphasis: secondary)
                                    Button(id: rescan_phone, label: tr! { "zh-Hans" => "重新扫描", "en" => "Scan Again" }, icon: "arrow.clockwise", prominence: prominent, shape: capsule, height: 40) => app.rescan()
                                } else if (app.desktop || app.android) && !window.tv {
                                    Flow(gap: 10, align: center) {
                                        Button(id: auto_scan_first, label: tr! { "zh-Hans" => "扫描本机音乐", "en" => "Scan Device Music" }, icon: "magnifyingglass", prominence: prominent, shape: capsule, height: 40) => app.auto_scan_local()
                                        Button(id: add_first_folder, label: tr! { "zh-Hans" => "添加文件夹", "en" => "Add Folder" }, icon: "folder", shape: capsule, height: 40, pick: draft.folder, files: "folder") => app.add_folder(draft.folder)
                                    }
                                } else {
                                    Button(id: choose_first_folder, label: tr! { "zh-Hans" => "选择文件夹", "en" => "Choose a Folder" }, icon: "folder", prominence: prominent, shape: capsule, height: 40, pick: draft.folder, files: "folder") => app.add_folder(draft.folder)
                                }
                                Text(content: tr! { "zh-Hans" => "FLAC · ALAC · WAV · AIFF · MP3 · AAC · OGG", "en" => "FLAC · ALAC · WAV · AIFF · MP3 · AAC · OGG" }, style: caption, emphasis: tertiary)
                            }
                            Spacer
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn watch_local_page(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "watch_local") {
            Column(gap: 6, variant: watch_page) {
                Row(gap: 6, padding_x: 2, align: center) {
                    shelf_room()
                    Text(content: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" }, style: headline, bold: true, lines: 1)
                    Spacer
                }
                if app.scanning {
                    Progress(label: tr! { "zh-Hans" => "正在读取", "en" => "Reading" })
                }
                if app.has_local {
                    Button(id: play_local, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, width: fill) => app.play(Source::Local, 0)
                    Picker(id: local_order, label: tr! { "zh-Hans" => "排序", "en" => "Sort By" }, label_hidden: true, selected: app.order, style: menu) => app.set_order(app.order)
                    watch_reverse_order_button(app: app)
                    Column(gap: 2) {
                        ForEach(items: app.local, key: id) |song| {
                            song_row(app: app, song: song, source: Source::Local, full: true, removable: false)
                        }
                    }
                } else if !app.scanning {
                    Column(gap: 10, padding_y: 12, align: center) {
                        Text(content: tr! { "zh-Hans" => "暂无本地音乐", "en" => "No Local Music" }, style: callout, emphasis: secondary)
                        Button(id: rescan_phone, label: tr! { "zh-Hans" => "重新扫描", "en" => "Scan Again" }, icon: "arrow.clockwise", width: fill) => app.rescan()
                    }
                }
            }
        }
    }
}

/// What was played, the latest first, with when.
#[component]
pub fn history_page(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_history_page(app: app)
        } else {
            ScrollView(restore_key: "history") {
                Column(gap: 0, padding_x: if window.compact { 8 } else { 24 }, padding_y: if window.compact { 4 } else { 20 }) {
                    shelf_room()
                    Row(gap: 12, padding_x: 8, padding_y: 12, align: center) {
                        Text(content: tr! { "zh-Hans" => "播放记录", "en" => "History" }, style: large_title)
                        Spacer
                        if app.has_history {
                            Button(id: clear_history, label: tr! { "zh-Hans" => "清空", "en" => "Clear" }, prominence: plain) => app.clear_history()
                        }
                    }
                    if app.has_history {
                        Column(gap: 2) {
                            ForEach(items: app.history, key: key) |played| {
                                history_row(app: app, played: played)
                            }
                        }
                    } else {
                        Row {
                            Spacer
                            Column(gap: 20, padding_y: 64, align: center, appear: rise) {
                                turntable_art()
                                Text(content: tr! { "zh-Hans" => "还没有听过的歌", "en" => "Nothing Played Yet" }, style: title2, bold: true)
                                Row(gap: 10, align: center) {
                                    if app.has_local {
                                        Button(id: play_local_first, label: tr! { "zh-Hans" => "播放本地音乐", "en" => "Play Local Music" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 40) => app.play(Source::Local, 0)
                                    }
                                    // Where else to find something to play.
                                    Slot(id: history_empty)
                                }
                            }
                            Spacer
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn watch_history_page(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "watch_history") {
            Column(gap: 6, variant: watch_page) {
                Row(gap: 6, padding_x: 2, align: center) {
                    shelf_room()
                    Text(content: tr! { "zh-Hans" => "播放记录", "en" => "History" }, style: headline, bold: true, lines: 1)
                    Spacer
                }
                if app.has_history {
                    Column(gap: 2) {
                        ForEach(items: app.history, key: key) |played| {
                            history_row(app: app, played: played)
                        }
                    }
                    Button(id: clear_history, label: tr! { "zh-Hans" => "清空", "en" => "Clear" }, width: fill) => app.clear_history()
                } else {
                    Column(gap: 10, padding_y: 12, align: center) {
                        Text(content: tr! { "zh-Hans" => "还没有听过的歌", "en" => "Nothing Played Yet" }, style: callout, emphasis: secondary)
                        if app.has_local {
                            Button(id: play_local_first, label: tr! { "zh-Hans" => "播放本地音乐", "en" => "Play Local Music" }, icon: "play.fill", prominence: prominent, width: fill) => app.play(Source::Local, 0)
                        }
                    }
                }
            }
        }
    }
}

/// A song of the history: when it last played, and what can be done with
/// it.
#[component]
pub fn history_row(app: enji::Client, played: enji::Played) -> impl View {
    ui! {
        if app.has_track_actions {
            Button(id: played_with_plugins, label: played.song.name, variant: row) {
                history_line(app: app, played: played)
                ContextMenu {
                    MenuItem(id: played_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(Source::History, played.key)
                    MenuItem(id: played_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(Source::History, played.key)
                    MenuItem(id: played_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: played.song.id > 0 && app.login == Login::In) => app.choose_playlist(Source::History, played.key)
                    MenuItem(id: played_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: played.song.artist_id > 0) => app.open_artist(played.song.artist_id)
                    MenuItem(id: played_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: played.song.album_id > 0) => app.open_album(played.song.album_id)
                    MenuItem(id: played_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(played.song, false)
                    Divider
                    MenuItem(id: played_remove, label: tr! { "zh-Hans" => "从播放记录中删除", "en" => "Remove from History" }, icon: "trash", role: destructive) => app.remove_history(played.key)
                }
            } => app.play(Source::History, played.key)
        } else {
            Button(id: played_song, label: played.song.name, variant: row) {
                history_line(app: app, played: played)
                ContextMenu {
                    MenuItem(id: history_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(Source::History, played.key)
                    MenuItem(id: history_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(Source::History, played.key)
                    MenuItem(id: history_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: played.song.id > 0 && app.login == Login::In) => app.choose_playlist(Source::History, played.key)
                    MenuItem(id: history_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: played.song.artist_id > 0) => app.open_artist(played.song.artist_id)
                    MenuItem(id: history_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: played.song.album_id > 0) => app.open_album(played.song.album_id)
                    Divider
                    MenuItem(id: history_remove, label: tr! { "zh-Hans" => "从播放记录中删除", "en" => "Remove from History" }, icon: "trash", role: destructive) => app.remove_history(played.key)
                }
            } => app.play(Source::History, played.key)
        }
    }
}

#[component]
pub fn history_line(app: enji::Client, played: enji::Played) -> impl View {
    ui! {
        Row(gap: if window.watch { 10 } else { 14 }, padding_x: if window.watch { 8 } else { 12 }, padding_y: if window.watch { 6 } else { 7 }, align: center) {
            Stack(width: if window.watch { 40 } else { 44 }, height: if window.watch { 40 } else { 44 }) {
                cover_placeholder(side: if window.watch { 40.0 } else { 44.0 })
                Image(source: played.song.cover, width: if window.watch { 40 } else { 44 }, height: if window.watch { 40 } else { 44 }, fit: cover, corner: 8)
            }
            Column(gap: 3, align: leading) {
                if played.song.id == app.current_id {
                    Text(content: played.song.name, lines: 1, color: accent, bold: true, font_family: app.track_font)
                } else {
                    Text(content: played.song.name, lines: 1, font_family: app.track_font)
                }
                Text(content: played.song.artists, style: caption, emphasis: secondary, lines: 1, font_family: app.track_font)
            }
            Spacer
            if !window.watch {
                Column(width: 96, align: trailing) {
                    Text(content: played.when, style: caption, emphasis: tertiary, lines: 1)
                }
            }
        }
    }
}

/// An album as a card: its cover, name, singer and year.
#[component]
pub fn album_card(app: enji::Client, album: enji::Album) -> impl View {
    ui! {
        Column(gap: 8, appear: rise) {
            Button(id: open_album, label: album.name, variant: card) {
                Image(source: album.cover, aspect: 1, fit: cover, corner: 12, glow: 1)
            } => app.open_album(album.id)
            Text(content: album.name, style: callout, lines: 2)
            Text(content: album.detail, style: caption, emphasis: secondary, lines: 1)
        }
    }
}

/// A singer as a round picture with their name.
#[component]
pub fn artist_card(app: enji::Client, artist: enji::Artist) -> impl View {
    ui! {
        Column(gap: 8, align: center, appear: rise) {
            Button(id: open_artist, label: artist.name, variant: card) {
                Image(source: artist.picture, aspect: 1, fit: cover, corner: 500)
            } => app.open_artist(artist.id)
            Text(content: artist.name, style: callout, lines: 1)
            Text(content: artist.detail, style: caption, emphasis: secondary, lines: 1)
        }
    }
}

/// A NetEase user as a round avatar with their nickname and signature.
#[component]
pub fn user_card(app: enji::Client, user: enji::User) -> impl View {
    ui! {
        Column(gap: 8, align: center, appear: rise) {
            Button(id: open_user, label: user.nickname, variant: card) {
                Image(source: user.avatar, aspect: 1, fit: cover, corner: 500)
            } => app.open_user(user.id)
            Text(content: user.nickname, style: callout, lines: 1)
            Text(content: user.signature, style: caption, emphasis: secondary, lines: 1)
        }
    }
}

/// What is open over the page: the playlist, album or singer opened last,
/// or the account, under the way back.
#[component]
pub fn detail_view(app: enji::Client) -> impl View {
    ui! {
        detail_layer(app: app, detail: app.detail, active: !app.detail_overlay)
    }
}

/// What is open over a full-screen overlay (such as phone search), kept
/// apart from whatever detail subpage sits under the overlay.
#[component]
pub fn overlay_detail_view(app: enji::Client) -> impl View {
    ui! {
        detail_layer(app: app, detail: app.overlay_detail, active: true)
    }
}

#[component]
pub fn detail_layer(app: enji::Client, detail: Detail, active: bool) -> impl View {
    ui! {
        Stack(align: top_leading) {
            match detail {
                Detail::Album => {
                    if let Some(album) = app.album {
                        album_page(app: app, album: album, active: active)
                    }
                }
                Detail::Artist => {
                    if let Some(artist) = app.artist {
                        artist_page(app: app, artist: artist, active: active)
                    }
                }
                Detail::Playlist => {
                    if let Some(list) = app.opened {
                        playlist_page(app: app, list: list, active: active)
                    }
                }
                Detail::Account => {
                    account_page(app: app, active: active)
                }
                Detail::User => {
                    if let Some(user) = app.user {
                        user_page(app: app, user: user, active: active)
                    }
                }
                Detail::Page => {}
            }
            back_over(app: app)
            // On a phone, Android's Back goes back from each, as its button does.
            if window.compact || window.short || window.tv {
                Shortcut(key: "escape", enabled: active) => app.back()
            }
        }
    }
}

/// The way back, over the page so that it stays however far a long list
/// went. A TV has no pointer: its remote goes back, and the page has a
/// button to focus (see `back_row`).
#[component]
pub fn back_over(app: enji::Client) -> impl View {
    ui! {
        // As large as the buttons beside it: the search button on a phone,
        // the window's own elsewhere.
        if window.compact || window.short {
            if !window.tv && !window.watch {
                Column(padding_x: 16, padding_y: 12) {
                    IconButton(id: back, icon: "chevron.left", height: 44, font_size: 19, variant: round, label: tr! { "zh-Hans" => "返回", "en" => "Back" }) => app.back()
                }
            }
        } else if !window.tv && !window.watch {
            Column(padding_x: 24, padding_y: 12) {
                IconButton(id: back_small, icon: "chevron.left", height: 36, font_size: 15, variant: round, label: tr! { "zh-Hans" => "返回", "en" => "Back" }) => app.back()
            }
        }
    }
}

/// At the top of a page, the room for the way back over it; on a TV or watch,
/// the way back itself.
#[component]
pub fn back_row(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            Row(padding_x: 2, padding_y: 2) {
                Button(id: watch_back, label: tr! { "zh-Hans" => "返回", "en" => "Back" }, icon: "chevron.left", shape: capsule, height: 44) => app.back()
                Spacer
            }
        } else if window.tv {
            Row(padding_x: 4) {
                IconButton(id: tv_back, icon: "chevron.left", font_size: 17, prominence: plain, label: tr! { "zh-Hans" => "返回", "en" => "Back" }) => app.back()
                Spacer
            }
        } else {
            Column(height: if window.compact { 8 } else { 52 }) {
                Spacer
            }
        }
    }
}

/// The account's own: its picture blurred behind who it is, with its
/// level, membership and the people around it.
#[component]
pub fn account_hero(app: enji::Client) -> impl View {
    ui! {
        Column(height: if window.compact { 330 } else { 290 }) {
            Stack(variant: hero, appearance: dark) {
                if !(app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram)) {
                    Image(source: app.avatar, fit: cover, blur: 60)
                    Canvas(label: app.nickname) {
                        Shape(kind: rect, fill: surface.canvas, opacity: 0.6)
                    }
                } else {
                    Canvas(label: app.nickname) {
                        Shape(kind: rect, fill: surface.canvas)
                        Shape(kind: rect, fill_from: app.avatar)
                        Shape(kind: rect, fill: surface.canvas, opacity: 0.6)
                    }
                }
                Column(gap: 10, padding_x: 24, align: center) {
                    Spacer
                    Image(source: app.avatar, width: 92, height: 92, fit: cover, corner: 46)
                    Text(content: app.nickname, style: title2, bold: true, lines: 1)
                    if let Some(profile) = app.profile {
                        Row(gap: 8, align: center) {
                            Stack(variant: level) {
                                Column(padding_x: 8, padding_y: 2) {
                                    Text(content: tr! { "zh-Hans" => "Lv.{level}", "en" => "Lv.{level}"; level: profile.level }, style: caption, bold: true)
                                }
                            }
                            if profile.vip_until != "" {
                                Image(source: profile.vip_badge, width: 44, height: 18, fit: contain, label: tr! { "zh-Hans" => "黑胶 VIP", "en" => "VIP" })
                                Text(content: tr! { "zh-Hans" => "{date} 到期", "en" => "Until {date}"; date: profile.vip_until }, style: caption, emphasis: secondary, lines: 1)
                            }
                        }
                        if profile.signature != "" {
                            Text(content: profile.signature, style: subheadline, emphasis: secondary, lines: 2)
                        }
                        Row(gap: 20, align: center) {
                            Text(content: tr! { "zh-Hans" => "{n} 关注", "en" => "{n} Following"; n: profile.follows }, style: footnote)
                            Text(content: tr! { "zh-Hans" => "{n} 粉丝", "en" => "{n} Followers"; n: profile.fans }, style: footnote)
                            Text(content: tr! { "zh-Hans" => "{n} 动态", "en" => "{n} Posts"; n: profile.events }, style: footnote)
                        }
                    }
                    Spacer
                }
            }
        }
    }
}

/// One year of listening: how long, as a bar against the longest year.
#[component]
pub fn account_year(year: enji::ListenYear, opens: bool) -> impl View {
    ui! {
        Column(gap: 6, padding_x: 16, padding_y: 10) {
            Row(gap: 8, align: center) {
                Text(content: year.name, style: subheadline)
                Spacer
                Text(content: tr! { "zh-Hans" => "{n} 小时", "en" => "{n} h"; n: year.hours }, style: caption, emphasis: secondary, lines: 1)
                if opens {
                    Stack(variant: quiet) {
                        Label(title: tr! { "zh-Hans" => "打开", "en" => "Open" }, icon: "chevron.right", display: icon, font_size: 13)
                    }
                }
            }
            Progress(value: year.share, total: 1)
        }
    }
}

/// The years of listening; those with an annual report open it.
#[component]
pub fn account_years(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 8) {
            Column(padding_x: 16) {
                Text(content: tr! { "zh-Hans" => "每年听歌", "en" => "Year by Year" }, style: footnote, bold: true, emphasis: secondary)
            }
            Stack(variant: card) {
                Column(gap: 0) {
                    ForEach(items: app.listen_years, key: year) |year| {
                        if year.has_report && app.annual_report && !window.tv && !window.watch {
                            Button(id: open_report, label: tr! { "zh-Hans" => "{year} 年度听歌报告", "en" => "{year} Annual Report"; year: year.name }, variant: row) {
                                account_year(year: year, opens: true)
                            } => app.open_report(year.year)
                        } else {
                            account_year(year: year, opens: false)
                        }
                    }
                }
            }
        }
    }
}

/// What the account listened to most, all time or this week.
#[component]
pub fn account_top(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 8) {
            if window.watch {
                watch_account_top_header(app: app)
            } else {
                Row(gap: 12, padding_x: 16, align: center) {
                    Text(content: tr! { "zh-Hans" => "最常听", "en" => "Most Played" }, style: footnote, bold: true, emphasis: secondary)
                    Spacer
                    Picker(id: top_range, label: tr! { "zh-Hans" => "范围", "en" => "Range" }, label_hidden: true, selected: app.top_range, style: segmented) => app.set_top_range(app.top_range)
                }
            }
            Stack(variant: card) {
                Column(gap: 0) {
                    ForEach(items: app.top_songs, key: id) |song| {
                        if app.has_track_actions {
                            Button(id: top_song_with_plugins, label: song.name, variant: row) {
                                top_song_line(app: app, song: song)
                                ContextMenu {
                                    MenuItem(id: top_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                                }
                            } => app.play(Source::Top, song.index)
                        } else {
                            Button(id: top_song, label: song.name, variant: row) {
                                top_song_line(app: app, song: song)
                            } => app.play(Source::Top, song.index)
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn top_song_line(app: enji::Client, song: enji::Song) -> impl View {
    ui! {
        Row(gap: if window.watch { 8 } else { 12 }, padding_x: if window.watch { 8 } else { 12 }, padding_y: if window.watch { 6 } else { 8 }, align: center) {
            if !window.watch {
                Column(width: 20, align: center) {
                    Text(content: tr! { "zh-Hans" => "{n}", "en" => "{n}"; n: song.rank }, style: caption, emphasis: secondary)
                }
            }
            Image(source: song.cover, width: if window.watch { 34 } else { 42 }, height: if window.watch { 34 } else { 42 }, fit: cover, corner: 6)
            Column(gap: 1, align: leading) {
                Text(content: song.name, style: subheadline, lines: 1, font_family: app.track_font)
                Text(content: song.artists, style: caption, emphasis: secondary, lines: 1, font_family: app.track_font)
            }
            Spacer
            if !window.watch {
                Text(content: tr! { "zh-Hans" => "{n} 次", "en" => "{n}×"; n: song.plays }, style: caption, emphasis: secondary, lines: 1)
            }
        }
    }
}

#[component]
pub fn watch_account_top_header(app: enji::Client) -> impl View {
    ui! {
        Row(gap: 8, align: center) {
            Text(content: tr! { "zh-Hans" => "最常听", "en" => "Most Played" }, style: footnote, bold: true, emphasis: secondary)
            Spacer
            if app.top_range == TopRange::All {
                Button(id: top_range_all_on, label: tr! { "zh-Hans" => "全部", "en" => "All Time" }, icon: "checkmark", shape: chip, prominence: prominent) => app.set_top_range(TopRange::All)
            } else {
                Button(id: top_range_all, label: tr! { "zh-Hans" => "全部", "en" => "All Time" }, shape: chip) => app.set_top_range(TopRange::All)
            }
            if app.top_range == TopRange::Week {
                Button(id: top_range_week_on, label: tr! { "zh-Hans" => "本周", "en" => "This Week" }, icon: "checkmark", shape: chip, prominence: prominent) => app.set_top_range(TopRange::Week)
            } else {
                Button(id: top_range_week, label: tr! { "zh-Hans" => "本周", "en" => "This Week" }, shape: chip) => app.set_top_range(TopRange::Week)
            }
        }
    }
}

/// The signed-in account: who it is, what NetEase counted of it, its years
/// of listening with their annual reports, and what it played most.
#[component]
pub fn account_page(app: enji::Client, active: bool) -> impl View {
    ui! {
        if window.watch {
            watch_account_page(app: app, active: active)
        } else {
            ScrollView(restore_key: if active { app.account_scroll_key } else { "" }) {
                Column(gap: 18, padding_x: if window.compact { 8 } else { 12 }) {
                    if window.tv {
                        back_row(app: app)
                    }
                    account_hero(app: app)
                    if let Some(profile) = app.profile {
                        Column(gap: 10) {
                            Row(gap: 10) {
                                Stack(variant: card) {
                                    Row(padding_x: 14, padding_y: 12) {
                                        Column(gap: 2, align: leading) {
                                            Row(gap: 3, align: baseline) {
                                                Text(content: profile.hours, style: title2, bold: true, lines: 1)
                                                Text(content: tr! { "zh-Hans" => "小时", "en" => "h" }, style: caption, emphasis: secondary, lines: 1)
                                            }
                                            Text(content: tr! { "zh-Hans" => "听歌时长", "en" => "Time Listened" }, style: caption, emphasis: secondary, lines: 1)
                                        }
                                        Spacer
                                    }
                                }
                                Stack(variant: card) {
                                    Row(padding_x: 14, padding_y: 12) {
                                        Column(gap: 2, align: leading) {
                                            Row(gap: 3, align: baseline) {
                                                Text(content: profile.songs, style: title2, bold: true, lines: 1)
                                                Text(content: tr! { "zh-Hans" => "首", "en" => "" }, style: caption, emphasis: secondary, lines: 1)
                                            }
                                            Text(content: tr! { "zh-Hans" => "累计听歌", "en" => "Songs Listened" }, style: caption, emphasis: secondary, lines: 1)
                                        }
                                        Spacer
                                    }
                                }
                                Stack(variant: card) {
                                    Row(padding_x: 14, padding_y: 12) {
                                        Column(gap: 2, align: leading) {
                                            Row(gap: 3, align: baseline) {
                                                Text(content: profile.years, style: title2, bold: true, lines: 1)
                                                Text(content: tr! { "zh-Hans" => "年", "en" => "yr" }, style: caption, emphasis: secondary, lines: 1)
                                            }
                                            Text(content: tr! { "zh-Hans" => "注册", "en" => "Member For" }, style: caption, emphasis: secondary, lines: 1)
                                        }
                                        Spacer
                                    }
                                }
                            }
                            Row(gap: 10) {
                                Stack(variant: card) {
                                    Row(padding_x: 14, padding_y: 12) {
                                        Column(gap: 2, align: leading) {
                                            Row(gap: 3, align: baseline) {
                                                Text(content: profile.own_playlists, style: title2, bold: true, lines: 1)
                                            }
                                            Text(content: tr! { "zh-Hans" => "创建的歌单", "en" => "Own Playlists" }, style: caption, emphasis: secondary, lines: 1)
                                        }
                                        Spacer
                                    }
                                }
                                Stack(variant: card) {
                                    Row(padding_x: 14, padding_y: 12) {
                                        Column(gap: 2, align: leading) {
                                            Row(gap: 3, align: baseline) {
                                                Text(content: profile.saved_playlists, style: title2, bold: true, lines: 1)
                                            }
                                            Text(content: tr! { "zh-Hans" => "收藏的歌单", "en" => "Saved Playlists" }, style: caption, emphasis: secondary, lines: 1)
                                        }
                                        Spacer
                                    }
                                }
                                Stack(variant: card) {
                                    Row(padding_x: 14, padding_y: 12) {
                                        Column(gap: 2, align: leading) {
                                            Row(gap: 3, align: baseline) {
                                                Text(content: profile.artists, style: title2, bold: true, lines: 1)
                                            }
                                            Text(content: tr! { "zh-Hans" => "收藏的歌手", "en" => "Saved Artists" }, style: caption, emphasis: secondary, lines: 1)
                                        }
                                        Spacer
                                    }
                                }
                            }
                        }
                        if profile.level_goal != "0" {
                            Stack(variant: card) {
                                Column(gap: 8, padding_x: 16, padding_y: 14) {
                                    Row(gap: 8, align: center) {
                                        Text(content: tr! { "zh-Hans" => "Lv.{level}", "en" => "Lv.{level}"; level: profile.level }, style: subheadline, bold: true)
                                        Spacer
                                        Text(content: tr! { "zh-Hans" => "{now} / {goal} 首", "en" => "{now} / {goal} songs"; now: profile.level_songs, goal: profile.level_goal }, style: caption, emphasis: secondary)
                                    }
                                    Progress(value: profile.level_progress, total: 1)
                                }
                            }
                        }
                    }
                    Grid(min_width: 340, gap: 18) {
                        if app.has_listen_years {
                            account_years(app: app)
                        }
                        if app.has_top_songs {
                            account_top(app: app)
                        }
                    }
                    if app.has_medals {
                        Column(gap: 8) {
                            Row(gap: 8, padding_x: 16, align: center) {
                                Text(content: tr! { "zh-Hans" => "勋章", "en" => "Medals" }, style: footnote, bold: true, emphasis: secondary)
                                Spacer
                                Text(content: tr! { "zh-Hans" => "{n}", "en" => "{n}"; n: app.medal_count }, style: footnote, emphasis: secondary)
                            }
                            ScrollView(axis: horizontal, indicators: hidden) {
                                Row(gap: 10, padding_x: 8) {
                                    ForEach(items: app.medals, key: id) |medal| {
                                        Image(source: medal.picture, width: 64, height: 64, fit: contain, label: medal.name)
                                    }
                                }
                            }
                        }
                    }
                    Column(padding_y: 8) {
                        Stack(variant: card) {
                            Button(id: settings_sign_out, label: tr! { "zh-Hans" => "退出登录", "en" => "Sign Out" }, variant: row) {
                                Row(padding_x: 16, padding_y: 13) {
                                    Spacer
                                    Text(content: tr! { "zh-Hans" => "退出登录", "en" => "Sign Out" }, color: accent)
                                    Spacer
                                }
                            } => app.sign_out()
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn watch_account_page(app: enji::Client, active: bool) -> impl View {
    ui! {
        ScrollView(restore_key: if active { "watch_account" } else { "" }) {
            Column(gap: 10, variant: watch_page) {
                back_row(app: app)
                Column(gap: 6, align: center) {
                    Image(source: app.avatar, width: 56, height: 56, fit: cover, corner: 28)
                    Text(content: app.nickname, style: headline, bold: true, lines: 1)
                    if let Some(profile) = app.profile {
                        Text(content: tr! { "zh-Hans" => "Lv.{level} · {hours} 小时", "en" => "Lv.{level} · {hours} h"; level: profile.level, hours: profile.hours }, style: caption, emphasis: secondary)
                    }
                }
                if app.has_top_songs {
                    account_top(app: app)
                }
                Button(id: settings_sign_out, label: tr! { "zh-Hans" => "退出登录", "en" => "Sign Out" }, role: destructive, shape: capsule, height: 44, width: fill) => app.sign_out()
            }
        }
    }
}

/// An open album: its cover beside its name, singer and year, then its
/// songs.
#[component]
pub fn album_page(app: enji::Client, album: enji::Album, active: bool) -> impl View {
    ui! {
        ScrollView(restore_key: if active { app.album_scroll_key } else { "" }) {
            if window.watch {
                Column(gap: 0, variant: watch_page) {
                    back_row(app: app)
                    Column(gap: 8, padding_y: 6, align: center) {
                        Image(source: album.cover, width: 88, height: 88, fit: cover, corner: 12)
                        Text(content: album.name, style: headline, bold: true, lines: 2)
                        album_singer(app: app, album: album)
                        Text(content: app.album_meta, style: caption, emphasis: secondary)
                        album_actions(app: app)
                    }
                    Column(gap: 2, skeleton: app.album_loading) {
                        ForEach(items: app.album_songs, key: index) |song| {
                            song_row(app: app, song: song, source: Source::Album, full: true, removable: false)
                        }
                    }
                }
            } else {
                Column(gap: 0, padding_x: if window.compact { 8 } else { 24 }, padding_y: if window.compact { 4 } else { 12 }) {
                    back_row(app: app)
                    if window.compact {
                        Row(padding_x: 10, padding_y: 10) {
                            Spacer
                            Column(gap: 14, align: center) {
                                Image(source: album.cover, width: 200, height: 200, fit: cover, corner: 14, glow: 1, glow_opacity: 0.35)
                                Column(gap: 6, align: center) {
                                    Text(content: album.name, style: title2, bold: true, lines: 2)
                                    album_singer(app: app, album: album)
                                    Text(content: app.album_meta, style: caption, emphasis: secondary)
                                }
                                album_actions(app: app)
                            }
                            Spacer
                        }
                    } else {
                        Row(gap: 32, padding_x: 8, padding_y: 16, align: center) {
                            Image(source: album.cover, width: 216, height: 216, fit: cover, corner: 16, glow: 1, glow_opacity: 0.35)
                            Column(gap: 10, align: leading) {
                                Text(content: album.name, style: large_title, bold: true, lines: 2)
                                album_singer(app: app, album: album)
                                Text(content: app.album_meta, style: subheadline, emphasis: secondary)
                                if app.album_description != "" {
                                    Text(content: app.album_description, style: footnote, emphasis: secondary, lines: 2)
                                }
                                Column(padding_y: 6) {
                                    album_actions(app: app)
                                }
                            }
                            Spacer
                        }
                    }
                    song_header(app: app)
                    Column(gap: 2, skeleton: app.album_loading) {
                        ForEach(items: app.album_songs, key: index) |song| {
                            song_row(app: app, song: song, source: Source::Album, full: true, removable: false)
                        }
                    }
                }
            }
        }
    }
}

/// Who sang an album, a press opening them.
#[component]
pub fn album_singer(app: enji::Client, album: enji::Album) -> impl View {
    ui! {
        if app.album_artist != "" {
            Button(id: album_singer, label: app.album_artist, prominence: plain, enabled: album.artist_id > 0) => app.open_artist(album.artist_id)
        }
    }
}

#[component]
pub fn album_actions(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_album_actions(app: app)
        } else {
            Row(gap: 10) {
                if window.tv {
                    Button(id: tv_play_album, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 36, enabled: !app.album_loading, default_focus: true) => app.play(Source::Album, 0)
                } else {
                    Button(id: play_album, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 36, enabled: !app.album_loading) => app.play(Source::Album, 0)
                }
                Button(id: shuffle_album, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }, icon: "shuffle", shape: capsule, height: 36, enabled: !app.album_loading) => app.shuffle(Source::Album)
            }
        }
    }
}

#[component]
pub fn watch_album_actions(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 6) {
            Button(id: play_album, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, width: fill, enabled: !app.album_loading) => app.play(Source::Album, 0)
            Button(id: shuffle_album, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }, icon: "shuffle", width: fill, enabled: !app.album_loading) => app.shuffle(Source::Album)
        }
    }
}

/// An open singer: their picture beside their name and what they made,
/// their top songs, then their albums.
#[component]
pub fn artist_page(app: enji::Client, artist: enji::Artist, active: bool) -> impl View {
    ui! {
        ScrollView(restore_key: if active { app.artist_scroll_key } else { "" }) {
            if window.watch {
                Column(gap: 0, variant: watch_page) {
                    back_row(app: app)
                    Column(gap: 8, padding_y: 6, align: center) {
                        Image(source: artist.picture, width: 80, height: 80, fit: cover, corner: 40)
                        Text(content: artist.name, style: headline, bold: true, lines: 1)
                        Text(content: artist.detail, style: caption, emphasis: secondary)
                        artist_actions(app: app)
                    }
                    Column(padding_x: 4, padding_y: 8) {
                        Text(content: tr! { "zh-Hans" => "热门歌曲", "en" => "Top Songs" }, style: caption, bold: true)
                    }
                    Column(gap: 2, skeleton: app.artist_loading) {
                        ForEach(items: app.artist_songs, key: index) |song| {
                            song_row(app: app, song: song, source: Source::Artist, full: true, removable: false)
                        }
                    }
                    Column(padding_x: 4, padding_y: 10) {
                        Text(content: tr! { "zh-Hans" => "专辑", "en" => "Albums" }, style: caption, bold: true)
                    }
                    Column(gap: 4, skeleton: app.artist_loading, skeleton_count: 4) {
                        ForEach(items: app.artist_albums, key: id) |album| {
                            watch_album_row(app: app, album: album)
                        }
                    }
                }
            } else {
                Column(gap: 0, padding_x: if window.compact { 8 } else { 24 }, padding_y: if window.compact { 4 } else { 12 }) {
                    back_row(app: app)
                    if window.compact {
                        Row(padding_x: 10, padding_y: 10) {
                            Spacer
                            Column(gap: 12, align: center) {
                                Image(source: artist.picture, width: 160, height: 160, fit: cover, corner: 80)
                                Text(content: artist.name, style: title2, bold: true, lines: 1)
                                Text(content: artist.detail, style: caption, emphasis: secondary)
                                artist_actions(app: app)
                            }
                            Spacer
                        }
                    } else {
                        Row(gap: 32, padding_x: 8, padding_y: 16, align: center) {
                            Image(source: artist.picture, width: 200, height: 200, fit: cover, corner: 100)
                            Column(gap: 10, align: leading) {
                                Text(content: artist.name, style: large_title, bold: true, lines: 1)
                                Text(content: artist.detail, style: subheadline, emphasis: secondary)
                                if app.artist_description != "" {
                                    Text(content: app.artist_description, style: footnote, emphasis: secondary, lines: 3)
                                }
                                Column(padding_y: 6) {
                                    artist_actions(app: app)
                                }
                            }
                            Spacer
                        }
                    }
                    Column(padding_x: 12, padding_y: 8) {
                        Text(content: tr! { "zh-Hans" => "热门歌曲", "en" => "Top Songs" }, style: title3, bold: true)
                    }
                    song_header(app: app)
                    Column(gap: 2, skeleton: app.artist_loading) {
                        ForEach(items: app.artist_songs, key: index) |song| {
                            song_row(app: app, song: song, source: Source::Artist, full: true, removable: false)
                        }
                    }
                    Column(padding_x: 12, padding_y: 20) {
                        Text(content: tr! { "zh-Hans" => "专辑", "en" => "Albums" }, style: title3, bold: true)
                    }
                    Column(padding_x: 12, padding_y: 4) {
                        Grid(min_width: 150, gap: 22, cell_ratio: 1, cell_extra: if window.tv { 124 } else { 58 }, skeleton: app.artist_loading, skeleton_count: 6) {
                            ForEach(items: app.artist_albums, key: id, stagger: 0.02) |album| {
                                album_card(app: app, album: album)
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn artist_actions(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_artist_actions(app: app)
        } else {
            Row(gap: 10) {
                if window.tv {
                    Button(id: tv_play_artist, label: tr! { "zh-Hans" => "播放热门歌曲", "en" => "Play Top Songs" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 36, enabled: !app.artist_loading, default_focus: true) => app.play(Source::Artist, 0)
                } else {
                    Button(id: play_artist, label: tr! { "zh-Hans" => "播放热门歌曲", "en" => "Play Top Songs" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 36, enabled: !app.artist_loading) => app.play(Source::Artist, 0)
                }
                Button(id: shuffle_artist, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }, icon: "shuffle", shape: capsule, height: 36, enabled: !app.artist_loading) => app.shuffle(Source::Artist)
            }
        }
    }
}

#[component]
pub fn watch_artist_actions(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 6) {
            Button(id: play_artist, label: tr! { "zh-Hans" => "播放热门歌曲", "en" => "Play Top Songs" }, icon: "play.fill", prominence: prominent, width: fill, enabled: !app.artist_loading) => app.play(Source::Artist, 0)
            Button(id: shuffle_artist, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }, icon: "shuffle", width: fill, enabled: !app.artist_loading) => app.shuffle(Source::Artist)
        }
    }
}

/// An open NetEase user: their avatar, profile stats, playlists, and public
/// listening rank when available.
#[component]
pub fn user_page(app: enji::Client, user: enji::User, active: bool) -> impl View {
    ui! {
        ScrollView(restore_key: if active { app.user_scroll_key } else { "" }) {
            if window.watch {
                Column(gap: 8, variant: watch_page) {
                    back_row(app: app)
                    Column(gap: 6, padding_y: 4, align: center) {
                        Image(source: user.avatar, width: 72, height: 72, fit: cover, corner: 36)
                        Text(content: user.nickname, style: headline, bold: true, lines: 1)
                        if app.user_level > 0 {
                            Text(content: tr! { "zh-Hans" => "Lv.{level} · {fans} 粉丝", "en" => "Lv.{level} · {fans} Followers"; level: app.user_level, fans: app.user_followeds }, style: caption, emphasis: secondary)
                        }
                        if user.signature != "" {
                            Text(content: user.signature, style: caption, emphasis: secondary, lines: 2)
                        }
                    }
                    if app.user_error != "" {
                        Text(content: app.user_error, style: caption, emphasis: secondary)
                    }
                    if app.user_has_created_playlists || app.user_loading {
                        Column(padding_x: 4, padding_y: 4) {
                            Text(content: tr! { "zh-Hans" => "创建的歌单", "en" => "Created Playlists" }, style: caption, bold: true)
                        }
                        Column(gap: 4, skeleton: app.user_loading && !app.user_has_created_playlists, skeleton_count: 3) {
                            ForEach(items: app.user_created_playlists, key: id) |list| {
                                watch_playlist_row(app: app, list: list)
                            }
                        }
                    }
                    if app.user_has_top_songs {
                        user_top_songs_section(app: app)
                    }
                }
            } else {
                Column(gap: 0, padding_x: if window.compact { 8 } else { 24 }, padding_y: if window.compact { 4 } else { 12 }) {
                    back_row(app: app)
                    if window.compact {
                        Row(padding_x: 10, padding_y: 10) {
                            Spacer
                            Column(gap: 10, align: center) {
                                Image(source: user.avatar, width: 120, height: 120, fit: cover, corner: 60)
                                Row(gap: 8, align: center) {
                                    Text(content: user.nickname, style: title2, bold: true, lines: 1)
                                    if app.user_level > 0 {
                                        Stack(variant: level) {
                                            Column(padding_x: 8, padding_y: 2) {
                                                Text(content: tr! { "zh-Hans" => "Lv.{level}", "en" => "Lv.{level}"; level: app.user_level }, style: caption, bold: true)
                                            }
                                        }
                                    }
                                }
                                if user.signature != "" {
                                    Text(content: user.signature, style: caption, emphasis: secondary, lines: 2)
                                }
                                if app.user_follows != "" || app.user_followeds != "" {
                                    Row(gap: 14, align: center) {
                                        Text(content: tr! { "zh-Hans" => "{n} 关注", "en" => "{n} Following"; n: app.user_follows }, style: footnote, emphasis: secondary)
                                        Text(content: tr! { "zh-Hans" => "{n} 粉丝", "en" => "{n} Followers"; n: app.user_followeds }, style: footnote, emphasis: secondary)
                                        if app.user_listen_songs != "" {
                                            Text(content: tr! { "zh-Hans" => "{n} 首听歌", "en" => "{n} Songs"; n: app.user_listen_songs }, style: footnote, emphasis: secondary)
                                        }
                                    }
                                }
                            }
                            Spacer
                        }
                    } else {
                        Row(gap: 28, padding_x: 8, padding_y: 16, align: center) {
                            Image(source: user.avatar, width: 160, height: 160, fit: cover, corner: 80)
                            Column(gap: 10, align: leading) {
                                Row(gap: 10, align: center) {
                                    Text(content: user.nickname, style: large_title, bold: true, lines: 1)
                                    if app.user_level > 0 {
                                        Stack(variant: level) {
                                            Column(padding_x: 8, padding_y: 2) {
                                                Text(content: tr! { "zh-Hans" => "Lv.{level}", "en" => "Lv.{level}"; level: app.user_level }, style: caption, bold: true)
                                            }
                                        }
                                    }
                                }
                                if app.user_follows != "" || app.user_followeds != "" {
                                    Row(gap: 16, align: center) {
                                        Text(content: tr! { "zh-Hans" => "{n} 关注", "en" => "{n} Following"; n: app.user_follows }, style: subheadline, emphasis: secondary)
                                        Text(content: tr! { "zh-Hans" => "{n} 粉丝", "en" => "{n} Followers"; n: app.user_followeds }, style: subheadline, emphasis: secondary)
                                        if app.user_listen_songs != "" {
                                            Text(content: tr! { "zh-Hans" => "累计听歌 {n} 首", "en" => "{n} Songs Listened"; n: app.user_listen_songs }, style: subheadline, emphasis: secondary)
                                        }
                                        if app.user_years != "" {
                                            Text(content: tr! { "zh-Hans" => "{n} 年", "en" => "{n} yr"; n: app.user_years }, style: subheadline, emphasis: secondary)
                                        }
                                    }
                                }
                                if user.signature != "" {
                                    Text(content: user.signature, style: footnote, emphasis: secondary, lines: 3)
                                }
                            }
                            Spacer
                        }
                    }
                    if app.user_error != "" {
                        Column(padding_x: 12, padding_y: 12) {
                            Text(content: app.user_error, style: subheadline, emphasis: secondary)
                        }
                    }
                    if app.user_has_created_playlists || app.user_loading {
                        Column(padding_x: 12, padding_y: 12) {
                            Text(content: tr! { "zh-Hans" => "创建的歌单", "en" => "Created Playlists" }, style: title3, bold: true)
                        }
                        Column(padding_x: 12, padding_y: 4) {
                            Grid(min_width: 150, gap: 22, cell_ratio: 1, cell_extra: if window.tv { 124 } else { 58 }, skeleton: app.user_loading && !app.user_has_created_playlists, skeleton_count: 6) {
                                ForEach(items: app.user_created_playlists, key: id, stagger: 0.02) |list| {
                                    playlist_card(app: app, list: list)
                                }
                            }
                        }
                    }
                    if app.user_has_subscribed_playlists {
                        Column(padding_x: 12, padding_y: 16) {
                            Text(content: tr! { "zh-Hans" => "收藏的歌单", "en" => "Saved Playlists" }, style: title3, bold: true)
                        }
                        Column(padding_x: 12, padding_y: 4) {
                            Grid(min_width: 150, gap: 22, cell_ratio: 1, cell_extra: if window.tv { 124 } else { 58 }) {
                                ForEach(items: app.user_subscribed_playlists, key: id, stagger: 0.02) |list| {
                                    playlist_card(app: app, list: list)
                                }
                            }
                        }
                    }
                    if app.user_has_top_songs {
                        Column(padding_x: 12, padding_y: 16) {
                            user_top_songs_section(app: app)
                        }
                    }
                }
            }
        }
    }
}

/// A user's public listening rank, shown only when NetEase returns songs.
#[component]
pub fn user_top_songs_section(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 10) {
            if window.watch {
                Column(padding_x: 4) {
                    Text(content: tr! { "zh-Hans" => "听歌排行", "en" => "Most Played" }, style: caption, bold: true)
                }
            } else {
                Text(content: tr! { "zh-Hans" => "听歌排行", "en" => "Most Played" }, style: title3, bold: true)
            }
            Stack(variant: card) {
                Column(gap: 0) {
                    ForEach(items: app.user_top_songs, key: index) |song| {
                        if app.has_track_actions {
                            Button(id: user_top_song_with_plugins, label: song.name, variant: row) {
                                top_song_line(app: app, song: song)
                                ContextMenu {
                                    MenuItem(id: user_top_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                                }
                            } => app.play(Source::UserTop, song.index)
                        } else {
                            Button(id: user_top_song, label: song.name, variant: row) {
                                top_song_line(app: app, song: song)
                            } => app.play(Source::UserTop, song.index)
                        }
                    }
                }
            }
        }
    }
}

/// An open playlist: its cover beside its name, who made it and what it
/// holds, then its songs.
#[component]
pub fn playlist_page(app: enji::Client, list: enji::Playlist, active: bool) -> impl View {
    ui! {
        ScrollView(
            restore_key: if active { app.opened_scroll_key } else { "" },
            scroll_to: app.opened_locate_index,
            scroll_key: app.opened_locate_tick,
            anchor: 0.35,
            arrival: nudge,
        ) {
            if window.watch {
                Column(gap: 6, variant: watch_page) {
                    back_row(app: app)
                    Row(gap: 10, padding_y: 4, align: center) {
                        if list.id < 0 {
                            Stack(variant: watch_cached_icon, width: 44, height: 44, align: center) {
                                Label(title: tr! { "zh-Hans" => "离线播放", "en" => "Offline" }, icon: "arrow.down.circle.fill", display: icon, font_size: 24)
                            }
                        } else {
                            Image(source: list.cover, width: 48, height: 48, fit: cover, corner: 12)
                        }
                        Column(gap: 3, align: leading) {
                            Text(content: list.name, font_size: 16, bold: true, lines: 2)
                            Text(content: app.opened_meta, font_size: 12, emphasis: secondary, lines: 1)
                        }
                        Spacer
                    }
                    if list.id < 0 && app.opened_loading {
                        Progress(label: tr! { "zh-Hans" => "读取缓存中", "en" => "Loading cache" })
                    } else if list.id < 0 && app.opened_loaded == 0 {
                        Text(content: tr! { "zh-Hans" => "还没有完整缓存的歌。联网播放后，缓存完成的歌曲会出现在这里。", "en" => "Play songs online to cache them here for offline listening." }, style: footnote, emphasis: secondary)
                    } else {
                        watch_playlist_actions(app: app)
                        Column(gap: 4, skeleton: app.opened_loading) {
                            ForEach(items: app.opened_songs, key: index) |song| {
                                if list.id < 0 {
                                    Button(id: cached_song, label: song.name, variant: watch_album, width: fill) {
                                        Row(gap: 8, variant: watch_row, align: center) {
                                            if song.id == app.current_id {
                                                Stack(variant: tint, width: 22) {
                                                    Label(title: tr! { "zh-Hans" => "当前", "en" => "Current" }, icon: "speaker.wave.2.fill", display: icon, font_size: 14)
                                                }
                                            } else {
                                                Text(content: tr! { "zh-Hans" => "{n}", "en" => "{n}"; n: song.rank }, font_size: 12, emphasis: secondary, lines: 1)
                                            }
                                            Column(gap: 2, align: leading) {
                                                Text(content: song.name, font_size: 15, bold: song.id == app.current_id, lines: 1)
                                                Text(content: song.artists, font_size: 12, emphasis: secondary, lines: 1)
                                            }
                                            Spacer
                                        }
                                    } => app.play(Source::Playlist, song.index)
                                } else {
                                    song_row(app: app, song: song, source: Source::Playlist, full: true, removable: app.opened_owned)
                                }
                            }
                        }
                    }
                    if app.opened_more {
                        Row(padding_y: 8) {
                            Spacer
                            Progress(label: tr! { "zh-Hans" => "已加载 {done} / {total}", "en" => "Loaded {done} of {total}"; done: app.opened_loaded, total: app.opened_total })
                            Spacer
                        }
                    }
                }
            } else {
                Column(gap: 0, padding_x: if window.compact { 8 } else { 24 }, padding_y: if window.compact { 4 } else { 12 }) {
                    back_row(app: app)
                    if window.compact {
                        Row(padding_x: 10, padding_y: 10) {
                            Spacer
                            Column(gap: 14, align: center) {
                                Image(source: list.cover, width: 200, height: 200, fit: cover, corner: 14, glow: 1, glow_opacity: 0.35)
                                Column(gap: 6, align: center) {
                                    Text(content: list.name, style: title2, bold: true, lines: 2)
                                    playlist_owner(app: app)
                                    Text(content: app.opened_meta, style: caption, emphasis: secondary)
                                }
                            }
                            Spacer
                        }
                        Column(padding_x: 12, padding_y: 6) {
                            phone_playlist_actions(app: app, list: list)
                        }
                    } else {
                        Row(gap: 32, padding_x: 8, padding_y: 16, align: center) {
                            Image(source: list.cover, width: 216, height: 216, fit: cover, corner: 16, glow: 1, glow_opacity: 0.35)
                            Column(gap: 10, align: leading) {
                                Text(content: list.name, style: large_title, bold: true, lines: 2)
                                playlist_owner(app: app)
                                Text(content: app.opened_meta, style: subheadline, emphasis: secondary)
                                if app.opened_description != "" {
                                    Text(content: app.opened_description, style: footnote, emphasis: secondary, lines: 2)
                                }
                                Column(padding_y: 6) {
                                    playlist_actions(app: app, list: list)
                                }
                            }
                            Spacer
                        }
                    }
                    song_header(app: app)
                    // In the scroll view, rows are built as they come into view:
                    // a playlist of a thousand songs does not fetch a thousand
                    // covers at once.
                    Column(gap: 2, skeleton: app.opened_loading) {
                        ForEach(items: app.opened_songs, key: index) |song| {
                            song_row(app: app, song: song, source: Source::Playlist, full: true, removable: app.opened_owned)
                        }
                    }
                    if app.opened_more {
                        Row(padding_y: 12) {
                            Spacer
                            Progress(label: tr! { "zh-Hans" => "已加载 {done} / {total}", "en" => "Loaded {done} of {total}"; done: app.opened_loaded, total: app.opened_total })
                            Spacer
                        }
                    }
                }
            }
        }
    }
}

/// Who made the open playlist, with their picture; a press opens their page.
#[component]
pub fn playlist_owner(app: enji::Client) -> impl View {
    ui! {
        if app.opened_owner != "" {
            if app.opened_owner_id > 0 {
                Button(id: open_playlist_owner, label: app.opened_owner, variant: bare, cursor: pointer) {
                    Row(gap: 8, align: center) {
                        Image(source: app.opened_owner_avatar, width: 22, height: 22, fit: cover, corner: 11)
                        Text(content: app.opened_owner, style: subheadline, lines: 1)
                    }
                } => app.open_user(app.opened_owner_id)
            } else {
                Row(gap: 8, align: center) {
                    Image(source: app.opened_owner_avatar, width: 22, height: 22, fit: cover, corner: 11)
                    Text(content: app.opened_owner, style: subheadline, lines: 1)
                }
            }
        }
    }
}

#[component]
pub fn playlist_actions(app: enji::Client, list: enji::Playlist) -> impl View {
    ui! {
        Row(gap: 10, align: center) {
            if window.tv {
                Button(id: tv_play_all, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 36, enabled: !app.opened_loading, default_focus: true) => app.play(Source::Playlist, 0)
            } else {
                Button(id: play_all, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 36, enabled: !app.opened_loading) => app.play(Source::Playlist, 0)
            }
            Button(id: shuffle_all, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }, icon: "shuffle", shape: capsule, height: 36, enabled: !app.opened_loading) => app.shuffle(Source::Playlist)
            Picker(id: playlist_order, label: tr! { "zh-Hans" => "排序", "en" => "Sort By" }, label_hidden: true, selected: app.order, style: menu, shape: capsule, height: 36) => app.set_order(app.order)
            reverse_order_button(app: app)
            if app.opened_has_current {
                locate_current_button(app: app)
            }
            if app.login == Login::In && app.opened_is_default {
                Menu(id: playlist_more_default, label: tr! { "zh-Hans" => "更多", "en" => "More" }, icon: "ellipsis", style: icon, shape: capsule, height: 36) {
                    MenuItem(id: undo_default, label: tr! { "zh-Hans" => "不再直接打开这个歌单", "en" => "Stop Opening This Playlist First" }, icon: "house") => app.set_default_playlist(0)
                }
            } else if app.login == Login::In {
                Menu(id: playlist_more, label: tr! { "zh-Hans" => "更多", "en" => "More" }, icon: "ellipsis", style: icon, shape: capsule, height: 36) {
                    MenuItem(id: make_default, label: tr! { "zh-Hans" => "在「我的歌单」直接打开", "en" => "Open First in My Playlists" }, icon: "house") => app.set_default_playlist(list.id)
                }
            }
        }
    }
}

/// The open playlist's actions on a phone, too narrow for them in one row:
/// play and shuffle share the width, the order and the rest go under them.
#[component]
pub fn phone_playlist_actions(app: enji::Client, list: enji::Playlist) -> impl View {
    ui! {
        if window.watch {
            watch_playlist_actions(app: app)
        } else {
            Column(gap: 12) {
                Row(gap: 12, align: center) {
                    if window.tv {
                        Button(id: tv_play_all, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 44, width: fill, enabled: !app.opened_loading, default_focus: true) => app.play(Source::Playlist, 0)
                    } else {
                        Button(id: play_all, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, shape: capsule, height: 44, width: fill, enabled: !app.opened_loading) => app.play(Source::Playlist, 0)
                    }
                    Button(id: shuffle_all, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }, icon: "shuffle", shape: capsule, height: 44, width: fill, enabled: !app.opened_loading) => app.shuffle(Source::Playlist)
                }
                Row(gap: 10, align: center) {
                    Picker(id: playlist_order, label: tr! { "zh-Hans" => "排序", "en" => "Sort By" }, label_hidden: true, selected: app.order, style: menu, shape: capsule, height: 36) => app.set_order(app.order)
                    reverse_order_button(app: app)
                    if app.opened_has_current {
                        locate_current_button(app: app)
                    }
                    Spacer
                    if app.login == Login::In && app.opened_is_default {
                        Menu(id: playlist_more_default, label: tr! { "zh-Hans" => "更多", "en" => "More" }, icon: "ellipsis", style: icon, height: 36) {
                            MenuItem(id: undo_default, label: tr! { "zh-Hans" => "不再直接打开这个歌单", "en" => "Stop Opening This Playlist First" }, icon: "house") => app.set_default_playlist(0)
                        }
                    } else if app.login == Login::In {
                        Menu(id: playlist_more, label: tr! { "zh-Hans" => "更多", "en" => "More" }, icon: "ellipsis", style: icon, height: 36) {
                            MenuItem(id: make_default, label: tr! { "zh-Hans" => "在「我的歌单」直接打开", "en" => "Open First in My Playlists" }, icon: "house") => app.set_default_playlist(list.id)
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn watch_order_option(app: enji::Client, order: SongOrder) -> impl View {
    ui! {
        if app.order == order {
            Button(id: watch_order_selected, label: order, icon: "checkmark", prominence: prominent, shape: capsule, height: 42, width: fill) => app.set_order(order)
        } else {
            Button(id: watch_order_choose, label: order, shape: capsule, height: 42, width: fill) => app.set_order(order)
        }
    }
}

#[component]
pub fn watch_playlist_actions(app: enji::Client) -> impl View {
    ui! {
        Row(gap: 8, align: center) {
            IconButton(id: play_all, label: tr! { "zh-Hans" => "播放全部", "en" => "Play All" }, icon: "play.fill", prominence: prominent, font_size: 19, height: 46, enabled: !app.opened_loading) => app.play(Source::Playlist, 0)
            IconButton(id: shuffle_all, label: tr! { "zh-Hans" => "随机", "en" => "Shuffle" }, icon: "shuffle", font_size: 19, height: 46, enabled: !app.opened_loading) => app.shuffle(Source::Playlist)
            // Keep presentation local to this button so the song list stays put.
            PopoverButton(id: watch_order_menu, label: tr! { "zh-Hans" => "歌单选项", "en" => "Playlist Options" }, icon: "ellipsis", font_size: 19, height: 46) {
                Column(gap: 5) {
                    if app.opened_has_current { watch_locate_current_button(app: app) }
                    watch_reverse_order_button(app: app)
                    Text(content: tr! { "zh-Hans" => "排序", "en" => "Sort By" }, font_size: 13, emphasis: secondary)
                    watch_order_option(app: app, order: SongOrder::Default)
                    watch_order_option(app: app, order: SongOrder::Added)
                    watch_order_option(app: app, order: SongOrder::Plays)
                    watch_order_option(app: app, order: SongOrder::Name)
                    watch_order_option(app: app, order: SongOrder::Artist)
                }
            }
        }
    }
}

#[component]
pub fn locate_current_button(app: enji::Client) -> impl View {
    ui! {
        if app.opened_locating {
            IconButton(id: locate_current_waiting, icon: "scope", height: 36, font_size: 15, prominence: prominent, enabled: false, label: tr! { "zh-Hans" => "正在定位当前播放", "en" => "Locating Playing Song" }) => app.locate_current_in_playlist()
        } else {
            IconButton(id: locate_current, icon: "scope", height: 36, font_size: 15, label: tr! { "zh-Hans" => "定位当前播放", "en" => "Locate Playing Song" }) => app.locate_current_in_playlist()
        }
    }
}

#[component]
pub fn watch_locate_current_button(app: enji::Client) -> impl View {
    ui! {
        Button(id: watch_locate_current, label: tr! { "zh-Hans" => "定位当前歌曲", "en" => "Find Playing Song" }, icon: "scope", shape: capsule, height: 42, width: fill, enabled: !app.opened_locating) => app.locate_current_in_playlist()
    }
}

#[component]
pub fn reverse_order_button(app: enji::Client) -> impl View {
    ui! {
        if app.order_reversed {
            IconButton(id: normal_order, icon: "arrow.up.arrow.down", height: 36, font_size: 15, prominence: prominent, label: tr! { "zh-Hans" => "取消倒序", "en" => "Normal Order" }) => app.set_order_reversed(false)
        } else {
            IconButton(id: reverse_order, icon: "arrow.up.arrow.down", height: 36, font_size: 15, label: tr! { "zh-Hans" => "倒序", "en" => "Reverse Order" }) => app.set_order_reversed(true)
        }
    }
}

#[component]
pub fn watch_reverse_order_button(app: enji::Client) -> impl View {
    ui! {
        if app.order_reversed {
            Button(id: normal_order, label: tr! { "zh-Hans" => "倒序", "en" => "Reverse" }, icon: "checkmark", prominence: prominent, shape: capsule, height: 38, width: fill) => app.set_order_reversed(false)
        } else {
            Button(id: reverse_order, label: tr! { "zh-Hans" => "倒序", "en" => "Reverse" }, icon: "arrow.up.arrow.down", shape: capsule, height: 38, width: fill) => app.set_order_reversed(true)
        }
    }
}

#[component]
pub fn watch_playlist_row(app: enji::Client, list: enji::Playlist) -> impl View {
    ui! {
        if list.owned && list.liked {
            Button(id: open_likes, label: tr! { "zh-Hans" => "我喜欢的音乐", "en" => "Liked Songs" }, variant: watch_album, width: fill) {
                Row(gap: 9, variant: watch_row, align: center) {
                    Stack(variant: watch_favourite, width: 42, height: 42, align: center) {
                        Label(title: tr! { "zh-Hans" => "喜欢", "en" => "Liked" }, icon: "heart.fill", display: icon, font_size: 21)
                    }
                    Column(gap: 2, align: leading) {
                        Text(content: tr! { "zh-Hans" => "我喜欢的音乐", "en" => "Liked Songs" }, font_size: 16, bold: true, lines: 1)
                        Text(content: list.detail, font_size: 12, emphasis: secondary, lines: 1)
                    }
                    Spacer
                }
                ContextMenu {
                    MenuItem(id: play_likes, label: tr! { "zh-Hans" => "播放", "en" => "Play" }, icon: "play.fill") => app.play_playlist(list.id)
                }
            } => app.show_playlist(list)
        } else if list.owned {
            Button(id: open_own_list, label: list.name, variant: watch_album, width: fill) {
                Row(gap: 9, variant: watch_row, align: center) {
                    Image(source: list.cover, width: 42, height: 42, fit: cover, corner: 10)
                    Column(gap: 2, align: leading) {
                        Text(content: list.name, font_size: 15, bold: true, lines: 2)
                        Text(content: list.detail, font_size: 12, emphasis: secondary, lines: 1)
                    }
                    Spacer
                }
                ContextMenu {
                    MenuItem(id: play_own_list, label: tr! { "zh-Hans" => "播放", "en" => "Play" }, icon: "play.fill") => app.play_playlist(list.id)
                    Divider
                    MenuItem(id: delete_list, label: tr! { "zh-Hans" => "删除歌单", "en" => "Delete Playlist" }, icon: "trash", role: destructive) => app.ask_delete_playlist(list.id)
                }
            } => app.show_playlist(list)
        } else {
            Button(id: open_list, label: list.name, variant: watch_album, width: fill) {
                Row(gap: 9, variant: watch_row, align: center) {
                    Image(source: list.cover, width: 42, height: 42, fit: cover, corner: 10)
                    Column(gap: 2, align: leading) {
                        Text(content: list.name, font_size: 15, bold: true, lines: 2)
                        Text(content: list.detail, font_size: 12, emphasis: secondary, lines: 1)
                    }
                    Spacer
                }
                ContextMenu {
                    MenuItem(id: play_list, label: tr! { "zh-Hans" => "播放", "en" => "Play" }, icon: "play.fill") => app.play_playlist(list.id)
                }
            } => app.show_playlist(list)
        }
    }
}

#[component]
pub fn watch_album_row(app: enji::Client, album: enji::Album) -> impl View {
    ui! {
        Button(id: open_album, label: album.name, variant: row, width: fill) {
            Row(gap: 10, variant: watch_row, align: center) {
                Image(source: album.cover, width: 40, height: 40, fit: cover, corner: 8)
                Column(gap: 1, align: leading) {
                    Text(content: album.name, style: callout, lines: 1)
                    Text(content: album.detail, style: caption, emphasis: secondary, lines: 1)
                }
                Spacer
            }
        } => app.open_album(album.id)
    }
}

#[component]
pub fn watch_artist_row(app: enji::Client, artist: enji::Artist) -> impl View {
    ui! {
        Button(id: open_artist, label: artist.name, variant: row, width: fill) {
            Row(gap: 10, variant: watch_row, align: center) {
                Image(source: artist.picture, width: 40, height: 40, fit: cover, corner: 20)
                Column(gap: 1, align: leading) {
                    Text(content: artist.name, style: callout, lines: 1)
                    Text(content: artist.detail, style: caption, emphasis: secondary, lines: 1)
                }
                Spacer
            }
        } => app.open_artist(artist.id)
    }
}

#[component]
pub fn watch_user_row(app: enji::Client, user: enji::User) -> impl View {
    ui! {
        Button(id: open_user, label: user.nickname, variant: row, width: fill) {
            Row(gap: 10, variant: watch_row, align: center) {
                Image(source: user.avatar, width: 40, height: 40, fit: cover, corner: 20)
                Column(gap: 1, align: leading) {
                    Text(content: user.nickname, style: callout, lines: 1)
                    if user.signature != "" {
                        Text(content: user.signature, style: caption, emphasis: secondary, lines: 1)
                    }
                }
                Spacer
            }
        } => app.open_user(user.id)
    }
}

#[component]
pub fn playlist_card(app: enji::Client, list: enji::Playlist) -> impl View {
    ui! {
        Column(gap: 8, appear: rise) {
            if list.owned {
                Button(id: open_own_list, label: list.name, variant: card) {
                    Image(source: list.cover, aspect: 1, fit: cover, corner: 12, glow: 1)
                    ContextMenu {
                        MenuItem(id: play_own_list, label: tr! { "zh-Hans" => "播放", "en" => "Play" }, icon: "play.fill") => app.play_playlist(list.id)
                        Divider
                        MenuItem(id: delete_list, label: tr! { "zh-Hans" => "删除歌单", "en" => "Delete Playlist" }, icon: "trash", role: destructive) => app.ask_delete_playlist(list.id)
                    }
                } => app.show_playlist(list)
            } else {
                Button(id: open_list, label: list.name, variant: card) {
                    Image(source: list.cover, aspect: 1, fit: cover, corner: 12, glow: 1)
                    ContextMenu {
                        MenuItem(id: play_list, label: tr! { "zh-Hans" => "播放", "en" => "Play" }, icon: "play.fill") => app.play_playlist(list.id)
                    }
                } => app.show_playlist(list)
            }
            Text(content: list.name, style: callout, lines: 2)
            Text(content: list.detail, style: caption, emphasis: secondary, lines: 1)
        }
    }
}

/// A song in a list, and what can be done with it: played next, queued,
/// added to a playlist; out of the account's own open playlist with
/// `removable`.
#[component]
pub fn song_row(
    app: enji::Client,
    song: enji::Song,
    source: Source,
    full: bool,
    removable: bool,
) -> impl View {
    ui! {
        if app.has_track_actions {
            song_row_with_plugin_actions(app: app, song: song, source: source, full: full, removable: removable)
        } else if removable && song.downloaded && song.file != "" {
            Button(id: own_dl_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: own_dl_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: own_dl_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: own_dl_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: own_dl_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: own_dl_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    Divider
                    MenuItem(id: own_dl_song_delete, label: tr! { "zh-Hans" => "删除本地文件", "en" => "Delete Local File" }, icon: "trash", role: destructive) => app.ask_delete_download(song.file, song.name)
                    MenuItem(id: own_dl_song_remove, label: tr! { "zh-Hans" => "从歌单中删除", "en" => "Remove from Playlist" }, icon: "trash", role: destructive) => app.remove_from_playlist(song.index)
                }
            } => app.play(source, song.index)
        } else if removable {
            Button(id: own_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: own_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: own_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: own_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: own_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: own_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    MenuItem(id: own_song_download, label: tr! { "zh-Hans" => "下载", "en" => "Download" }, icon: "arrow.down.circle", enabled: song.id > 0 && !song.unavailable) => app.download(source, song.index)
                    Divider
                    MenuItem(id: song_remove, label: tr! { "zh-Hans" => "从歌单中删除", "en" => "Remove from Playlist" }, icon: "trash", role: destructive) => app.remove_from_playlist(song.index)
                }
            } => app.play(source, song.index)
        } else if song.downloaded && song.file != "" && app.netease {
            Button(id: dl_song, label: song.name, variant: row) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: dl_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: dl_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: dl_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: dl_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: dl_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    Divider
                    MenuItem(id: dl_song_match, label: tr! { "zh-Hans" => "匹配网易云歌曲…", "en" => "Match on NetEase…" }, icon: "link") => app.begin_matching(source, song.index)
                    MenuItem(id: dl_song_delete, label: tr! { "zh-Hans" => "删除本地文件", "en" => "Delete Local File" }, icon: "trash", role: destructive) => app.ask_delete_download(song.file, song.name)
                }
            } => app.play(source, song.index)
        } else if song.file != "" && app.netease {
            Button(id: file_song, label: song.name, variant: row) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: file_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: file_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: file_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: file_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: file_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    Divider
                    MenuItem(id: file_song_match, label: tr! { "zh-Hans" => "匹配网易云歌曲…", "en" => "Match on NetEase…" }, icon: "link") => app.begin_matching(source, song.index)
                }
            } => app.play(source, song.index)
        } else if !app.netease && song.downloaded && song.file != "" {
            Button(id: plain_dl_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: plain_dl_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: plain_dl_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    Divider
                    MenuItem(id: plain_dl_song_delete, label: tr! { "zh-Hans" => "删除本地文件", "en" => "Delete Local File" }, icon: "trash", role: destructive) => app.ask_delete_download(song.file, song.name)
                }
            } => app.play(source, song.index)
        } else if !app.netease {
            Button(id: plain_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: plain_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: plain_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                }
            } => app.play(source, song.index)
        } else {
            Button(id: song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    MenuItem(id: song_download, label: tr! { "zh-Hans" => "下载", "en" => "Download" }, icon: "arrow.down.circle", enabled: song.id > 0 && !song.unavailable) => app.download(source, song.index)
                }
            } => app.play(source, song.index)
        }
    }
}

/// ContextMenu takes a fixed list of native MenuItems. Choose the menu with
/// the extra entry only when it can open; never leave a dead item in the
/// ordinary menu. The plugin entry, unlike playback, takes the record itself.
#[component]
pub fn song_row_with_plugin_actions(
    app: enji::Client,
    song: enji::Song,
    source: Source,
    full: bool,
    removable: bool,
) -> impl View {
    ui! {
        if removable && song.downloaded && song.file != "" {
            Button(id: own_dl_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: own_dl_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: own_dl_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: own_dl_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: own_dl_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: own_dl_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    MenuItem(id: own_dl_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                    Divider
                    MenuItem(id: own_dl_song_delete, label: tr! { "zh-Hans" => "删除本地文件", "en" => "Delete Local File" }, icon: "trash", role: destructive) => app.ask_delete_download(song.file, song.name)
                    MenuItem(id: own_dl_song_remove, label: tr! { "zh-Hans" => "从歌单中删除", "en" => "Remove from Playlist" }, icon: "trash", role: destructive) => app.remove_from_playlist(song.index)
                }
            } => app.play(source, song.index)
        } else if removable {
            Button(id: own_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: own_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: own_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: own_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: own_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: own_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    MenuItem(id: own_song_download, label: tr! { "zh-Hans" => "下载", "en" => "Download" }, icon: "arrow.down.circle", enabled: song.id > 0 && !song.unavailable) => app.download(source, song.index)
                    MenuItem(id: own_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                    Divider
                    MenuItem(id: song_remove, label: tr! { "zh-Hans" => "从歌单中删除", "en" => "Remove from Playlist" }, icon: "trash", role: destructive) => app.remove_from_playlist(song.index)
                }
            } => app.play(source, song.index)
        } else if song.downloaded && song.file != "" && app.netease {
            Button(id: dl_song, label: song.name, variant: row) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: dl_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: dl_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: dl_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: dl_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: dl_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    MenuItem(id: dl_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                    Divider
                    MenuItem(id: dl_song_match, label: tr! { "zh-Hans" => "匹配网易云歌曲…", "en" => "Match on NetEase…" }, icon: "link") => app.begin_matching(source, song.index)
                    MenuItem(id: dl_song_delete, label: tr! { "zh-Hans" => "删除本地文件", "en" => "Delete Local File" }, icon: "trash", role: destructive) => app.ask_delete_download(song.file, song.name)
                }
            } => app.play(source, song.index)
        } else if song.file != "" && app.netease {
            Button(id: file_song, label: song.name, variant: row) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: file_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: file_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: file_song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: file_song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: file_song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    MenuItem(id: file_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                    Divider
                    MenuItem(id: file_song_match, label: tr! { "zh-Hans" => "匹配网易云歌曲…", "en" => "Match on NetEase…" }, icon: "link") => app.begin_matching(source, song.index)
                }
            } => app.play(source, song.index)
        } else if !app.netease && song.downloaded && song.file != "" {
            Button(id: plain_dl_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: plain_dl_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: plain_dl_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: plain_dl_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                    Divider
                    MenuItem(id: plain_dl_song_delete, label: tr! { "zh-Hans" => "删除本地文件", "en" => "Delete Local File" }, icon: "trash", role: destructive) => app.ask_delete_download(song.file, song.name)
                }
            } => app.play(source, song.index)
        } else if !app.netease {
            Button(id: plain_song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: plain_song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: plain_song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: plain_song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                }
            } => app.play(source, song.index)
        } else {
            Button(id: song, label: song.name, variant: row, enabled: !song.unavailable) {
                song_line(app: app, song: song, full: full, marked: !(source == Source::Local || source == Source::LocalResults))
                ContextMenu {
                    MenuItem(id: song_next, label: tr! { "zh-Hans" => "下一首播放", "en" => "Play Next" }, icon: "forward.fill") => app.play_next(source, song.index)
                    MenuItem(id: song_queue, label: tr! { "zh-Hans" => "加入播放队列", "en" => "Add to Queue" }, icon: "list.bullet") => app.add_to_queue(source, song.index)
                    MenuItem(id: song_add, label: tr! { "zh-Hans" => "添加到歌单…", "en" => "Add to Playlist…" }, icon: "plus", enabled: song.id > 0 && app.login == Login::In) => app.choose_playlist(source, song.index)
                    MenuItem(id: song_artist, label: tr! { "zh-Hans" => "查看歌手", "en" => "Go to Artist" }, icon: "person.crop.circle", enabled: song.artist_id > 0) => app.open_artist(song.artist_id)
                    MenuItem(id: song_album, label: tr! { "zh-Hans" => "查看专辑", "en" => "Go to Album" }, icon: "square.grid.2x2", enabled: song.album_id > 0) => app.open_album(song.album_id)
                    MenuItem(id: song_download, label: tr! { "zh-Hans" => "下载", "en" => "Download" }, icon: "arrow.down.circle", enabled: song.id > 0 && !song.unavailable) => app.download(source, song.index)
                    MenuItem(id: song_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                }
            } => app.play(source, song.index)
        }
    }
}

/// What a song's row shows: its number, or a speaker while it plays; its
/// cover, name and singers, marked when Enji downloaded it or, with
/// `marked`, when a copy is here; with `full` on a wide window its album;
/// its length.
#[component]
pub fn song_line(app: enji::Client, song: enji::Song, full: bool, marked: bool) -> impl View {
    ui! {
        Row(gap: if window.watch { 10 } else { 14 }, padding_x: if window.watch { 8 } else { 12 }, padding_y: if window.watch { 6 } else { 7 }, align: center) {
            if full && !window.compact && !window.watch {
                Column(width: 28, align: center) {
                    if song.id == app.current_id {
                        Stack(variant: tint) {
                            Label(title: tr! { "zh-Hans" => "正在播放", "en" => "Playing" }, icon: "speaker.wave.2", display: icon, font_size: 13)
                        }
                    } else {
                        Text(content: tr! { "zh-Hans" => "{n}", "en" => "{n}"; n: song.rank }, style: callout, emphasis: tertiary)
                    }
                }
            }
            Stack(width: if window.watch { 44 } else { 44 }, height: if window.watch { 44 } else { 44 }) {
                cover_placeholder(side: 44.0)
                Image(source: song.cover, width: 44, height: 44, fit: cover, corner: if window.watch { 9 } else { 6 })
            }
            Column(gap: if window.watch { 2 } else { 3 }, align: leading) {
                if song.id == app.current_id {
                    Text(content: song.name, font_size: if window.watch { 15 } else { 16 }, lines: 1, color: accent, bold: true, font_family: app.track_font)
                } else {
                    Text(content: song.name, font_size: if window.watch { 15 } else { 16 }, lines: 1, font_family: app.track_font)
                }
                Row(gap: 4, align: center) {
                    if song.downloaded {
                        Stack(variant: quiet) {
                            Label(title: tr! { "zh-Hans" => "已下载", "en" => "Downloaded" }, icon: "arrow.down.circle", display: icon, font_size: 11)
                        }
                    } else if marked && song.file != "" {
                        Stack(variant: quiet) {
                            Label(title: tr! { "zh-Hans" => "本地", "en" => "On This Device" }, icon: "folder", display: icon, font_size: 11)
                        }
                    }
                    Text(content: song.artists, font_size: if window.watch { 12 } else { 13 }, emphasis: secondary, lines: 1, font_family: app.track_font)
                }
            }
            Spacer
            if full && !window.compact && !window.watch {
                Column(width: 240, align: leading) {
                    Text(content: song.album, style: subheadline, emphasis: secondary, lines: 1)
                }
            }
            // How many times it was played, where the list counts them.
            if full && app.show_plays && !window.watch {
                Column(width: if window.compact { 36 } else if window.tv { 104 } else { 52 }, align: trailing) {
                    if song.plays > 0 {
                        Text(content: tr! { "zh-Hans" => "{n}", "en" => "{n}"; n: song.plays }, style: caption, emphasis: secondary)
                    } else {
                        Text(content: tr! { "zh-Hans" => "–", "en" => "–" }, style: caption, emphasis: tertiary)
                    }
                }
            }
            if !window.watch {
                Column(width: if window.tv { 104 } else { 44 }, align: trailing) {
                    Text(content: song.duration, style: caption, emphasis: tertiary, lines: 1)
                }
            }
        }
    }
}

/// Over a list of songs on a wide window: what each column of the rows is.
#[component]
pub fn song_header(app: enji::Client) -> impl View {
    ui! {
        if !window.compact && !window.watch {
            Column(gap: 6, padding_y: 6) {
                Row(gap: 14, padding_x: 12, align: center) {
                    Column(width: 28, align: center) {
                        Text(content: tr! { "zh-Hans" => "#", "en" => "#" }, style: caption, emphasis: tertiary)
                    }
                    Text(content: tr! { "zh-Hans" => "标题", "en" => "Title" }, style: caption, emphasis: tertiary)
                    Spacer
                    Column(width: 240, align: leading) {
                        Text(content: tr! { "zh-Hans" => "专辑", "en" => "Album" }, style: caption, emphasis: tertiary)
                    }
                    if app.show_plays {
                        Column(width: if window.tv { 104 } else { 52 }, align: trailing) {
                            Text(content: tr! { "zh-Hans" => "播放", "en" => "Plays" }, style: caption, emphasis: tertiary)
                        }
                    }
                    Column(width: if window.tv { 104 } else { 44 }, align: trailing) {
                        Text(content: tr! { "zh-Hans" => "时长", "en" => "Time" }, style: caption, emphasis: tertiary)
                    }
                }
                Divider
            }
        }
    }
}

// MARK: - Playing

/// The bar under the pages, there with or without a song: the controls at
/// the leading end, the song with its progress filling the room beside
/// them, the volume at the trailing end.
// The song's place, each in a view of its own: it moves several times a
// second, and only what reads it draws again.

#[component]
pub fn bar_time(app: enji::Client) -> impl View {
    ui! {
        Text(content: tr! { "zh-Hans" => "{elapsed} / {total}", "en" => "{elapsed} / {total}"; elapsed: app.elapsed, total: app.total }, style: caption, emphasis: secondary, lines: 1)
    }
}

#[component]
pub fn bar_slider(app: enji::Client) -> impl View {
    ui! {
        Slider(id: bar_progress, label: tr! { "zh-Hans" => "播放进度", "en" => "Progress" }, label_hidden: true, current: app.progress, min: 0, max: 1) => app.seek(app.progress)
    }
}

#[component]
pub fn phone_progress(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 2) {
            Slider(id: phone_progress, label: tr! { "zh-Hans" => "播放进度", "en" => "Progress" }, label_hidden: true, current: app.progress, min: 0, max: 1) => app.seek(app.progress)
            Row {
                Text(content: app.elapsed, style: caption, emphasis: secondary, lines: 1)
                Spacer
                Text(content: app.total, style: caption, emphasis: secondary, lines: 1)
            }
        }
    }
}

#[component]
pub fn now_progress(app: enji::Client) -> impl View {
    ui! {
        Row(gap: 10, align: center) {
            Text(content: app.elapsed, style: caption, emphasis: secondary, lines: 1)
            Slider(id: now_progress, label: tr! { "zh-Hans" => "播放进度", "en" => "Progress" }, label_hidden: true, current: app.progress, min: 0, max: 1) => app.seek(app.progress)
            Text(content: app.total, style: caption, emphasis: secondary, lines: 1)
        }
    }
}

#[component]
pub fn tv_progress(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 4) {
            Slider(id: tv_progress, label: tr! { "zh-Hans" => "播放进度", "en" => "Progress" }, label_hidden: true, current: app.progress, min: 0, max: 1) => app.seek(app.progress)
            Row {
                Text(content: app.elapsed, style: caption, emphasis: secondary, lines: 1)
                Spacer
                Text(content: app.total, style: caption, emphasis: secondary, lines: 1)
            }
        }
    }
}

#[component]
pub fn player_bar(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Row(gap: 24, padding_x: 20, padding_y: 10, align: center) {
            Row(gap: 16, align: center) {
                mode_button(app: app)
                together_button(app: app)
                IconButton(id: bar_previous, icon: "backward.fill", font_size: 17, prominence: plain, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "上一首", "en" => "Previous" }) => app.previous_song()
                if app.playing {
                    IconButton(id: bar_pause, icon: "pause.fill", font_size: 26, prominence: plain, label: tr! { "zh-Hans" => "暂停", "en" => "Pause" }) => app.toggle()
                } else {
                    IconButton(id: bar_play, icon: "play.fill", font_size: 26, prominence: plain, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "播放", "en" => "Play" }) => app.toggle()
                }
                IconButton(id: bar_next, icon: "forward.fill", font_size: 17, prominence: plain, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
                PopoverButton(id: bar_queue, presented: draft.bar_queue_open, label: tr! { "zh-Hans" => "播放列表", "en" => "Queue" }, icon: "list.bullet", font_size: 16, prominence: plain) {
                    queue_list(app: app, width: 380.0)
                }
            }
            Row(gap: 12, align: center) {
                if let Some(song) = app.current {
                    Button(id: open_now, label: tr! { "zh-Hans" => "正在播放：{name}", "en" => "Now playing: {name}"; name: song.name }, variant: card) {
                        Stack(width: 44, height: 44) {
                            cover_placeholder(side: 44.0)
                            Image(source: song.cover, width: 44, height: 44, fit: cover, corner: 8)
                        }
                    } => draft.now.set(true)
                } else {
                    cover_placeholder(side: 44.0)
                }
                Column(gap: 4) {
                    Row(gap: 8, align: center) {
                        if let Some(song) = app.current {
                            Row(gap: 8, align: center) {
                                Text(content: song.name, style: callout, bold: true, lines: 1, font_family: app.track_font)
                                Text(content: song.artists, style: callout, emphasis: secondary, lines: 1, font_family: app.track_font)
                                if app.preview {
                                    Text(content: tr! { "zh-Hans" => "试听", "en" => "Preview" }, style: caption2, color: accent)
                                }
                            }
                        } else {
                            Text(content: tr! { "zh-Hans" => "未在播放", "en" => "Not Playing" }, style: callout, emphasis: secondary, lines: 1)
                        }
                        Spacer
                        if app.current_id != 0 {
                            like_button(app: app)
                        }
                        bar_time(app: app)
                    }
                    bar_slider(app: app)
                }
            }
            // A medium window, such as the unfolded iPhone Duo, leaves the
            // song too little room beside a volume: the system's own sets it.
            if !window.medium {
                Row(gap: 6, width: if app.mini_window_supported { 228 } else { 200 }, align: center) {
                    if app.volume < 1.0 {
                        IconButton(id: unmute, icon: "speaker.slash.fill", font_size: 15, prominence: plain, label: tr! { "zh-Hans" => "取消静音", "en" => "Unmute" }) => app.toggle_mute()
                    } else {
                        IconButton(id: mute, icon: "speaker.wave.2", font_size: 15, prominence: plain, label: tr! { "zh-Hans" => "静音", "en" => "Mute" }) => app.toggle_mute()
                    }
                    Slider(id: volume, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }, label_hidden: true, current: app.volume, continuous: true, min: 0, max: 100, step: 1) => app.set_volume(app.volume)
                    Column(width: 36, align: trailing) {
                        Text(content: tr! { "zh-Hans" => "{value}%", "en" => "{value}%"; value: app.volume }, style: caption, emphasis: secondary, lines: 1)
                    }
                    if app.mini_window_supported {
                        IconButton(id: bar_mini, icon: "pip.enter", font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "Mini 窗口", "en" => "Mini Window" }) => app.toggle_mini_window()
                    }
                }
            }
        }
    }
}

/// Where a cover will be once something plays.
#[component]
pub fn cover_placeholder(side: f64) -> impl View {
    ui! {
        Stack(variant: placeholder, width: side, height: side) {
            Stack(variant: quiet) {
                Label(title: tr! { "zh-Hans" => "未在播放", "en" => "Not Playing" }, icon: "music.note", display: icon, font_size: 16)
            }
        }
    }
}

/// The playing song over a phone's tabs, a press on it opens it; while
/// nothing plays, a place for it.
#[component]
pub fn mini_player(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Row(gap: 10, padding_x: 12, align: center) {
            if let Some(song) = app.current {
                Button(id: mini_open, label: tr! { "zh-Hans" => "正在播放：{name}", "en" => "Now playing: {name}"; name: song.name }, variant: bare, width: fill) {
                    Row(gap: 10, align: center) {
                        Stack(width: 32, height: 32) {
                            cover_placeholder(side: 32.0)
                            Image(source: song.cover, width: 32, height: 32, fit: cover, corner: 6)
                        }
                        Column(gap: 0, align: leading) {
                            Text(content: song.name, style: subheadline, lines: 1, font_family: app.track_font)
                            Text(content: song.artists, style: caption, emphasis: secondary, lines: 1, font_family: app.track_font)
                        }
                        Spacer
                    }
                } => draft.now.set(true)
            } else {
                Row(gap: 10, align: center) {
                    cover_placeholder(side: 32.0)
                    Text(content: tr! { "zh-Hans" => "未在播放", "en" => "Not Playing" }, style: subheadline, emphasis: secondary)
                    Spacer
                }
            }
            if app.playing {
                IconButton(id: mini_pause, icon: "pause.fill", font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "暂停", "en" => "Pause" }) => app.toggle()
            } else {
                IconButton(id: mini_play, icon: "play.fill", font_size: 18, prominence: plain, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "播放", "en" => "Play" }) => app.toggle()
            }
            IconButton(id: mini_next, icon: "forward.fill", font_size: 16, prominence: plain, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
        }
    }
}

/// What plays on a phone: where it is, the way through the queue, and the
/// switches between what shows in place of the cover.
#[component]
pub fn phone_controls(app: enji::Client, song: enji::Song, #[session] draft: MainDraft) -> impl View {
    ui! {
        Column(gap: if window.compact { 32 } else { 6 }, padding_x: 28, padding_y: 8) {
            Column(gap: 6) {
                phone_progress(app: app)
                Row(gap: 0, height: 52, align: center) {
                    Spacer
                    IconButton(id: phone_previous, icon: "backward.fill", height: 44, font_size: 28, prominence: plain, label: tr! { "zh-Hans" => "上一首", "en" => "Previous" }) => app.previous_song()
                    Spacer
                    if app.playing {
                        IconButton(id: phone_pause, icon: "pause.fill", height: 52, font_size: 42, prominence: plain, label: tr! { "zh-Hans" => "暂停", "en" => "Pause" }) => app.toggle()
                    } else {
                        IconButton(id: phone_play, icon: "play.fill", height: 52, font_size: 42, prominence: plain, label: tr! { "zh-Hans" => "播放", "en" => "Play" }) => app.toggle()
                    }
                    Spacer
                    IconButton(id: phone_next, icon: "forward.fill", height: 44, font_size: 28, prominence: plain, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
                    Spacer
                }
            }
            // What follows, and what shows in place of the cover.
            Row(gap: 0, height: if app.android { 48 } else if app.windows { 38 } else { 32 }, align: center) {
                mode_button(app: app)
                together_button(app: app)
                Spacer
                if app.panel_open && app.panel == Panel::Lyrics {
                    IconButton(id: phone_lyrics_on, icon: "quote.bubble.fill", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌词", "en" => "Lyrics" }) => app.toggle_panel(Panel::Lyrics)
                } else {
                    IconButton(id: phone_lyrics_off, icon: "quote.bubble", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌词", "en" => "Lyrics" }) => app.toggle_panel(Panel::Lyrics)
                }
                if app.current_id > 0 {
                    if app.netease && app.comments_enabled {
                        Spacer
                        if app.panel_open && app.panel == Panel::Comments {
                            IconButton(id: phone_comments_on, icon: "text.bubble.fill", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "评论区", "en" => "Comments" }) => app.toggle_panel(Panel::Comments)
                        } else {
                            IconButton(id: phone_comments_off, icon: "text.bubble", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "评论区", "en" => "Comments" }) => app.toggle_panel(Panel::Comments)
                        }
                    }
                    if app.netease && app.details_enabled {
                        Spacer
                        if app.panel_open && app.panel == Panel::Details {
                            IconButton(id: phone_details_on, icon: "info.circle.fill", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌曲介绍", "en" => "Song Information" }) => app.toggle_panel(Panel::Details)
                        } else {
                            IconButton(id: phone_details_off, icon: "info.circle", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌曲介绍", "en" => "Song Information" }) => app.toggle_panel(Panel::Details)
                        }
                    }
                    if song.file == "" || song.downloaded {
                        Spacer
                        if song.downloaded {
                            Stack(width: if app.android { 48 } else if app.windows { 38 } else { 32 }, height: if app.android { 48 } else if app.windows { 38 } else { 32 }, align: center, variant: quiet) {
                                Label(title: tr! { "zh-Hans" => "在本地", "en" => "On This Device" }, icon: "folder", display: icon, font_size: 18)
                            }
                        } else {
                            IconButton(id: phone_download, icon: "arrow.down.circle", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain,
                                icon_progress: app.current_download,
                                label: tr! { "zh-Hans" => "下载", "en" => "Download" }) => app.download_current()
                        }
                    }
                }
                Spacer
                // iPhone keeps a popover 19 from each side of the screen and
                // Bern pads it by 16, which leaves 305 on the narrowest, 375 wide.
                Stack(width: if app.android { 48 } else if app.windows { 38 } else { 32 }, height: if app.android { 48 } else if app.windows { 38 } else { 32 }, align: center) {
                    PopoverButton(id: phone_queue, presented: draft.now_queue_open, label: tr! { "zh-Hans" => "播放列表", "en" => "Queue" }, icon: "list.bullet", font_size: 18, prominence: plain) {
                        queue_list(app: app, width: 300.0)
                    }
                }
            }
        }
    }
}

/// The playing song on a phone on its side: the cover, or the lyrics,
/// comments or details in its place, beside the song and its controls.
#[component]
pub fn side_now_playing(
    app: enji::Client,
    #[session] draft: MainDraft,
) -> impl View {
    ui! {
        Stack(appearance: dark) {
            if let Some(song) = app.current {
                Stack(under_bars: true) {
                    Canvas(label: song.name) {
                        Shape(kind: rect, fill: surface.canvas)
                        Shape(kind: rect, fill_from: song.cover)
                    }
                    if !(app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram)) {
                        Image(source: song.cover, fit: cover, blur: 70)
                    }
                    Canvas(label: song.name) {
                        Shape(kind: rect, fill: surface.canvas, opacity: 0.4)
                    }
                }
                Row(gap: 8, padding_x: 12) {
                    Column(gap: 0, width: if app.panel_open { 400 } else { 340 }) {
                        if app.panel_open {
                            match app.panel {
                                Panel::Lyrics => { lyrics(app: app) }
                                Panel::Comments => { comments_panel(app: app) }
                                Panel::Details => { details_panel(app: app) }
                            }
                        } else {
                            Spacer
                            Row {
                                Spacer
                                Stack(nudge_key: app.cover_pulse_strong, nudge_scale: 1.055, nudge_motion: beat) {
                                    Stack(nudge_key: app.cover_pulse, nudge_scale: 1.035, nudge_motion: beat) {
                                        Stack(nudge_key: app.cover_pulse_soft, nudge_scale: 1.018, nudge_motion: beat) {
                                            Image(source: "assets/cover-place.png", width: 280, height: 280, fit: cover, corner: 18)
                                            if song.artwork.url != "" {
                                                Progress
                                            }
                                            Image(source: song.cover, width: 280, height: 280, fit: cover, corner: 18)
                                            Image(source: song.artwork, width: 280, height: 280, fit: cover, corner: 18, glow: 1.05, glow_opacity: 0.22)
                                        }
                                    }
                                }
                                Spacer
                            }
                            Spacer
                        }
                    }
                    Column(gap: 0) {
                        Row(gap: 10, padding_x: 28, padding_y: 8, align: center) {
                            Column(gap: 2, align: leading) {
                                Text(content: song.name, style: headline, lines: 1, font_family: app.track_font)
                                Text(content: song.artists, style: subheadline, emphasis: secondary, lines: 1, font_family: app.track_font)
                            }
                            Spacer
                            like_button(app: app)
                            if app.panel_open && app.panel == Panel::Lyrics {
                                lyric_display_button(app: app)
                            }
                            player_plugin_button(app: app, song: song)
                            IconButton(id: side_close_now, icon: "chevron.down", font_size: 20, prominence: plain, label: tr! { "zh-Hans" => "收起", "en" => "Close" }) => draft.now.set(false)
                        }
                        Spacer
                        phone_controls(app: app, song: song)
                    }
                }
                Watch(value: app.scroll_tick) => draft.line.set(app.scroll_to)
            }
            // Android's Back closes it, as the button beside the song does.
            Shortcut(key: "escape") => draft.now.set(false)
        }
    }
}

/// The playing song filling a phone: the cover large, or in its place the
/// lyrics, comments or details under a small one; the controls below, the
/// switches between them at the bottom.
#[component]
pub fn phone_now_playing(
    app: enji::Client,
    #[session] draft: MainDraft,
) -> impl View {
    ui! {
        Stack(appearance: dark) {
            if let Some(song) = app.current {
                // The cover blurred to the screen's edges, the controls within
                // the status bar and the home indicator.
                Stack(under_bars: true) {
                    Canvas(label: song.name) {
                        Shape(kind: rect, fill: surface.canvas)
                        Shape(kind: rect, fill_from: song.cover)
                    }
                    if !(app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram)) {
                        Image(source: song.cover, fit: cover, blur: 70)
                    }
                    Canvas(label: song.name) {
                        Shape(kind: rect, fill: surface.canvas, opacity: 0.4)
                    }
                }
                Column(gap: 0) {
                    Row(padding_x: 16, padding_y: 4, align: center) {
                        IconButton(id: phone_close_now, icon: "chevron.down", font_size: 20, prominence: plain, label: tr! { "zh-Hans" => "收起", "en" => "Close" }) => draft.now.set(false)
                        Spacer
                        if app.panel_open && app.panel == Panel::Lyrics {
                            lyric_display_button(app: app)
                        }
                        player_plugin_button(app: app, song: song)
                    }
                    if app.panel_open {
                        Row(gap: 12, padding_x: 24, padding_y: 8, align: center) {
                            Button(id: phone_cover, label: tr! { "zh-Hans" => "封面", "en" => "Cover" }, variant: bare) {
                                Image(source: song.cover, width: 52, height: 52, fit: cover, corner: 8)
                            } => app.toggle_panel(app.panel)
                            Column(gap: 2, align: leading) {
                                Text(content: song.name, style: headline, lines: 1, font_family: app.track_font)
                                Text(content: song.artists, style: subheadline, emphasis: secondary, lines: 1, font_family: app.track_font)
                            }
                            Spacer
                            like_button(app: app)
                        }
                        // The rest of the height, between the song and the
                        // controls.
                        match app.panel {
                            Panel::Lyrics => { lyrics(app: app) }
                            Panel::Comments => { comments_panel(app: app) }
                            Panel::Details => { details_panel(app: app) }
                        }
                    } else {
                        // The cover keeps its available size; only the free
                        // space around it changes its distribution.
                        Column(gap: 0, padding_x: 28, align: center) {
                            Spacer
                            // A spinner on the cover's place until a picture of
                            // it comes, the small one first, then the sharp one.
                            // The place is a square picture as the cover is: on
                            // a screen wider than its height leaves, such as the
                            // unfolded iPhone Duo held upright, the cover is
                            // narrower than the column, and so is its place.
                            // The empty canvas spans the column, so both stand
                            // in its middle.
                            // A plugin's pulses give it a nudge each, as strong as they are.
                            Row(gap: 0, align: center) {
                                Spacer
                                Stack(nudge_key: app.cover_pulse_strong, nudge_scale: 1.055, nudge_motion: beat) {
                                    Stack(nudge_key: app.cover_pulse, nudge_scale: 1.035, nudge_motion: beat) {
                                        Stack(nudge_key: app.cover_pulse_soft, nudge_scale: 1.018, nudge_motion: beat) {
                                            Canvas {}
                                            Image(source: "assets/cover-place.png", aspect: 1, fit: cover, corner: 18)
                                            // Only while a picture is coming: a song
                                            // without one keeps the place.
                                            if song.artwork.url != "" {
                                                Progress
                                            }
                                            Image(source: song.cover, aspect: 1, fit: cover, corner: 18)
                                            Image(source: song.artwork, aspect: 1, fit: cover, corner: 18, glow: 1.05, glow_opacity: 0.22)
                                        }
                                    }
                                }
                                Spacer
                            }
                            Spacer
                        }
                        Column(gap: 4, padding_x: 28, align: leading) {
                            Row(gap: 10, align: center) {
                                Text(content: song.name, style: title2, bold: true, lines: 1, font_family: app.track_font)
                                Spacer
                                like_button(app: app)
                            }
                            Text(content: song.artists, style: headline, emphasis: secondary, lines: 1, font_family: app.track_font)
                            song_note(app: app)
                            // Two rows only: the current line and its translation,
                            // or the next line when no translation is shown.
                            // Keep room for readings without stealing a whole
                            // paragraph's height from the cover.
                            if app.cover_lyrics {
                                Column(gap: 2, padding_y: 4, height: 68, align: leading) {
                                    if app.lyric_now != "" {
                                        // Bottom-aligned slots keep both baselines
                                        // steady when readings appear or disappear.
                                        Stack(height: 32, align: bottom_leading) {
                                            if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) {
                                                Text(content: app.lyric_now, style: callout, bold: true, lines: 1, font_family: app.lyric_font)
                                            } else {
                                                Text(content: app.lyric_now, ruby: if app.show_furigana { app.lyric_now_ruby } else { "" }, style: callout, bold: true, lines: 1, lit: app.lyric_lit, lit_path: app.lyric_now_path, lit_clock: app.lyric_clock, lit_since: app.lyric_since, font_family: app.lyric_font)
                                            }
                                        }
                                        Stack(height: 24, align: bottom_leading) {
                                            if app.show_translation && app.lyric_now_translation != "" {
                                                Text(content: app.lyric_now_translation, style: footnote, emphasis: secondary, lines: 1, font_family: app.lyric_font)
                                            } else if app.lyric_next != "" {
                                                if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) {
                                                    Text(content: app.lyric_next, style: footnote, emphasis: tertiary, lines: 1, font_family: app.lyric_font)
                                                } else {
                                                    Text(content: app.lyric_next, ruby: if app.show_furigana { app.lyric_next_ruby } else { "" }, style: footnote, emphasis: tertiary, lines: 1, font_family: app.lyric_font)
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    phone_controls(app: app, song: song)
                }
                Watch(value: app.scroll_tick) => draft.line.set(app.scroll_to)
            }
            // Android's Back closes it, as the button at its top does.
            Shortcut(key: "escape") => draft.now.set(false)
        }
    }
}

/// The playing song over the window: its cover lit under the pointer, the
/// controls under it, and the lyrics beside it standing at the sung line.
#[component]
pub fn now_playing(
    app: enji::Client,
    #[session] draft: MainDraft,
) -> impl View {
    ui! {
        Stack(appearance: dark, under_bars: true) {
            if let Some(song) = app.current {
                // Opaque while a new cover loads, so the page never shows
                // through.
                Canvas(label: song.name) {
                    Shape(kind: rect, fill: surface.canvas)
                    Shape(kind: rect, fill_from: song.cover)
                }
                // Covering the window whatever its shape.
                if !(app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram)) {
                    Image(source: song.cover, fit: cover, blur: 90)
                }
                Canvas(label: song.name) {
                    Shape(kind: rect, fill: surface.canvas, opacity: 0.4)
                }
                // Each part a layer of its own: a layer is as tall as the
                // window, so the lyrics scroll within it. On wide desktop
                // screens the two-column stage caps at 1320pt and stays
                // centered within the full-bleed backdrop.
                Row(gap: if window.large { 72 } else { 48 }, padding_x: if window.large { 64 } else { 48 }, max_width: 1320, align: center) {
                    Column(gap: 18, width: if app.android { 340 } else { 400 }) {
                        // A spinner on the cover's place until a picture of it
                        // comes: the small cover, often loaded already for the
                        // lists and the player bar, then the sharp one over it.
                        // A plugin's pulses give it a nudge each, as strong as they are.
                        Stack(nudge_key: app.cover_pulse_strong, nudge_scale: 1.055, nudge_motion: beat) {
                            Stack(nudge_key: app.cover_pulse, nudge_scale: 1.035, nudge_motion: beat) {
                                Stack(nudge_key: app.cover_pulse_soft, nudge_scale: 1.018, nudge_motion: beat) {
                                    Canvas(width: if app.android { 340 } else { 400 }, height: if app.android { 340 } else { 400 }) {
                                        Shape(kind: rounded, corner: 20, fill: fill.subtle)
                                    }
                                    // Only while a picture is coming: a song without
                                    // one keeps the place.
                                    if song.artwork.url != "" {
                                        Progress
                                    } else {
                                        Image(source: "assets/cover-place.png", width: if app.android { 340 } else { 400 }, height: if app.android { 340 } else { 400 }, fit: cover, corner: 20)
                                    }
                                    Image(source: song.cover, width: if app.android { 340 } else { 400 }, height: if app.android { 340 } else { 400 }, fit: cover, corner: 20)
                                    Image(source: song.artwork, width: if app.android { 340 } else { 400 }, height: if app.android { 340 } else { 400 }, fit: cover, corner: 20, glow: 1.05, glow_opacity: 0.22)
                                }
                            }
                        }
                        Column(gap: 4, align: leading) {
                            Row(gap: 10, align: center) {
                                Text(content: song.name, style: title, lines: 2, font_family: app.track_font)
                                Spacer
                                like_button(app: app)
                            }
                            Text(content: song.artists, style: headline, emphasis: secondary, lines: 1, font_family: app.track_font)
                            song_note(app: app)
                        }
                        now_progress(app: app)
                        Row(gap: 32, align: center) {
                            Spacer
                            IconButton(id: now_previous, icon: "backward.fill", font_size: 24, prominence: plain, label: tr! { "zh-Hans" => "上一首", "en" => "Previous" }) => app.previous_song()
                            if app.playing {
                                IconButton(id: now_pause, icon: "pause.fill", font_size: 40, prominence: plain, label: tr! { "zh-Hans" => "暂停", "en" => "Pause" }) => app.toggle()
                            } else {
                                IconButton(id: now_play, icon: "play.fill", font_size: 40, prominence: plain, label: tr! { "zh-Hans" => "播放", "en" => "Play" }) => app.toggle()
                            }
                            IconButton(id: now_next, icon: "forward.fill", font_size: 24, prominence: plain, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
                            Spacer
                        }
                        // What follows, and what shows beside the cover.
                        Row(gap: if app.android { 0 } else if app.windows { 6 } else { 16 }, height: if app.android { 48 } else if app.windows { 38 } else { 32 }, align: center) {
                            Spacer
                            mode_button(app: app)
                            together_button(app: app)
                            if app.panel == Panel::Lyrics {
                                IconButton(id: lyrics_on, icon: "quote.bubble.fill", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌词", "en" => "Lyrics" }) => app.show_panel(Panel::Lyrics)
                            } else {
                                IconButton(id: lyrics_off, icon: "quote.bubble", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌词", "en" => "Lyrics" }) => app.show_panel(Panel::Lyrics)
                            }
                            if app.current_id > 0 {
                                if app.netease && app.comments_enabled {
                                    if app.panel == Panel::Comments {
                                        IconButton(id: comments_on, icon: "text.bubble.fill", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "评论区", "en" => "Comments" }) => app.show_panel(Panel::Comments)
                                    } else {
                                        IconButton(id: comments_off, icon: "text.bubble", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "评论区", "en" => "Comments" }) => app.show_panel(Panel::Comments)
                                    }
                                }
                                if app.netease && app.details_enabled {
                                    if app.panel == Panel::Details {
                                        IconButton(id: details_on, icon: "info.circle.fill", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌曲介绍", "en" => "Song Information" }) => app.show_panel(Panel::Details)
                                    } else {
                                        IconButton(id: details_off, icon: "info.circle", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "歌曲介绍", "en" => "Song Information" }) => app.show_panel(Panel::Details)
                                    }
                                }
                                if song.file == "" || song.downloaded {
                                    if song.downloaded {
                                        Stack(width: if app.android { 48 } else if app.windows { 38 } else { 32 }, height: if app.android { 48 } else if app.windows { 38 } else { 32 }, align: center, variant: quiet) {
                                            Label(title: tr! { "zh-Hans" => "在本地", "en" => "On This Device" }, icon: "folder", display: icon, font_size: 18)
                                        }
                                    } else {
                                        IconButton(id: now_download, icon: "arrow.down.circle", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain,
                                            icon_progress: app.current_download,
                                            label: tr! { "zh-Hans" => "下载", "en" => "Download" }) => app.download_current()
                                    }
                                }
                            }
                            if app.desktop_lyrics_supported {
                                if app.desktop_lyrics {
                                    IconButton(id: desktop_lyrics_on, icon: "captions.bubble.fill", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "关闭桌面歌词", "en" => "Hide Desktop Lyrics" }) => app.set_desktop_lyrics(false)
                                } else {
                                    IconButton(id: desktop_lyrics_off, icon: "captions.bubble", height: if app.android { 48 } else if app.windows { 38 } else { 32 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "桌面歌词", "en" => "Desktop Lyrics" }) => app.set_desktop_lyrics(true)
                                }
                            }
                            Stack(width: if app.android { 48 } else if app.windows { 38 } else { 32 }, height: if app.android { 48 } else if app.windows { 38 } else { 32 }, align: center) {
                                PopoverButton(id: now_queue, presented: draft.now_queue_open, label: tr! { "zh-Hans" => "播放列表", "en" => "Queue" }, icon: "list.bullet", font_size: 18, prominence: plain) {
                                    queue_list(app: app, width: 380.0)
                                }
                            }
                            Spacer
                        }
                    }
                    // All the width beside the cover, whatever the lines,
                    // which wrap in it, so the cover never moves; as tall as
                    // the window, so lines leave it only at its edges.
                    Column(gap: 0) {
                        Row(gap: 0) { Spacer }
                        match app.panel {
                            Panel::Lyrics => { lyrics(app: app) }
                            Panel::Comments => { comments_panel(app: app) }
                            Panel::Details => { details_panel(app: app) }
                        }
                    }
                }
                // Clear of the window's own buttons, which stay over the layer,
                // and on iOS of the status bar (see `Row.close_now`).
                Column(gap: 0) {
                    Row(variant: close_now, padding_x: 24, padding_y: 18) {
                        Spacer
                        if app.panel == Panel::Lyrics {
                            lyric_display_button(app: app)
                        }
                        player_plugin_button(app: app, song: song)
                        IconButton(id: close_now, icon: "chevron.down", font_size: 20, prominence: plain, label: tr! { "zh-Hans" => "收起", "en" => "Close" }) => draft.now.set(false)
                    }
                    Spacer
                }
                Watch(value: app.scroll_tick) => draft.line.set(app.scroll_to)
                Shortcut(key: "escape") => draft.now.set(false)
                Shortcut(key: "cmd+=", enabled: app.panel == Panel::Lyrics) => app.step_lyric_size(true)
                Shortcut(key: "cmd+-", enabled: app.panel == Panel::Lyrics) => app.step_lyric_size(false)
                Shortcut(key: "cmd+0", enabled: app.panel == Panel::Lyrics) => app.set_lyric_size(LyricSize::Standard)
            }
        }
    }
}

#[component]
pub fn lyric_display_button(
    app: enji::Client,
    #[session] draft: MainDraft,
) -> impl View {
    ui! {
        PopoverButton(
            id: now_lyric_display,
            presented: draft.lyric_display_open,
            label: tr! { "zh-Hans" => "歌词显示", "en" => "Lyrics Display" },
            icon: "textformat.size",
            font_size: 18,
            prominence: plain,
        ) {
            lyric_display_popover(app: app)
        }
    }
}

#[component]
pub fn lyric_display_popover(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 12, padding: 14, width: 276) {
            Picker(
                id: now_lyric_size,
                label: tr! { "zh-Hans" => "歌词字号", "en" => "Lyric Size" },
                label_hidden: true,
                selected: app.lyric_size,
                style: segmented,
            ) => app.set_lyric_size(app.lyric_size)
            Picker(
                id: now_lyric_align,
                label: tr! { "zh-Hans" => "歌词对齐", "en" => "Lyric Alignment" },
                label_hidden: true,
                selected: app.lyric_align,
                style: segmented,
            ) => app.set_lyric_align(app.lyric_align)
        }
    }
}

#[component]
pub fn lyric_line_button(app: enji::Client, line: LyricLine) -> impl View {
    ui! {
        Button(id: lyric, label: line.text, variant: lyric) {
            if window.watch || app.lyric_align == LyricAlign::Leading {
                Column(
                    gap: 4,
                    padding_x: if window.watch { 10 } else { 14 },
                    padding_y: if window.watch { 7 } else { app.lyric_metrics.padding_y },
                    align: leading,
                    blur: if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) { 0.0 } else { line.blur },
                    animate: smooth,
                ) {
                    if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) {
                        if line.current {
                            Text(content: line.text, style: title2, font_size: if window.watch { 19 } else if window.compact { app.lyric_metrics.compact_current } else { app.lyric_metrics.desktop_current }, bold: true, align: leading, font_family: app.lyric_font)
                        } else {
                            Text(content: line.text, style: title2, font_size: if window.watch { 14 } else if window.compact { app.lyric_metrics.compact_other } else { app.lyric_metrics.desktop_other }, emphasis: secondary, align: leading, font_family: app.lyric_font)
                        }
                    } else {
                        Text(content: line.text, ruby: if app.show_furigana { line.ruby } else { "" }, lit: if line.current { app.lyric_lit } else { -1.0 }, lit_path: line.word_path, lit_clock: app.lyric_clock, lit_since: app.lyric_since, style: title2, font_size: if window.watch && line.current { 19 } else if window.watch { 14 } else if line.current && window.compact { app.lyric_metrics.compact_current } else if line.current { app.lyric_metrics.desktop_current } else if window.compact { app.lyric_metrics.compact_other } else { app.lyric_metrics.desktop_other }, bold: line.current, align: leading, animate: smooth, font_family: app.lyric_font)
                    }
                    if line.translated && app.show_translation {
                        Text(content: line.translation, font_size: if window.watch { 12 } else if window.compact { app.lyric_metrics.compact_tr } else if line.current { app.lyric_metrics.desktop_tr_current } else { app.lyric_metrics.desktop_tr_other }, emphasis: secondary, align: leading, animate: smooth, font_family: app.lyric_font)
                    }
                }
            } else if app.lyric_align == LyricAlign::Center {
                Column(
                    gap: 4,
                    padding_x: 14,
                    padding_y: app.lyric_metrics.padding_y,
                    align: center,
                    blur: if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) { 0.0 } else { line.blur },
                    animate: smooth,
                ) {
                    if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) {
                        if line.current {
                            Text(content: line.text, style: title2, font_size: if window.compact { app.lyric_metrics.compact_current } else { app.lyric_metrics.desktop_current }, bold: true, align: center, font_family: app.lyric_font)
                        } else {
                            Text(content: line.text, style: title2, font_size: if window.compact { app.lyric_metrics.compact_other } else { app.lyric_metrics.desktop_other }, emphasis: secondary, align: center, font_family: app.lyric_font)
                        }
                    } else {
                        Text(content: line.text, ruby: if app.show_furigana { line.ruby } else { "" }, lit: if line.current { app.lyric_lit } else { -1.0 }, lit_path: line.word_path, lit_clock: app.lyric_clock, lit_since: app.lyric_since, style: title2, font_size: if line.current && window.compact { app.lyric_metrics.compact_current } else if line.current { app.lyric_metrics.desktop_current } else if window.compact { app.lyric_metrics.compact_other } else { app.lyric_metrics.desktop_other }, bold: line.current, align: center, animate: smooth, font_family: app.lyric_font)
                    }
                    if line.translated && app.show_translation {
                        Text(content: line.translation, font_size: if window.compact { app.lyric_metrics.compact_tr } else if line.current { app.lyric_metrics.desktop_tr_current } else { app.lyric_metrics.desktop_tr_other }, emphasis: secondary, align: center, animate: smooth, font_family: app.lyric_font)
                    }
                }
            } else {
                Column(
                    gap: 4,
                    padding_x: 14,
                    padding_y: app.lyric_metrics.padding_y,
                    align: trailing,
                    blur: if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) { 0.0 } else { line.blur },
                    animate: smooth,
                ) {
                    if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) {
                        if line.current {
                            Text(content: line.text, style: title2, font_size: if window.compact { app.lyric_metrics.compact_current } else { app.lyric_metrics.desktop_current }, bold: true, align: trailing, font_family: app.lyric_font)
                        } else {
                            Text(content: line.text, style: title2, font_size: if window.compact { app.lyric_metrics.compact_other } else { app.lyric_metrics.desktop_other }, emphasis: secondary, align: trailing, font_family: app.lyric_font)
                        }
                    } else {
                        Text(content: line.text, ruby: if app.show_furigana { line.ruby } else { "" }, lit: if line.current { app.lyric_lit } else { -1.0 }, lit_path: line.word_path, lit_clock: app.lyric_clock, lit_since: app.lyric_since, style: title2, font_size: if line.current && window.compact { app.lyric_metrics.compact_current } else if line.current { app.lyric_metrics.desktop_current } else if window.compact { app.lyric_metrics.compact_other } else { app.lyric_metrics.desktop_other }, bold: line.current, align: trailing, animate: smooth, font_family: app.lyric_font)
                    }
                    if line.translated && app.show_translation {
                        Text(content: line.translation, font_size: if window.compact { app.lyric_metrics.compact_tr } else if line.current { app.lyric_metrics.desktop_tr_current } else { app.lyric_metrics.desktop_tr_other }, emphasis: secondary, align: trailing, animate: smooth, font_family: app.lyric_font)
                    }
                }
            }
        } => app.seek_line(line.key)
    }
}

/// The lyrics with the sung line a third of the way down, larger and bold,
/// or as near as the first and last lines let it. Beside it the lines are a
/// little blurred, towards the edges more; scrolled by hand, none is, until
/// the engine brings them back.
#[component]
pub fn lyrics(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        if app.has_lyrics {
            ScrollView(position: draft.line, anchor: 0.35, browsing: draft.browsing, indicators: hidden) {
                if window.watch || app.lyric_align == LyricAlign::Leading {
                    Column(gap: 4, align: leading, padding_x: if window.watch { 12 } else if window.compact { 10 } else { 0 }, padding_y: if window.watch { 16 } else if window.compact { 40 } else { 88 }) {
                        Row(gap: 0) { Spacer }
                        ForEach(items: app.lyrics, key: key) |line| {
                            lyric_line_button(app: app, line: line)
                        }
                        // Room under the last lines, so they too can come up to
                        // the sung line's place.
                        Column(height: if window.watch { 124 } else { 460 }) {
                            Spacer
                        }
                    }
                } else if app.lyric_align == LyricAlign::Center {
                    Column(gap: 4, align: center, padding_x: if window.compact { 10 } else { 0 }, padding_y: if window.compact { 40 } else { 88 }) {
                        Row(gap: 0) { Spacer }
                        ForEach(items: app.lyrics, key: key) |line| {
                            lyric_line_button(app: app, line: line)
                        }
                        Column(height: 460) {
                            Spacer
                        }
                    }
                } else {
                    Column(gap: 4, align: trailing, padding_x: if window.compact { 10 } else { 0 }, padding_y: if window.compact { 40 } else { 88 }) {
                        Row(gap: 0) { Spacer }
                        ForEach(items: app.lyrics, key: key) |line| {
                            lyric_line_button(app: app, line: line)
                        }
                        Column(height: 460) {
                            Spacer
                        }
                    }
                }
            }
            Watch(value: draft.browsing) => app.browse_lyrics(draft.browsing)
        } else if app.buffering {
            Column(gap: 0, padding_y: if window.watch { 24 } else { 88 }) {
                Row(gap: 0) {
                    loading_lines()
                    Spacer
                }
                Spacer
            }
        } else {
            // As wide as the lyrics would be, so the cover beside it stays
            // where it is.
            Column(gap: 0, padding_y: if window.watch { 24 } else { 88 }) {
                Row(gap: 0) {
                    if !window.watch && app.lyric_align != LyricAlign::Leading {
                        Spacer
                    }
                    Column(gap: 4, padding_x: 14, padding_y: 10) {
                        Text(content: tr! { "zh-Hans" => "暂无歌词", "en" => "No Lyrics" }, style: title2, font_size: if window.watch { 16 } else if window.compact { app.lyric_metrics.compact_current } else { app.lyric_metrics.desktop_current }, bold: true)
                    }
                    if window.watch || app.lyric_align != LyricAlign::Trailing {
                        Spacer
                    }
                }
                Spacer
            }
        }
    }
}

/// Where the lines will be while the song loads: bars as the lyrics are at
/// a song's start, the first the sung one, rising in turn.
#[component]
pub fn loading_lines() -> impl View {
    ui! {
        Column(gap: 4, padding_x: 14, stagger: 0.06) {
            Column(padding_y: 14, align: leading, appear: rise) {
                Skeleton(fraction: 0.78, max_width: 380, height: 24, shape: capsule, opacity: 0.5)
            }
            Column(padding_y: 14, align: leading, appear: rise) {
                Skeleton(fraction: 0.92, max_width: 390, height: 18, shape: capsule, opacity: 0.24)
            }
            Column(padding_y: 14, align: leading, appear: rise) {
                Skeleton(fraction: 0.64, max_width: 390, height: 18, shape: capsule, opacity: 0.24)
            }
            Column(padding_y: 14, align: leading, appear: rise) {
                Skeleton(fraction: 0.84, max_width: 390, height: 18, shape: capsule, opacity: 0.24)
            }
            Column(padding_y: 14, align: leading, appear: rise) {
                Skeleton(fraction: 0.72, max_width: 390, height: 18, shape: capsule, opacity: 0.16)
            }
            Column(padding_y: 14, align: leading, appear: rise) {
                Skeleton(fraction: 0.90, max_width: 390, height: 18, shape: capsule, opacity: 0.16)
            }
            Column(padding_y: 14, align: leading, appear: rise) {
                Skeleton(fraction: 0.58, max_width: 390, height: 18, shape: capsule, opacity: 0.16)
            }
        }
    }
}

/// The heart of the playing song, for an account.
#[component]
pub fn like_button(app: enji::Client) -> impl View {
    ui! {
        if app.login == Login::In && app.current_id > 0 {
            if window.watch {
                watch_like_button(app: app)
            } else if app.current_liked {
                IconButton(id: unlike, icon: "heart.fill", prominence: plain, label: tr! { "zh-Hans" => "取消喜欢", "en" => "Unlike" }, nudge: app.current_liked) => app.toggle_like()
            } else {
                IconButton(id: like, icon: "heart", prominence: plain, label: tr! { "zh-Hans" => "喜欢", "en" => "Like" }) => app.toggle_like()
            }
        }
    }
}

#[component]
pub fn watch_like_button(app: enji::Client) -> impl View {
    ui! {
        if app.current_liked {
            IconButton(id: unlike, icon: "heart.fill", height: 48, font_size: 21, prominence: plain, label: tr! { "zh-Hans" => "取消喜欢", "en" => "Unlike" }, nudge: app.current_liked) => app.toggle_like()
        } else {
            IconButton(id: like, icon: "heart", height: 48, font_size: 21, prominence: plain, label: tr! { "zh-Hans" => "喜欢", "en" => "Like" }) => app.toggle_like()
        }
    }
}

/// What arrives once the song has loaded, under its artists. Its place is
/// there from the start, so nothing around it moves.
#[component]
pub fn song_note(app: enji::Client) -> impl View {
    ui! {
        Column(height: 18, align: leading) {
            if app.preview {
                Text(content: tr! { "zh-Hans" => "试听片段 · 完整版需要黑胶会员", "en" => "Preview · the full song is for members" }, style: caption, color: accent, lines: 1)
            } else if app.show_format && app.format != "" {
                Text(content: app.format, style: caption, emphasis: tertiary, lines: 1)
            }
        }
    }
}

/// Repeat all, repeat one or shuffle; a press goes to the next.
#[component]
pub fn mode_button(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_mode_button(app: app)
        } else if app.fm {
            IconButton(id: fm_dislike, icon: "trash", height: if app.android { 48 } else if app.windows { 36 } else { 32 }, font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "不喜欢", "en" => "Dislike" }) => app.fm_dislike()
        } else {
            mode_choice(app: app)
        }
    }
}

#[component]
pub fn watch_mode_button(app: enji::Client) -> impl View {
    ui! {
        if app.fm {
            IconButton(id: fm_dislike, icon: "trash", height: 48, font_size: 21, prominence: plain, label: tr! { "zh-Hans" => "不喜欢", "en" => "Dislike" }) => app.fm_dislike()
        } else {
            match app.mode {
                PlayMode::RepeatAll => {
                    IconButton(id: repeat_all, icon: "repeat", height: 48, font_size: 21, prominence: plain, label: tr! { "zh-Hans" => "列表循环", "en" => "Repeat All" }) => app.next_mode()
                }
                PlayMode::RepeatOne => {
                    IconButton(id: repeat_one, icon: "repeat.1", height: 48, font_size: 21, prominence: plain, label: tr! { "zh-Hans" => "单曲循环", "en" => "Repeat One" }) => app.next_mode()
                }
                PlayMode::Shuffle => {
                    IconButton(id: shuffle, icon: "shuffle", height: 48, font_size: 21, prominence: plain, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }) => app.next_mode()
                }
                PlayMode::Heart => {
                    Stack(variant: tint) {
                        IconButton(id: heart, icon: "heart.fill", height: 48, font_size: 21, prominence: plain, label: tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" }) => app.next_mode()
                    }
                }
            }
        }
    }
}

/// What plays after the song, and the way to change that.
#[component]
pub fn mode_choice(app: enji::Client) -> impl View {
    ui! {
        match app.mode {
            PlayMode::RepeatAll => {
                IconButton(id: repeat_all, icon: "repeat", height: if app.android { 48 } else if app.windows { 36 } else { 32 }, font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "列表循环", "en" => "Repeat All" }) => app.next_mode()
            }
            PlayMode::RepeatOne => {
                IconButton(id: repeat_one, icon: "repeat.1", height: if app.android { 48 } else if app.windows { 36 } else { 32 }, font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "单曲循环", "en" => "Repeat One" }) => app.next_mode()
            }
            PlayMode::Shuffle => {
                IconButton(id: shuffle, icon: "shuffle", height: if app.android { 48 } else if app.windows { 36 } else { 32 }, font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }) => app.next_mode()
            }
            PlayMode::Heart => {
                Stack(variant: tint) {
                    IconButton(id: heart, icon: "heart.fill", height: if app.android { 48 } else if app.windows { 36 } else { 32 }, font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" }) => app.next_mode()
                }
            }
        }
    }
}

/// The play mode on a TV: a control as large as those beside it.
#[component]
pub fn tv_mode_button(app: enji::Client) -> impl View {
    ui! {
        if app.fm {
            IconButton(id: tv_fm_dislike, icon: "trash", font_size: 30, height: 84, label: tr! { "zh-Hans" => "不喜欢", "en" => "Dislike" }) => app.fm_dislike()
        } else {
            tv_mode_choice(app: app)
        }
    }
}

/// What plays after the song on a TV, and the way to change that.
#[component]
pub fn tv_mode_choice(app: enji::Client) -> impl View {
    ui! {
        match app.mode {
            PlayMode::RepeatAll => {
                IconButton(id: tv_repeat_all, icon: "repeat", font_size: 30, height: 84, label: tr! { "zh-Hans" => "列表循环", "en" => "Repeat All" }) => app.next_mode()
            }
            PlayMode::RepeatOne => {
                IconButton(id: tv_repeat_one, icon: "repeat.1", font_size: 30, height: 84, label: tr! { "zh-Hans" => "单曲循环", "en" => "Repeat One" }) => app.next_mode()
            }
            PlayMode::Shuffle => {
                IconButton(id: tv_shuffle, icon: "shuffle", font_size: 30, height: 84, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }) => app.next_mode()
            }
            PlayMode::Heart => {
                Stack(variant: tint) {
                    IconButton(id: tv_heart, icon: "heart.fill", font_size: 30, height: 84, label: tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" }) => app.next_mode()
                }
            }
        }
    }
}

/// The same on a TV that counts half as many points across, as Android TV.
#[component]
pub fn tv_small_mode_button(app: enji::Client) -> impl View {
    ui! {
        if app.fm {
            IconButton(id: tv_fm_dislike_small, icon: "trash", font_size: 18, height: 44, label: tr! { "zh-Hans" => "不喜欢", "en" => "Dislike" }) => app.fm_dislike()
        } else {
            tv_small_mode_choice(app: app)
        }
    }
}

/// What plays after the song on a smaller TV, and the way to change that.
#[component]
pub fn tv_small_mode_choice(app: enji::Client) -> impl View {
    ui! {
        match app.mode {
            PlayMode::RepeatAll => {
                IconButton(id: tv_repeat_all_small, icon: "repeat", font_size: 18, height: 44, label: tr! { "zh-Hans" => "列表循环", "en" => "Repeat All" }) => app.next_mode()
            }
            PlayMode::RepeatOne => {
                IconButton(id: tv_repeat_one_small, icon: "repeat.1", font_size: 18, height: 44, label: tr! { "zh-Hans" => "单曲循环", "en" => "Repeat One" }) => app.next_mode()
            }
            PlayMode::Shuffle => {
                IconButton(id: tv_shuffle_small, icon: "shuffle", font_size: 18, height: 44, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }) => app.next_mode()
            }
            PlayMode::Heart => {
                Stack(variant: tint) {
                    IconButton(id: tv_heart_small, icon: "heart.fill", font_size: 18, height: 44, label: tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" }) => app.next_mode()
                }
            }
        }
    }
}

/// What a TV's remote plays with, the same size all along.
#[component]
pub fn tv_controls(app: enji::Client) -> impl View {
    ui! {
        Row(gap: 16, align: center) {
            tv_mode_button(app: app)
            IconButton(id: tv_previous, icon: "backward.end.fill", font_size: 30, height: 84, label: tr! { "zh-Hans" => "上一首", "en" => "Previous" }) => app.previous_song()
            if app.playing {
                IconButton(id: tv_pause, icon: "pause.fill", font_size: 30, height: 84, label: tr! { "zh-Hans" => "暂停", "en" => "Pause" }, default_focus: true) => app.toggle()
            } else {
                IconButton(id: tv_play, icon: "play.fill", font_size: 30, height: 84, label: tr! { "zh-Hans" => "播放", "en" => "Play" }, default_focus: true) => app.toggle()
            }
            IconButton(id: tv_next, icon: "forward.end.fill", font_size: 30, height: 84, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
            if app.login == Login::In {
                if app.current_liked {
                    Stack(variant: tint) {
                        IconButton(id: tv_unlike, icon: "heart.fill", font_size: 30, height: 84, label: tr! { "zh-Hans" => "取消喜欢", "en" => "Unlike" }) => app.toggle_like()
                    }
                } else {
                    IconButton(id: tv_like, icon: "heart", font_size: 30, height: 84, label: tr! { "zh-Hans" => "喜欢", "en" => "Like" }) => app.toggle_like()
                }
                if app.together {
                    IconButton(id: tv_together, icon: "headphones", font_size: 30, height: 84, label: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" }) => app.open_together()
                }
            }
        }
    }
}

#[component]
pub fn tv_small_controls(app: enji::Client) -> impl View {
    ui! {
        Row(gap: 8, align: center) {
            tv_small_mode_button(app: app)
            IconButton(id: tv_previous_small, icon: "backward.end.fill", font_size: 18, height: 44, label: tr! { "zh-Hans" => "上一首", "en" => "Previous" }) => app.previous_song()
            if app.playing {
                IconButton(id: tv_pause_small, icon: "pause.fill", font_size: 18, height: 44, label: tr! { "zh-Hans" => "暂停", "en" => "Pause" }, default_focus: true) => app.toggle()
            } else {
                IconButton(id: tv_play_small, icon: "play.fill", font_size: 18, height: 44, label: tr! { "zh-Hans" => "播放", "en" => "Play" }, default_focus: true) => app.toggle()
            }
            IconButton(id: tv_next_small, icon: "forward.end.fill", font_size: 18, height: 44, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
            if app.login == Login::In {
                if app.current_liked {
                    Stack(variant: tint) {
                        IconButton(id: tv_unlike_small, icon: "heart.fill", font_size: 18, height: 44, label: tr! { "zh-Hans" => "取消喜欢", "en" => "Unlike" }) => app.toggle_like()
                    }
                } else {
                    IconButton(id: tv_like_small, icon: "heart", font_size: 18, height: 44, label: tr! { "zh-Hans" => "喜欢", "en" => "Like" }) => app.toggle_like()
                }
                if app.together {
                    IconButton(id: tv_together_small, icon: "headphones", font_size: 18, height: 44, label: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" }) => app.open_together()
                }
            }
        }
    }
}

/// The playing song on a TV, as a music app stands there: the cover, what
/// plays, where it is and the controls down one side, and the lyrics large
/// on the other, for reading across the room. Android TV counts 960×540 dp
/// (`window.short`) where Apple TV counts 1920×1080 pt.
#[component]
pub fn tv_now_playing(
    app: enji::Client,
) -> impl View {
    ui! {
        if let Some(song) = app.current {
            Row(gap: if window.short { 48 } else { 112 }, padding_x: if window.short { 32 } else { 120 }, padding_y: 12, align: center) {
                Column(gap: if window.short { 8 } else { 18 }, width: if window.short { 330 } else { 620 }, align: leading) {
                    Stack(nudge_key: app.cover_pulse_strong, nudge_scale: 1.055, nudge_motion: beat) {
                        Stack(nudge_key: app.cover_pulse, nudge_scale: 1.035, nudge_motion: beat) {
                            Stack(nudge_key: app.cover_pulse_soft, nudge_scale: 1.018, nudge_motion: beat) {
                                Image(source: song.artwork, width: if window.short { 260 } else { 500 }, height: if window.short { 260 } else { 500 }, fit: cover, corner: if window.short { 12 } else { 20 }, label: song.name)
                            }
                        }
                    }
                    Row(gap: 8, align: center) {
                        Column(gap: 2, align: leading) {
                            Text(content: song.name, style: title3, bold: true, lines: 1, font_family: app.track_font)
                            Text(content: song.artists, style: callout, emphasis: secondary, lines: 1, font_family: app.track_font)
                        }
                        Spacer
                        player_plugin_button(app: app, song: song)
                    }
                    tv_progress(app: app)
                    if window.short {
                        tv_small_controls(app: app)
                    } else {
                        tv_controls(app: app)
                    }
                }
                Column(gap: if window.short { 14 } else { 30 }, align: leading) {
                    ForEach(items: app.lyrics_near, key: key) |line| {
                        if line.current {
                            Column(gap: 8, align: leading) {
                                if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) {
                                    Text(content: line.text, style: large_title, bold: true, lines: 2, font_family: app.lyric_font)
                                } else {
                                    Text(content: line.text, ruby: if app.show_furigana { line.ruby } else { "" }, style: large_title, bold: true, lines: 2, lit: app.lyric_lit, lit_path: line.word_path, lit_clock: app.lyric_clock, lit_since: app.lyric_since, font_family: app.lyric_font)
                                }
                                if line.translation != "" {
                                    Text(content: line.translation, style: title3, emphasis: secondary, lines: 2, font_family: app.lyric_font)
                                }
                            }
                        } else {
                            if app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram) {
                                Text(content: line.text, style: title2, emphasis: tertiary, lines: 1, font_family: app.lyric_font)
                            } else {
                                Text(content: line.text, ruby: if app.show_furigana { line.ruby } else { "" }, style: title2, emphasis: tertiary, lines: 1, font_family: app.lyric_font)
                            }
                        }
                    }
                }
                Spacer
            }
        } else {
            Column(align: center, padding_y: if window.short { 160 } else { 240 }) {
                Text(content: tr! { "zh-Hans" => "还没有在播放的歌", "en" => "Nothing is playing" }, emphasis: secondary)
            }
        }
    }
}

/// The playing song on a watch: pure black for the OLED panel, the full
/// song title at top and large transport in the middle. The Crown adjusts
/// local volume by default. Tap the time to scrub the song instead.
#[component]
pub fn watch_now_playing(
    app: enji::Client,
    #[session] draft: MainDraft,
) -> impl View {
    ui! {
        Stack(variant: watch_black, appearance: dark) {
            if let Some(song) = app.current {
                if draft.now_queue_open {
                    Column(gap: 2) {
                        Button(id: close_watch_queue, label: tr! { "zh-Hans" => "返回播放", "en" => "Now Playing" }, icon: "chevron.left", height: 44, shape: capsule) => draft.now_queue_open.set(false)
                        ScrollView(restore_key: "watch_queue") { watch_queue_list(app: app) }
                    }
                } else {
                    NativeView(id: watch_scrub, label: tr! { "zh-Hans" => "正在播放", "en" => "Now Playing" }, swiftui: "scrub.swiftui.swift") {
                        NativeText(name: title, content: song.name)
                        NativeText(name: artist, content: song.artists)
                        NativeText(name: elapsed, content: app.elapsed)
                        NativeText(name: total, content: app.total)
                        NativeValue(name: track, value: app.current_id)
                        NativeValue(name: seconds, value: song.seconds)
                        NativeValue(name: playing, value: app.playing)
                        NativeValue(name: buffering, value: app.buffering)
                        NativeValue(name: liked, value: app.current_liked)
                        NativeText(name: cancel_loading, content: tr! { "zh-Hans" => "停止加载", "en" => "Cancel Loading" })
                        NativeText(name: unlike, content: tr! { "zh-Hans" => "取消喜欢", "en" => "Unlike" })
                        NativeAction(id: like, label: tr! { "zh-Hans" => "喜欢", "en" => "Like" }) => app.toggle_like()
                        NativeValue(name: shuffled, value: app.mode == PlayMode::Shuffle)
                        NativeAction(id: show_clock, label: tr! { "zh-Hans" => "显示播放时间", "en" => "Show elapsed time" }) => app.watch_clock(true)
                        NativeAction(id: hide_clock, label: tr! { "zh-Hans" => "隐藏播放时间", "en" => "Hide elapsed time" }) => app.watch_clock(false)
                        NativeAction(id: previous, label: tr! { "zh-Hans" => "上一首", "en" => "Previous" }) => app.previous_song()
                        NativeAction(id: toggle, label: tr! { "zh-Hans" => "播放或暂停", "en" => "Play or pause" }) => app.toggle()
                        NativeAction(id: next, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
                        NativeAction(id: shuffle, label: tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" }) => app.set_mode(PlayMode::Shuffle)
                        NativeAction(id: repeat_all, label: tr! { "zh-Hans" => "列表循环", "en" => "Repeat All" }) => app.set_mode(PlayMode::RepeatAll)
                        NativeAction(id: queue, label: tr! { "zh-Hans" => "歌曲列表", "en" => "Queue" }) => draft.now_queue_open.set(true)
                        NativeNumber(id: progress, label: tr! { "zh-Hans" => "播放进度", "en" => "Progress" }, current: app.progress, min: 0, max: 1) => app.seek(app.progress)
                        Fallback {
                            Text(content: song.name, style: headline)
                            Button(id: fallback_play, label: tr! { "zh-Hans" => "播放或暂停", "en" => "Play or pause" }) => app.toggle()
                        }
                    }
                }
            } else {
                Column(align: center, padding_x: 20) {
                    Spacer
                    Text(content: tr! { "zh-Hans" => "还没有在播放的歌", "en" => "Nothing is playing" }, style: callout, emphasis: secondary)
                    Spacer
                }
            }
        }
    }
}

/// The queue in a watch popover dialog: each song as a single-column row.
#[component]
pub fn watch_queue_list(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 6) {
            Text(content: tr! { "zh-Hans" => "播放列表", "en" => "Queue" }, style: headline)
            clear_play_next_button(app: app)
            ForEach(items: app.queue, key: index) |song| {
                queue_song_row(app: app, song: song)
            }
        }
    }
}

/// NetEase's annual report uses a mobile browsing environment. A native
/// close button stays reachable even when the remote page cannot load.
#[component]
pub fn report_dialog(app: enji::Client) -> impl View {
    ui! {
        Modal(width: 430, height: 720) {
            Column(gap: 0) {
                Row(padding: 8) {
                    Spacer
                    IconButton(id: close_report, icon: "xmark", prominence: plain, label: tr! { "zh-Hans" => "关闭", "en" => "Close" }) => app.close_report()
                }
                WebPage(url: app.report_url, cookies_file: app.cookie_file, cookie_domain: app.cookie_domain, user_agent: app.report_agent, content_mode: mobile, close_on: app.report_close, label: tr! { "zh-Hans" => "年度听歌报告", "en" => "Annual Report" }) => app.close_report()
            }
            Shortcut(key: "escape") => app.close_report()
        }
    }
}

/// Listening together, in the accent while in a room.
#[component]
pub fn together_button(app: enji::Client) -> impl View {
    ui! {
        if app.together && app.login == Login::In {
            if app.together_room != "" {
                Stack(variant: tint) {
                    IconButton(id: in_together, icon: "headphones", height: if app.android { 48 } else if app.windows { 36 } else { 32 }, font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "一起听中", "en" => "Listening Together" }) => app.open_together()
                }
            } else {
                IconButton(id: open_together, icon: "headphones", height: if app.android { 48 } else if app.windows { 36 } else { 32 }, font_size: 16, prominence: plain, label: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" }) => app.open_together()
            }
        }
    }
}

/// Starting a room or joining one, and who is in it.
#[component]
pub fn together_dialog(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_together_dialog(app: app)
        } else {
            together_sheet(app: app)
        }
    }
}

#[component]
pub fn together_sheet(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Modal(width: if window.tv { 860 } else { 420 }) {
            Column(gap: 16, padding: 22) {
                Text(content: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" }, style: title3, bold: true)
                if app.together_room != "" {
                    Row(gap: 12, align: center) {
                        ForEach(items: app.together_users, key: id) |user| {
                            Column(gap: 6, align: center) {
                                Image(source: user.avatar, width: 52, height: 52, fit: cover, corner: 26, label: user.name)
                                Text(content: user.name, style: caption, lines: 1)
                            }
                        }
                    }
                    if app.together_struggling {
                        Text(content: tr! { "zh-Hans" => "连接中断，正在重试", "en" => "Reconnecting" }, style: callout, emphasis: secondary)
                    } else if app.together_alone {
                        Text(content: tr! { "zh-Hans" => "把邀请链接发给对方，在网易云音乐里打开就能加入", "en" => "Send the link: it opens in NetEase Cloud Music" }, style: callout, emphasis: secondary)
                    }
                    Row(gap: 10) {
                        Button(id: copy_together_link, label: tr! { "zh-Hans" => "复制邀请链接", "en" => "Copy Invite Link" }, icon: "link") => app.copy_together_link()
                        Spacer
                        Button(id: leave_together, label: tr! { "zh-Hans" => "退出", "en" => "Leave" }, role: destructive) => app.leave_together()
                    }
                } else {
                    Button(id: create_together, label: tr! { "zh-Hans" => "创建房间", "en" => "Start a Room" }, prominence: prominent, enabled: !app.together_busy) => app.create_together()
                    Row(gap: 10, align: center) {
                        TextInput(id: together_link, label: tr! { "zh-Hans" => "邀请链接", "en" => "Invite Link" }, label_hidden: true, value: draft.together_link, prompt: tr! { "zh-Hans" => "粘贴邀请链接", "en" => "Paste an invite link" })
                        Button(id: join_together, label: tr! { "zh-Hans" => "加入", "en" => "Join" }, enabled: draft.together_link != "" && !app.together_busy, clears: draft.together_link) => app.join_together(draft.together_link)
                    }
                }
                Row(gap: 10) {
                    Spacer
                    Button(id: close_together, label: tr! { "zh-Hans" => "完成", "en" => "Done" }) => app.close_together()
                }
            }
            Shortcut(key: "escape") => app.close_together()
        }
    }
}

#[component]
pub fn watch_together_dialog(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Modal(width: 220) {
            ScrollView {
                Column(gap: 10, variant: watch_modal) {
                    Text(content: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" }, style: headline, bold: true)
                    if app.together_room != "" {
                        ForEach(items: app.together_users, key: id) |user| {
                            Row(gap: 8, align: center) {
                                Image(source: user.avatar, width: 32, height: 32, fit: cover, corner: 16, label: user.name)
                                Text(content: user.name, style: callout, lines: 1)
                            }
                        }
                        if app.together_struggling {
                            Text(content: tr! { "zh-Hans" => "连接中断，正在重试", "en" => "Reconnecting" }, style: caption, emphasis: secondary)
                        }
                        Button(id: leave_together, label: tr! { "zh-Hans" => "退出", "en" => "Leave" }, role: destructive, width: fill) => app.leave_together()
                    } else {
                        Button(id: create_together, label: tr! { "zh-Hans" => "创建房间", "en" => "Start a Room" }, prominence: prominent, width: fill, enabled: !app.together_busy) => app.create_together()
                        TextInput(id: together_link, label: tr! { "zh-Hans" => "邀请链接", "en" => "Invite Link" }, label_hidden: true, value: draft.together_link, prompt: tr! { "zh-Hans" => "粘贴邀请链接", "en" => "Paste an invite link" })
                        Button(id: join_together, label: tr! { "zh-Hans" => "加入", "en" => "Join" }, width: fill, enabled: draft.together_link != "" && !app.together_busy, clears: draft.together_link) => app.join_together(draft.together_link)
                    }
                    Button(id: close_together, label: tr! { "zh-Hans" => "完成", "en" => "Done" }, width: fill) => app.close_together()
                }
            }
            Shortcut(key: "escape") => app.close_together()
        }
    }
}

/// The songs played in turn, the playing one bold; a press plays one.
#[component]
pub fn queue_list(app: enji::Client, width: f64) -> impl View {
    ui! {
        Column(gap: 8, padding: 12, width: width, height: 480) {
            Row(gap: 8, align: center) {
                Text(content: tr! { "zh-Hans" => "播放列表", "en" => "Queue" }, style: headline)
                Spacer
                clear_play_next_button(app: app)
            }
            ScrollView {
                Column(gap: 2) {
                    ForEach(items: app.queue, key: index) |song| {
                        queue_song_row(app: app, song: song)
                    }
                }
            }
        }
    }
}

#[component]
pub fn clear_play_next_button(app: enji::Client) -> impl View {
    ui! {
        if app.play_next_count > 0 {
            Button(id: clear_play_next, label: tr! { "zh-Hans" => "清除插队（{n}）", "en" => "Clear Play Next ({n})"; n: app.play_next_count }, prominence: plain) => app.clear_play_next()
        }
    }
}

#[component]
pub fn queue_song_row(app: enji::Client, song: enji::Song) -> impl View {
    ui! {
        if window.watch {
            if app.has_track_actions {
                Button(id: watch_queued_with_plugins, label: song.name, variant: row, width: fill) {
                    queue_song_line(app: app, song: song)
                    ContextMenu {
                        MenuItem(id: watch_queued_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                    }
                } => app.play_queued(song.index)
            } else {
                Button(id: watch_queued, label: song.name, variant: row, width: fill) {
                    queue_song_line(app: app, song: song)
                } => app.play_queued(song.index)
            }
        } else if app.has_track_actions {
            Button(id: queued_with_plugins, label: song.name, variant: row) {
                queue_song_line(app: app, song: song)
                ContextMenu {
                    MenuItem(id: queued_plugins, label: tr! { "zh-Hans" => "插件操作…", "en" => "Plugin Actions…" }, icon: "puzzlepiece.extension") => app.open_plugin_actions(song, false)
                    Divider
                    MenuItem(id: queued_remove, label: tr! { "zh-Hans" => "从播放队列中删除", "en" => "Remove from Queue" }, icon: "trash", role: destructive, enabled: song.index != app.queue_at) => app.remove_from_queue(song.index)
                }
            } => app.play_queued(song.index)
        } else {
            Button(id: queued, label: song.name, variant: row) {
                queue_song_line(app: app, song: song)
                ContextMenu {
                    MenuItem(id: unqueue, label: tr! { "zh-Hans" => "从播放队列中删除", "en" => "Remove from Queue" }, icon: "trash", role: destructive, enabled: song.index != app.queue_at) => app.remove_from_queue(song.index)
                }
            } => app.play_queued(song.index)
        }
    }
}

#[component]
pub fn queue_song_line(app: enji::Client, song: enji::Song) -> impl View {
    ui! {
        Row(gap: if window.watch { 10 } else { 10 }, padding_x: 8, padding_y: if window.watch { 6 } else { 6 }, align: center) {
            if window.watch {
                if song.cover.url == "" {
                    Stack(variant: watch_cached_icon, width: 36, height: 36, align: center) {
                        Label(title: tr! { "zh-Hans" => "已缓存", "en" => "Cached" }, icon: "music.note", display: icon, font_size: 17)
                    }
                } else {
                    Image(source: song.cover, width: 40, height: 40, fit: cover, corner: 8)
                }
            } else {
                Stack(width: 40, height: 40) {
                    cover_placeholder(side: 40.0)
                    Image(source: song.cover, width: 40, height: 40, fit: cover, corner: 6)
                }
            }
            Column(gap: if window.watch { 1 } else { 2 }, align: leading) {
                if song.index == app.queue_at && window.watch {
                    Text(content: song.name, font_size: if window.watch { 15 } else { 16 }, lines: 1, bold: true, color: accent, font_family: app.track_font)
                } else {
                    Text(content: song.name, font_size: if window.watch { 15 } else { 16 }, lines: 1, bold: song.index == app.queue_at, font_family: app.track_font)
                }
                Text(content: song.artists, font_size: if window.watch { 12 } else { 13 }, emphasis: secondary, lines: 1, font_family: app.track_font)
            }
            Spacer
            if !window.watch {
                Text(content: song.duration, style: caption, emphasis: tertiary, lines: 1)
            }
        }
    }
}

/// The account's playlists to add a song to.
#[component]
pub fn playlist_chooser(app: enji::Client, song: enji::Song) -> impl View {
    ui! {
        if window.watch {
            watch_playlist_chooser(app: app)
        } else {
            Modal(width: 380) {
                Column(gap: 14, padding: 22) {
                    Column(gap: 4, align: leading) {
                        Text(content: tr! { "zh-Hans" => "添加到歌单", "en" => "Add to Playlist" }, style: title3, bold: true)
                        Text(content: song.name, style: subheadline, emphasis: secondary, lines: 1)
                    }
                    Column(height: 320) {
                        ScrollView {
                            Column(gap: 2) {
                                ForEach(items: app.mine, key: id) |list| {
                                    if list.owned {
                                        Button(id: choose_list, label: list.name, variant: row) {
                                            Row(gap: 12, padding_x: 8, padding_y: 6, align: center) {
                                                Image(source: list.cover, width: 44, height: 44, fit: cover, corner: 6)
                                                Column(gap: 2, align: leading) {
                                                    Text(content: list.name, lines: 1)
                                                    Text(content: list.detail, style: caption, emphasis: secondary, lines: 1)
                                                }
                                                Spacer
                                            }
                                        } => app.add_to_playlist(list.id)
                                    }
                                }
                            }
                        }
                    }
                    Row {
                        Spacer
                        Button(id: cancel_choosing, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }) => app.cancel_choosing()
                    }
                }
                Shortcut(key: "escape") => app.cancel_choosing()
            }
        }
    }
}

#[component]
pub fn watch_playlist_chooser(app: enji::Client) -> impl View {
    ui! {
        Modal(width: 220) {
            ScrollView {
                Column(gap: 8, variant: watch_modal) {
                    Text(content: tr! { "zh-Hans" => "添加到歌单", "en" => "Add to Playlist" }, style: headline, bold: true)
                    ForEach(items: app.mine, key: id) |list| {
                        if list.owned {
                            Button(id: choose_list, label: list.name, variant: row, width: fill) {
                                Row(gap: 8, padding_x: 8, padding_y: 6, align: center) {
                                    Image(source: list.cover, width: 32, height: 32, fit: cover, corner: 6)
                                    Text(content: list.name, lines: 1)
                                    Spacer
                                }
                            } => app.add_to_playlist(list.id)
                        }
                    }
                    Button(id: cancel_choosing, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }, width: fill) => app.cancel_choosing()
                }
            }
            Shortcut(key: "escape") => app.cancel_choosing()
        }
    }
}

/// A new playlist's name.
/// The NetEase song a local file is, chosen from a search for its name.
#[component]
pub fn match_dialog(app: enji::Client, song: enji::Song, #[session] draft: MainDraft) -> impl View {
    ui! {
        Modal(width: 460) {
            Column(gap: 14, padding: 22) {
                Column(gap: 4, align: leading) {
                    Text(content: tr! { "zh-Hans" => "匹配网易云歌曲", "en" => "Match on NetEase" }, style: title3, bold: true)
                    Text(content: tr! { "zh-Hans" => "{name} · {artists} · {time}", "en" => "{name} · {artists} · {time}"; name: song.name, artists: song.artists, time: song.duration }, style: subheadline, emphasis: secondary, lines: 1)
                }
                Search(id: match_search, value: draft.match_words, prompt: tr! { "zh-Hans" => "歌名、歌手", "en" => "Title, singer" }) => app.search_matching(draft.match_words)
                Column(height: 360) {
                    if !app.match_loading && !app.has_match_candidates {
                        Column(padding_y: 60, align: center) {
                            Text(content: tr! { "zh-Hans" => "没有找到", "en" => "Nothing found" }, emphasis: secondary)
                        }
                    } else {
                        ScrollView {
                            Column(gap: 2, skeleton: app.match_loading) {
                                ForEach(items: app.match_candidates, key: id) |found| {
                                    Button(id: choose_match, label: found.name, variant: row, clears: draft.match_words) {
                                        Row(gap: 12, padding_x: 8, padding_y: 6, align: center) {
                                            Image(source: found.cover, width: 44, height: 44, fit: cover, corner: 6)
                                            Column(gap: 2, align: leading) {
                                                Text(content: found.name, lines: 1)
                                                if found.album != "" {
                                                    Text(content: tr! { "zh-Hans" => "{artists} · {album}", "en" => "{artists} · {album}"; artists: found.artists, album: found.album }, style: caption, emphasis: secondary, lines: 1)
                                                } else {
                                                    Text(content: found.artists, style: caption, emphasis: secondary, lines: 1)
                                                }
                                            }
                                            Spacer
                                            if found.id == song.id {
                                                Stack(variant: tint) {
                                                    Label(title: tr! { "zh-Hans" => "当前匹配", "en" => "Current match" }, icon: "checkmark", display: icon, font_size: 14)
                                                }
                                            }
                                            Text(content: found.duration, style: caption, emphasis: tertiary, lines: 1)
                                        }
                                    } => app.choose_match(found.id)
                                }
                            }
                        }
                    }
                }
                Row(gap: 10) {
                    Button(id: unmatch, label: tr! { "zh-Hans" => "都不是", "en" => "None of These" }, clears: draft.match_words) => app.unmatch()
                    Spacer
                    Button(id: cancel_matching, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }, clears: draft.match_words) => app.cancel_matching()
                }
            }
            Shortcut(key: "escape") => app.cancel_matching()
        }
    }
}

#[component]
pub fn naming_dialog(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        if window.watch {
            watch_naming_dialog(app: app)
        } else {
            Modal(width: 360) {
                Column(gap: 16, padding: 22) {
                    Text(content: tr! { "zh-Hans" => "新建歌单", "en" => "New Playlist" }, style: title3, bold: true)
                    TextInput(id: new_name, label: tr! { "zh-Hans" => "歌单名称", "en" => "Name" }, label_hidden: true, value: draft.new_name, prompt: tr! { "zh-Hans" => "歌单名称", "en" => "Name" }, submit: clear) => app.create_playlist(draft.new_name)
                    Row(gap: 10) {
                        Spacer
                        Button(id: cancel_naming, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }) => app.cancel_naming()
                        Button(id: create_playlist, label: tr! { "zh-Hans" => "新建", "en" => "Create" }, prominence: prominent, enabled: draft.new_name != "", clears: draft.new_name) => app.create_playlist(draft.new_name)
                    }
                }
                Shortcut(key: "escape") => app.cancel_naming()
            }
        }
    }
}

#[component]
pub fn watch_naming_dialog(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Modal(width: 220) {
            ScrollView {
                Column(gap: 10, variant: watch_modal) {
                    Text(content: tr! { "zh-Hans" => "新建歌单", "en" => "New Playlist" }, style: headline, bold: true)
                    TextInput(id: new_name, label: tr! { "zh-Hans" => "歌单名称", "en" => "Name" }, label_hidden: true, value: draft.new_name, prompt: tr! { "zh-Hans" => "歌单名称", "en" => "Name" }, submit: clear) => app.create_playlist(draft.new_name)
                    Button(id: create_playlist, label: tr! { "zh-Hans" => "新建", "en" => "Create" }, prominence: prominent, width: fill, enabled: draft.new_name != "", clears: draft.new_name) => app.create_playlist(draft.new_name)
                    Button(id: cancel_naming, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }, width: fill) => app.cancel_naming()
                }
            }
            Shortcut(key: "escape") => app.cancel_naming()
        }
    }
}

/// In a player layout `song` is the displayed record, not a request to look
/// up whichever song happens to be current when the worker handles the tap.
#[component]
pub fn player_plugin_button(app: enji::Client, song: enji::Song) -> impl View {
    ui! {
        if app.has_player_actions {
            IconButton(id: player_plugin_actions, icon: "ellipsis", height: if window.watch { 28 } else if app.android { 48 } else { 36 }, font_size: 18, prominence: plain, label: tr! { "zh-Hans" => "正在播放的插件操作", "en" => "Now Playing Plugin Actions" }) => app.open_plugin_actions(song, true)
        }
    }
}

/// A chooser is keyed to an opening, not just to a plugin or song id. Its
/// buttons carry that token and the declaring plugin even across list edits.
#[component]
pub fn plugin_actions_dialog(app: enji::Client, song: enji::Song, player: bool, token: i64) -> impl View {
    ui! {
        Modal(width: if window.watch { 220 } else if window.tv { 720 } else { 420 }) {
            Column(gap: if window.watch { 6 } else { 12 }, padding: if window.watch { 8 } else { 20 }) {
                Column(gap: 2, align: leading) {
                    Text(content: tr! { "zh-Hans" => "插件操作", "en" => "Plugin Actions" }, style: headline, bold: true)
                    Text(content: song.name, style: subheadline, lines: 2)
                    Text(content: song.artists, style: caption, emphasis: secondary, lines: 1)
                }
                ScrollView {
                    Column(gap: 2) {
                        ForEach(items: app.plugins, key: id) |plugin| {
                            if plugin.enabled && plugin.fits {
                                if player {
                                    ForEach(items: plugin.player_actions, key: id) |item| {
                                        plugin_action_row(app: app, plugin: plugin, item: item, token: token)
                                    }
                                } else {
                                    ForEach(items: plugin.track_actions, key: id) |item| {
                                        plugin_action_row(app: app, plugin: plugin, item: item, token: token)
                                    }
                                }
                            }
                        }
                    }
                }
                Button(id: close_plugin_actions, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }, role: cancel) => app.close_plugin_actions(token)
            }
            Shortcut(key: "escape") => app.close_plugin_actions(token)
        }
    }
}

#[component]
pub fn plugin_action_row(app: enji::Client, plugin: enji::Plugin, item: enji::PluginAction, token: i64) -> impl View {
    ui! {
        Button(id: run_plugin_action, label: tr! { "zh-Hans" => "{name}：{action}（{id}）", "en" => "{name}: {action} ({id})"; name: plugin.name, action: item.label, id: plugin.id }, variant: row) {
            Row(padding_x: 8, padding_y: 6) {
                Column(gap: 2, align: leading) {
                    Text(content: item.label)
                    Text(content: tr! { "zh-Hans" => "{name} · {id}", "en" => "{name} · {id}"; name: plugin.name, id: plugin.id }, style: caption, emphasis: secondary)
                }
                Spacer
            }
        } => app.run_plugin_action(plugin.id, item.id, token)
    }
}

/// Settings declared by this plugin. Submit the native control's new value on
/// its own typed command; in particular the enum option "true" stays a string.
#[component]
pub fn plugin_settings(app: enji::Client, plugin: enji::Plugin) -> impl View {
    ui! {
        Column(gap: 0, align: leading) {
            ForEach(items: plugin.switches, key: id) |setting| {
                Column(padding_y: 6) {
                    Switch(id: plugin_bool, label: setting.label, checked: setting.value, style: switch) => app.set_plugin_bool(plugin.id, setting.id, setting.value)
                }
            }
            ForEach(items: plugin.numbers, key: id) |setting| {
                Column(gap: 4, padding_y: 6, align: leading) {
                    Text(content: tr! { "zh-Hans" => "{label}：{value}", "en" => "{label}: {value}"; label: setting.label, value: setting.value })
                    Slider(id: plugin_number, label: setting.label, label_hidden: true, current: setting.position, min: 0, max: 1) => app.set_plugin_number_position(plugin.id, setting.id, setting.position)
                }
            }
            ForEach(items: plugin.choices, key: id) |setting| {
                Column(gap: 6, padding_y: 6, align: leading) {
                    Text(content: setting.label)
                    Flow(gap: 6) {
                        ForEach(items: setting.options, key: value) |option| {
                            if option.value == setting.value {
                                Button(id: plugin_option_selected, label: tr! { "zh-Hans" => "{option}（已选）", "en" => "{option} (selected)"; option: option.value }, icon: "checkmark", shape: chip, prominence: prominent) => app.set_plugin_choice(plugin.id, setting.id, option.value)
                            } else {
                                Button(id: plugin_option, label: option.value, shape: chip) => app.set_plugin_choice(plugin.id, setting.id, option.value)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Show declared write access before installing, updating or enabling a
/// plugin, rather than only after the plugin is already running.
#[component]
pub fn plugin_permissions(playback: bool, gain: bool) -> impl View {
    ui! {
        if playback || gain {
            Column(gap: 2, align: leading) {
                if playback {
                    Text(content: tr! { "zh-Hans" => "可控制播放", "en" => "Can control playback" }, style: caption, bold: true)
                }
                if gain {
                    Text(content: tr! { "zh-Hans" => "可建议单曲增益", "en" => "Can suggest per-track gain" }, style: caption, bold: true)
                }
            }
        }
    }
}

/// The installed plugins and what the market lists, over the settings.
#[component]
pub fn plugins_dialog(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Modal(width: if window.tv { 1000 } else { 560 }) {
            Column(gap: if window.watch { 8 } else { 14 }, padding_x: if window.watch { 16 } else { 22 }, padding_y: if window.watch { 24 } else { 22 }) {
                if window.watch {
                    Text(content: tr! { "zh-Hans" => "插件", "en" => "Plugins" }, style: headline, bold: true)
                } else {
                    Text(content: tr! { "zh-Hans" => "插件", "en" => "Plugins" }, style: title3, bold: true)
                }
                Column {
                    ScrollView {
                        Column(gap: 18) {
                            if app.has_plugins {
                                Column(gap: 0) {
                                    ForEach(items: app.plugins, key: id) |plugin| {
                                        Row(gap: 12, padding_y: 8, align: center) {
                                            Column(gap: 2, align: leading) {
                                                Text(content: tr! { "zh-Hans" => "{name} {version}", "en" => "{name} {version}"; name: plugin.name, version: plugin.version })
                                                Text(content: plugin.description, style: caption, emphasis: secondary, lines: 2)
                                                plugin_permissions(playback: plugin.playback_control, gain: plugin.audio_gain)
                                                if !plugin.fits {
                                                    Text(content: tr! { "zh-Hans" => "仅支持 {platforms}", "en" => "{platforms} only"; platforms: plugin.platforms }, style: caption, emphasis: tertiary)
                                                }
                                            }
                                            Spacer
                                            Switch(id: plugin_enabled, label: plugin.name, label_hidden: true, checked: plugin.enabled, style: switch) => app.set_plugin_enabled(plugin.id, plugin.enabled)
                                            IconButton(id: remove_plugin, icon: "trash", font_size: 15, prominence: plain, label: tr! { "zh-Hans" => "删除插件", "en" => "Remove Plugin" }) => app.remove_plugin(plugin.id)
                                        }
                                        if plugin.fits {
                                            plugin_settings(app: app, plugin: plugin)
                                        }
                                    }
                                }
                            }
                            Column(gap: 6) {
                                Row(gap: 6, align: center) {
                                    Text(content: tr! { "zh-Hans" => "插件商店", "en" => "Plugin Market" }, style: footnote, bold: true, emphasis: secondary)
                                    Spacer
                                    if !app.offers_loading {
                                        IconButton(id: refresh_plugin_market, icon: "arrow.clockwise", label: tr! { "zh-Hans" => "刷新插件目录", "en" => "Refresh Catalog" }, prominence: plain) => app.load_offers()
                                    }
                                }
                                Column(gap: 0, skeleton: app.offers_loading, skeleton_count: 4) {
                                    ForEach(items: app.offers, key: id) |offer| {
                                        Row(gap: 12, padding_y: 8, align: center) {
                                            Column(gap: 2, align: leading) {
                                                Text(content: tr! { "zh-Hans" => "{name} {version}", "en" => "{name} {version}"; name: offer.name, version: offer.version })
                                                Text(content: offer.description, style: caption, emphasis: secondary, lines: 2)
                                                plugin_permissions(playback: offer.playback_control, gain: offer.audio_gain)
                                                if !offer.fits {
                                                    Text(content: tr! { "zh-Hans" => "仅支持 {platforms}", "en" => "{platforms} only"; platforms: offer.platforms }, style: caption, emphasis: tertiary)
                                                }
                                            }
                                            Spacer
                                            if offer.installed && !offer.newer {
                                                Text(content: tr! { "zh-Hans" => "已安装", "en" => "Installed" }, style: caption, emphasis: secondary)
                                            } else if offer.newer {
                                                Button(id: update_plugin, label: tr! { "zh-Hans" => "更新", "en" => "Update" }, shape: capsule) => app.install_plugin(offer.id)
                                            } else {
                                                Button(id: install_plugin, label: tr! { "zh-Hans" => "安装", "en" => "Install" }, shape: capsule, prominence: prominent) => app.install_plugin(offer.id)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Row(gap: 10) {
                    if !window.tv && !window.watch {
                        Button(id: import_plugin, label: tr! { "zh-Hans" => "导入插件…", "en" => "Import Plugin…" }, icon: "plus", pick: draft.plugin_file, files: ".enj") => app.import_plugin(draft.plugin_file)
                    }
                    Spacer
                    Button(id: close_plugins, label: tr! { "zh-Hans" => "完成", "en" => "Done" }, prominence: prominent) => app.close_plugins()
                }
            }
            Shortcut(key: "escape") => app.close_plugins()
        }
    }
}

/// Deleting one of the account's playlists, which cannot be undone.
#[component]
pub fn delete_dialog(app: enji::Client, list: enji::Playlist) -> impl View {
    ui! {
        if window.watch {
            watch_delete_dialog(app: app, list: list)
        } else {
            Modal(width: 360) {
                Column(gap: 16, padding: 22) {
                    Column(gap: 6, align: leading) {
                        Text(content: tr! { "zh-Hans" => "删除歌单「{name}」？", "en" => "Delete “{name}”?"; name: list.name }, style: title3, bold: true)
                        Text(content: tr! { "zh-Hans" => "删除后不能恢复。", "en" => "This cannot be undone." }, style: subheadline, emphasis: secondary)
                    }
                    Row(gap: 10) {
                        Spacer
                        Button(id: cancel_delete, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }) => app.cancel_delete()
                        Button(id: confirm_delete, label: tr! { "zh-Hans" => "删除", "en" => "Delete" }, role: destructive, prominence: prominent) => app.confirm_delete()
                    }
                }
                Shortcut(key: "escape") => app.cancel_delete()
            }
        }
    }
}

#[component]
pub fn watch_delete_dialog(app: enji::Client, list: enji::Playlist) -> impl View {
    ui! {
        Modal(width: 220) {
            ScrollView {
                Column(gap: 10, variant: watch_modal) {
                    Text(content: tr! { "zh-Hans" => "删除歌单「{name}」？", "en" => "Delete “{name}”?"; name: list.name }, style: headline, bold: true)
                    Text(content: tr! { "zh-Hans" => "删除后不能恢复。", "en" => "This cannot be undone." }, style: caption, emphasis: secondary)
                    Button(id: confirm_delete, label: tr! { "zh-Hans" => "删除", "en" => "Delete" }, role: destructive, prominence: prominent, width: fill) => app.confirm_delete()
                    Button(id: cancel_delete, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }, width: fill) => app.cancel_delete()
                }
            }
            Shortcut(key: "escape") => app.cancel_delete()
        }
    }
}

/// Deleting a downloaded local audio file, which cannot be undone.
#[component]
pub fn delete_download_dialog(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_delete_download_dialog(app: app)
        } else {
            Modal(width: 360) {
                Column(gap: 16, padding: 22) {
                    Column(gap: 6, align: leading) {
                        Text(content: tr! { "zh-Hans" => "删除本地文件？", "en" => "Delete Local File?" }, style: title3, bold: true)
                        Text(content: tr! { "zh-Hans" => "将从设备中删除《{title}》的本地音频文件。", "en" => "This will delete the local audio file for “{title}” from this device."; title: app.delete_download_title }, style: subheadline, emphasis: secondary)
                    }
                    Row(gap: 10) {
                        Spacer
                        Button(id: cancel_delete_download, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }) => app.cancel_delete_download()
                        Button(id: confirm_delete_download, label: tr! { "zh-Hans" => "删除", "en" => "Delete" }, role: destructive, prominence: prominent) => app.confirm_delete_download()
                    }
                }
                Shortcut(key: "escape") => app.cancel_delete_download()
            }
        }
    }
}

#[component]
pub fn watch_delete_download_dialog(app: enji::Client) -> impl View {
    ui! {
        Modal(width: 220) {
            ScrollView {
                Column(gap: 10, variant: watch_modal) {
                    Text(content: tr! { "zh-Hans" => "删除本地文件？", "en" => "Delete Local File?" }, style: headline, bold: true)
                    Text(content: tr! { "zh-Hans" => "将从设备中删除《{title}》的本地音频文件。", "en" => "This will delete the local audio file for “{title}” from this device."; title: app.delete_download_title }, style: caption, emphasis: secondary)
                    Button(id: confirm_delete_download, label: tr! { "zh-Hans" => "删除", "en" => "Delete" }, role: destructive, prominence: prominent, width: fill) => app.confirm_delete_download()
                    Button(id: cancel_delete_download, label: tr! { "zh-Hans" => "取消", "en" => "Cancel" }, width: fill) => app.cancel_delete_download()
                }
            }
            Shortcut(key: "escape") => app.cancel_delete_download()
        }
    }
}

/// A newer Enji release found on GitHub.
#[component]
pub fn update_dialog(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_update_dialog(app: app)
        } else {
            Modal(width: if window.tv { 680 } else { 440 }) {
                Column(gap: 16, padding: 22) {
                    Column(gap: 4, align: leading) {
                        Text(content: tr! { "zh-Hans" => "发现新版本 v{version}", "en" => "New Version v{version}"; version: app.update_version }, style: title3, bold: true)
                        Text(content: tr! { "zh-Hans" => "当前版本 v{current}", "en" => "Current v{current}"; current: window.app_version }, style: subheadline, emphasis: secondary)
                    }
                    if app.update_notes != "" {
                        Column(height: 240) {
                            ScrollView {
                                Column(padding_y: 4, align: leading) {
                                    Text(content: app.update_notes, style: subheadline)
                                }
                            }
                        }
                    }
                    Row(gap: 10) {
                        Spacer
                        Button(id: dismiss_update, label: tr! { "zh-Hans" => "稍后", "en" => "Later" }) => app.dismiss_update_modal()
                        if app.github_link_supported {
                            Button(id: open_update_release, label: tr! { "zh-Hans" => "前往 GitHub 下载", "en" => "Download on GitHub" }, icon: "arrow.up.right.square", prominence: prominent) => app.open_update_release()
                        }
                    }
                }
                Shortcut(key: "escape") => app.dismiss_update_modal()
            }
        }
    }
}

#[component]
pub fn watch_update_dialog(app: enji::Client) -> impl View {
    ui! {
        Modal(width: 220) {
            ScrollView {
                Column(gap: 10, variant: watch_modal) {
                    Text(content: tr! { "zh-Hans" => "发现新版本 v{version}", "en" => "New Version v{version}"; version: app.update_version }, style: headline, bold: true)
                    Text(content: tr! { "zh-Hans" => "当前版本 v{current}", "en" => "Current v{current}"; current: window.app_version }, style: caption, emphasis: secondary)
                    if app.update_notes != "" {
                        Text(content: app.update_notes, style: caption)
                    }
                    Button(id: dismiss_update, label: tr! { "zh-Hans" => "知道了", "en" => "OK" }, prominence: prominent, width: fill) => app.dismiss_update_modal()
                }
            }
            Shortcut(key: "escape") => app.dismiss_update_modal()
        }
    }
}

/// The playing song's comments, the most liked first.
#[component]
pub fn comments_panel(app: enji::Client) -> impl View {
    ui! {
        ScrollView(indicators: hidden) {
            Column(gap: 20, padding_x: 14, padding_y: 88) {
                Text(content: tr! { "zh-Hans" => "评论 {count}", "en" => "Comments {count}"; count: app.comments_total }, style: title2, bold: true)
                Column(gap: 20, skeleton: app.comments_loading && app.comments_total == 0, skeleton_count: 5) {
                    ForEach(items: app.comments, key: id) |comment| {
                        Row(gap: 12, align: top) {
                            Image(source: comment.avatar, width: 36, height: 36, fit: cover, corner: 18)
                            Column(gap: 4, align: leading) {
                                Row(gap: 8, align: center) {
                                    Text(content: comment.user, style: subheadline, emphasis: secondary, lines: 1)
                                    Spacer
                                    Label(title: comment.likes, icon: "heart", style: caption)
                                }
                                Text(content: comment.content)
                                Text(content: comment.time, style: caption, emphasis: tertiary)
                            }
                        }
                    }
                }
                if app.comments_loading && app.comments_total > 0 {
                    Progress(label: tr! { "zh-Hans" => "正在加载评论", "en" => "Loading comments" })
                } else if app.comments_more {
                    Button(id: more_comments, label: tr! { "zh-Hans" => "更多评论", "en" => "More Comments" }) => app.more_comments()
                }
            }
        }
    }
}

/// The playing song's album and singer.
#[component]
pub fn details_panel(app: enji::Client) -> impl View {
    ui! {
        ScrollView(indicators: hidden) {
            Column(gap: 22, padding_x: 14, padding_y: 88, skeleton: app.details_loading) {
                if let Some(details) = app.details {
                    Row(gap: 16, align: center) {
                        Image(source: details.album_cover, width: 96, height: 96, fit: cover, corner: 10)
                        Column(gap: 4, align: leading) {
                            Text(content: details.album, style: title3, bold: true, lines: 2)
                            Text(content: details.released, style: caption, emphasis: secondary)
                            Text(content: details.company, style: caption, emphasis: secondary)
                        }
                    }
                    if details.album_description != "" {
                        Text(content: details.album_description, style: callout, emphasis: secondary)
                    }
                    Row(gap: 16, align: center) {
                        Image(source: details.artist_picture, width: 64, height: 64, fit: cover, corner: 32)
                        Text(content: details.artist, style: title3, bold: true)
                    }
                    if details.artist_description != "" {
                        Text(content: details.artist_description, style: callout, emphasis: secondary)
                    }
                }
            }
        }
    }
}

// MARK: - Settings

/// A runtime list of providers cannot be a static enum Picker. Only offer the
/// single-choice buttons when there is an alternative to the built-in provider.
#[component]
pub fn loudness_settings(app: enji::Client) -> impl View {
    ui! {
        if window.watch {
            watch_loudness_settings(app: app)
        } else {
            Column(gap: 0) {
                Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                    Column(width: 22, align: center) {
                        Stack(variant: quiet) {
                            Label(title: tr! { "zh-Hans" => "响度归一化", "en" => "Loudness Normalization" }, icon: "waveform", display: icon, font_size: 15)
                        }
                    }
                    Text(content: tr! { "zh-Hans" => "响度归一化", "en" => "Loudness Normalization" })
                    Spacer
                    Switch(id: loudness_enabled, label: tr! { "zh-Hans" => "响度归一化", "en" => "Loudness Normalization" }, label_hidden: true, checked: app.loudness_enabled, style: switch) => app.set_loudness_enabled(app.loudness_enabled)
                }
                Column(gap: 6, padding_x: 16, padding_y: 10, align: leading) {
                    Text(content: tr! { "zh-Hans" => "让歌曲之间的音量更接近。更改从下次播放起生效，位完美输出不作调整。", "en" => "Keep songs at a similar volume. Changes apply the next time playback starts. Bit-perfect output is unchanged." }, style: caption, emphasis: secondary)
                    if app.loudness_enabled {
                        Text(content: tr! { "zh-Hans" => "未知响度在后台测量，不会为此下载歌曲。", "en" => "Unknown loudness is measured in the background without downloading music just for analysis." }, style: caption, emphasis: secondary)
                        if app.has_gain_plugins {
                            Column(gap: 8, padding_y: 4, align: leading) {
                                Text(content: tr! { "zh-Hans" => "响度处理方式", "en" => "Normalization Method" }, style: subheadline, bold: true)
                                Flow(gap: 6) {
                                    if app.loudness_provider == "" {
                                        Button(id: gain_builtin_selected, label: tr! { "zh-Hans" => "内置（已选）", "en" => "Built-in (selected)" }, icon: "checkmark", shape: chip, prominence: prominent) => app.set_loudness_provider("")
                                    } else {
                                        Button(id: gain_builtin, label: tr! { "zh-Hans" => "内置", "en" => "Built-in" }, shape: chip) => app.set_loudness_provider("")
                                    }
                                    ForEach(items: app.plugins, key: id) |plugin| {
                                        if plugin.enabled && plugin.fits && plugin.audio_gain {
                                            if app.loudness_provider == plugin.id {
                                                Button(id: gain_plugin_selected, label: tr! { "zh-Hans" => "{name}（已选）", "en" => "{name} (selected)"; name: plugin.name }, icon: "checkmark", shape: chip, prominence: prominent) => app.set_loudness_provider(plugin.id)
                                            } else {
                                                Button(id: gain_plugin, label: plugin.name, shape: chip) => app.set_loudness_provider(plugin.id)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn watch_loudness_settings(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 6, align: leading) {
            Switch(id: loudness_enabled, label: tr! { "zh-Hans" => "响度均衡", "en" => "Loudness Normalization" }, checked: app.loudness_enabled, style: switch) => app.set_loudness_enabled(app.loudness_enabled)
            Text(content: tr! { "zh-Hans" => "让歌单内不同歌曲音量更接近。", "en" => "Keep song volume consistent across playlists." }, style: caption, emphasis: secondary)
        }
    }
}

/// The Apple Watch card on the phone: one tap pushes the account, sound
/// quality and playback settings to the watch, and the watch's cache is
/// read and cleaned from here.
#[component]
pub fn watch_companion_card(app: enji::Client) -> impl View {
    ui! {
        Stack(variant: card) {
            Column(gap: 0) {
                Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                    Column(width: 22, align: center) {
                        Stack(variant: quiet) {
                            Label(title: tr! { "zh-Hans" => "Apple Watch", "en" => "Apple Watch" }, icon: "applewatch", display: icon, font_size: 15)
                        }
                    }
                    Column(gap: 1, align: leading) {
                        Text(content: tr! { "zh-Hans" => "同步到手表", "en" => "Sync to Watch" })
                        Text(content: tr! { "zh-Hans" => "登录、音质与播放设置", "en" => "Sign-in, quality and playback settings" }, style: caption, emphasis: secondary, lines: 1)
                    }
                    Spacer
                    if app.watch_syncing {
                        Button(id: watch_push_busy, label: tr! { "zh-Hans" => "同步中…", "en" => "Syncing…" }, shape: capsule, enabled: false) => app.push_to_watch()
                    } else {
                        Button(id: watch_push, label: tr! { "zh-Hans" => "同步", "en" => "Sync" }, icon: "arrow.up.circle.fill", shape: capsule) => app.push_to_watch()
                    }
                }
                Column(padding_x: 16) { Divider }
                Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                    Column(gap: 1, align: leading) {
                        Text(content: tr! { "zh-Hans" => "手表缓存", "en" => "Watch Cache" })
                        if app.watch_cache_used == "" {
                            Text(content: tr! { "zh-Hans" => "读取后可清理", "en" => "Read it to clean tracks here" }, style: caption, emphasis: secondary, lines: 1)
                        } else {
                            Text(content: tr! { "zh-Hans" => "已用 {used}", "en" => "{used} used"; used: app.watch_cache_used }, style: caption, emphasis: secondary, lines: 1)
                        }
                    }
                    Spacer
                    if app.watch_cache_loading {
                        Button(id: watch_cache_load_busy, label: tr! { "zh-Hans" => "读取中…", "en" => "Reading…" }, shape: capsule, enabled: false) => app.load_watch_cache()
                    } else {
                        Button(id: watch_cache_load, label: tr! { "zh-Hans" => "读取", "en" => "Read" }, icon: "arrow.down.circle", shape: capsule) => app.load_watch_cache()
                    }
                }
                ForEach(items: app.watch_cache_rows, key: key) |row| {
                    Row(gap: 12, padding_x: 16, padding_y: 6, align: center) {
                        Column(gap: 1, align: leading) {
                            Text(content: row.label, style: subheadline, lines: 1)
                            Text(content: row.size, style: caption, emphasis: secondary, lines: 1)
                        }
                        Spacer
                        IconButton(id: watch_cache_delete_row, icon: "trash", font_size: 15, prominence: plain, label: tr! { "zh-Hans" => "删除 {label}", "en" => "Delete {label}"; label: row.label }) => app.delete_watch_cache(row.key)
                    }
                }
                if app.has_watch_cache_rows {
                    Column(padding_x: 16) { Divider }
                    Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                        Spacer
                        Button(id: watch_cache_clear_all, label: tr! { "zh-Hans" => "清空手表缓存", "en" => "Clear Watch Cache" }, icon: "trash", role: destructive, shape: capsule) => app.delete_watch_cache("all")
                    }
                }
            }
        }
    }
}

/// The iPhone app: a minimal shell that carries Enji onto the watch. All
/// the playing, the lists and the settings live on the watch itself.
#[component]
pub fn ios_watch_home(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "ios_watch") {
            Column(gap: 14, padding_x: 24, padding_y: 32, align: center) {
                Image(source: "assets/mark.png", width: 48, height: 48, label: tr! { "zh-Hans" => "Enji Music", "en" => "Enji Music" })
                Text(content: tr! { "zh-Hans" => "Enji 手表版", "en" => "Enji for Apple Watch" }, style: title3, bold: true)
                Text(content: tr! { "zh-Hans" => "这个应用负责把 Enji 装到你的 Apple Watch。播放、歌单和全部设置都在手表上完成。", "en" => "This app carries Enji onto your Apple Watch. Playing, playlists and every setting live on the watch." }, style: caption, emphasis: secondary, lines: 4)
                Text(content: tr! { "zh-Hans" => "版本 {version}", "en" => "Version {version}"; version: window.app_version }, style: caption, emphasis: secondary)
            }
        }
    }
}

/// The settings in classic cards with push subpages for each category.
#[component]
pub fn settings_page(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        if window.watch {
            watch_settings_list(app: app)
        } else {
            Navigation(id: settings_navigation, path: draft.settings_path) {
                ScrollView(restore_key: "settings") {
                    Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                        Text(content: tr! { "zh-Hans" => "设置", "en" => "Settings" }, style: large_title)
                        if app.netease {
                            Stack(variant: card) {
                                settings_account_entry(app: app)
                            }
                        }
                        // The phone is the watch's settings page: what is
                        // signed in and chosen here goes to the watch in
                        // one tap, and its cache is read and cleaned from
                        // here too.
                        if app.watch_supported {
                            watch_companion_card(app: app)
                        }
                        Stack(variant: card) {
                            Column(gap: 0) {
                                NavLink(id: settings_playback, route: SettingsRoute::Playback) {
                                    Row(gap: 12, align: center) {
                                        Column(width: 22, align: center) {
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "播放与音频", "en" => "Playback & Audio" }, icon: "headphones", display: icon, font_size: 15)
                                            }
                                        }
                                        Text(content: tr! { "zh-Hans" => "播放与音频", "en" => "Playback & Audio" })
                                    }
                                }
                                Column(padding_x: 16) { Divider }
                                NavLink(id: settings_lyrics, route: SettingsRoute::Lyrics) {
                                    Row(gap: 12, align: center) {
                                        Column(width: 22, align: center) {
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "歌词", "en" => "Lyrics" }, icon: "quote.bubble", display: icon, font_size: 15)
                                            }
                                        }
                                        Text(content: tr! { "zh-Hans" => "歌词", "en" => "Lyrics" })
                                    }
                                }
                                if app.desktop_lyrics_supported || app.desktop_style_supported {
                                    Column(padding_x: 16) { Divider }
                                    NavLink(id: settings_desktop_lyrics, route: SettingsRoute::DesktopLyrics) {
                                        Row(gap: 12, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: quiet) {
                                                    Label(title: tr! { "zh-Hans" => "桌面歌词", "en" => "Desktop Lyrics" }, icon: "captions.bubble", display: icon, font_size: 15)
                                                }
                                            }
                                            Text(content: tr! { "zh-Hans" => "桌面歌词", "en" => "Desktop Lyrics" })
                                        }
                                    }
                                }
                                if !window.tv {
                                    Column(padding_x: 16) { Divider }
                                    NavLink(id: settings_local_music, route: SettingsRoute::LocalMusic) {
                                        Row(gap: 12, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: quiet) {
                                                    Label(title: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" }, icon: "folder", display: icon, font_size: 15)
                                                }
                                            }
                                            Text(content: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" })
                                        }
                                    }
                                }
                                Column(padding_x: 16) { Divider }
                                NavLink(id: settings_appearance, route: SettingsRoute::Appearance) {
                                    Row(gap: 12, align: center) {
                                        Column(width: 22, align: center) {
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "外观与语言", "en" => "Appearance & Language" }, icon: "paintpalette", display: icon, font_size: 15)
                                            }
                                        }
                                        Text(content: tr! { "zh-Hans" => "外观与语言", "en" => "Appearance & Language" })
                                    }
                                }
                                if app.fonts_available && !window.tv {
                                    Column(padding_x: 16) { Divider }
                                    NavLink(id: settings_fonts, route: SettingsRoute::Fonts) {
                                        Row(gap: 12, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: quiet) {
                                                    Label(title: tr! { "zh-Hans" => "字体", "en" => "Fonts" }, icon: "textformat", display: icon, font_size: 15)
                                                }
                                            }
                                            Text(content: tr! { "zh-Hans" => "字体", "en" => "Fonts" })
                                        }
                                    }
                                }
                                if app.mini_window_supported {
                                    Column(padding_x: 16) { Divider }
                                    NavLink(id: settings_mini_window, route: SettingsRoute::MiniWindow) {
                                        Row(gap: 12, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: quiet) {
                                                    Label(title: tr! { "zh-Hans" => "Mini 窗口", "en" => "Mini Window" }, icon: "pip.enter", display: icon, font_size: 15)
                                                }
                                            }
                                            Text(content: tr! { "zh-Hans" => "Mini 窗口", "en" => "Mini Window" })
                                        }
                                    }
                                }
                            }
                        }
                        Stack(variant: card) {
                            Column(gap: 0) {
                                NavLink(id: settings_features, route: SettingsRoute::Features) {
                                    Row(gap: 12, align: center) {
                                        Column(width: 22, align: center) {
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "可选功能", "en" => "Optional Features" }, icon: "switch.2", display: icon, font_size: 15)
                                            }
                                        }
                                        Text(content: tr! { "zh-Hans" => "可选功能", "en" => "Optional Features" })
                                    }
                                }
                                Column(padding_x: 16) { Divider }
                                NavLink(id: settings_plugins, route: SettingsRoute::Plugins) {
                                    Row(gap: 12, align: center) {
                                        Column(width: 22, align: center) {
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "插件", "en" => "Plugins" }, icon: "puzzlepiece.extension", display: icon, font_size: 15)
                                            }
                                        }
                                        Text(content: tr! { "zh-Hans" => "插件", "en" => "Plugins" })
                                    }
                                }
                                if app.web_ui_available {
                                    Column(padding_x: 16) { Divider }
                                    NavLink(id: settings_web_ui, route: SettingsRoute::WebUi) {
                                        Row(gap: 12, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: quiet) {
                                                    Label(title: tr! { "zh-Hans" => "网页控制", "en" => "WebUI" }, icon: "globe", display: icon, font_size: 15)
                                                }
                                            }
                                            Text(content: tr! { "zh-Hans" => "网页控制", "en" => "WebUI" })
                                        }
                                    }
                                }
                            }
                        }
                        Stack(variant: card) {
                            settings_identity(app: app)
                        }
                    }
                }
                Destination |route| {
                    match route {
                        SettingsRoute::Playback => { playback_settings(app: app) }
                        SettingsRoute::Lyrics => { lyrics_settings(app: app) }
                        SettingsRoute::DesktopLyrics => { desktop_lyrics_settings(app: app) }
                        SettingsRoute::LocalMusic => {
                            if !window.tv {
                                local_music_settings(app: app)
                            }
                        }
                        SettingsRoute::Appearance => { appearance_settings(app: app) }
                        SettingsRoute::Fonts => {
                            if !window.tv {
                                fonts_settings(app: app)
                            }
                        }
                        SettingsRoute::MiniWindow => { mini_window_settings(app: app) }
                        SettingsRoute::Features => { optional_settings(app: app) }
                        SettingsRoute::Plugins => { plugins_settings(app: app) }
                        SettingsRoute::WebUi => { web_ui_settings(app: app) }
                    }
                }
            }
        }
    }
}

#[component]
pub fn settings_identity(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 0) {
            Row(gap: 14, padding: 16, align: center) {
                Image(source: "assets/mark.png", width: 42, height: 42, label: tr! { "zh-Hans" => "Enji Music", "en" => "Enji Music" })
                Column(gap: 3, align: leading) {
                    Text(content: tr! { "zh-Hans" => "Enji Music", "en" => "Enji Music" }, style: headline)
                    Text(content: tr! { "zh-Hans" => "版本 {version}", "en" => "Version {version}"; version: window.app_version }, style: caption, emphasis: secondary)
                    if app.bern_credit {
                        if app.bern_link_supported {
                            Button(id: open_bern_homepage, label: tr! { "zh-Hans" => "使用Bern框架荣誉构建", "en" => "Proudly built with Bern" }, cursor: pointer) {
                                Text(content: tr! { "zh-Hans" => "使用Bern框架荣誉构建", "en" => "Proudly built with Bern" }, style: caption, emphasis: tertiary)
                            } => app.open_bern_homepage()
                        } else {
                            Text(content: tr! { "zh-Hans" => "使用Bern框架荣誉构建", "en" => "Proudly built with Bern" }, style: caption, emphasis: tertiary)
                        }
                    }
                }
                Spacer
            }
            Column(padding_x: 16) { Divider }
            if app.update_checking {
                Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                    Progress(label: tr! { "zh-Hans" => "正在检查更新…", "en" => "Checking for Updates…" })
                    Spacer
                }
            } else {
                Button(id: check_update, label: tr! { "zh-Hans" => "检查更新", "en" => "Check for Updates" }, variant: row, width: fill) {
                    Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                        Column(width: 22, align: center) {
                            Stack(variant: quiet) {
                                Label(title: tr! { "zh-Hans" => "检查更新", "en" => "Check for Updates" }, icon: "arrow.clockwise", display: icon, font_size: 15)
                            }
                        }
                        Text(content: tr! { "zh-Hans" => "检查更新", "en" => "Check for Updates" })
                        Spacer
                    }
                } => app.check_update()
            }
            if app.github_link_supported && !window.watch {
                Column(padding_x: 16) { Divider }
                Button(id: open_github_repo, label: tr! { "zh-Hans" => "GitHub", "en" => "GitHub" }, variant: row, width: fill) {
                    Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                        Column(width: 22, align: center) {
                            Stack(variant: quiet) {
                                Label(title: tr! { "zh-Hans" => "GitHub", "en" => "GitHub" }, icon: "globe", display: icon, font_size: 15)
                            }
                        }
                        Text(content: tr! { "zh-Hans" => "GitHub", "en" => "GitHub" })
                        Spacer
                        Stack(variant: quiet) {
                            Label(title: tr! { "zh-Hans" => "打开", "en" => "Open" }, icon: "arrow.up.right.square", display: icon, font_size: 13)
                        }
                    }
                } => app.open_github_repo()
            }
        }
    }
}

#[component]
pub fn settings_account_entry(app: enji::Client) -> impl View {
    ui! {
        if app.login == Login::In {
            Button(id: open_account, label: tr! { "zh-Hans" => "个人资料：{name}", "en" => "Profile: {name}"; name: app.nickname }, variant: row, width: fill) {
                Row(gap: 14, padding: 16, align: center) {
                    Image(source: app.avatar, width: 52, height: 52, fit: cover, corner: 26)
                    Column(gap: 2, align: leading) {
                        Text(content: app.nickname, style: title3, bold: true, lines: 1)
                        Text(content: tr! { "zh-Hans" => "网易云音乐", "en" => "NetEase Cloud Music" }, style: caption, emphasis: secondary, lines: 1)
                    }
                    Spacer
                    Stack(variant: quiet) {
                        Label(title: tr! { "zh-Hans" => "个人资料", "en" => "Profile" }, icon: "chevron.right", display: icon, font_size: 13)
                    }
                }
            } => app.open_account()
        } else {
            Row(gap: 14, padding: 16, align: center) {
                Image(source: "assets/mark.png", width: 44, height: 44, label: tr! { "zh-Hans" => "Enji Music", "en" => "Enji Music" })
                Text(content: tr! { "zh-Hans" => "未登录", "en" => "Not Signed In" }, style: headline)
                Spacer
                Button(id: settings_sign_in, label: tr! { "zh-Hans" => "扫码登录", "en" => "Sign In" }, icon: "qrcode", prominence: prominent, shape: capsule) => app.sign_in()
            }
        }
    }
}

#[component]
pub fn desktop_lyric_type(app: enji::Client) -> impl View {
    ui! {
        if !window.tv && !window.watch {
            Section {
                Column(gap: 4) {
                    Text(content: tr! { "zh-Hans" => "主行字号：{size}", "en" => "Primary text size: {size}"; size: app.desktop_style.primary_size })
                    Slider(id: desktop_primary_size, label: tr! { "zh-Hans" => "主行字号", "en" => "Primary text size" }, label_hidden: true, continuous: true, current: app.desktop_style.primary_size, min: 10, max: 72, step: 1) => app.set_desktop_lyric_value(DesktopLyricValue::PrimarySize, app.desktop_style.primary_size)
                }
                ColorPicker(id: desktop_primary_color, label: tr! { "zh-Hans" => "主行颜色", "en" => "Primary color" }, current: app.desktop_style.primary_rgb) => app.set_desktop_lyric_color(true, app.desktop_style.primary_rgb)
                Column(gap: 4) {
                    Text(content: tr! { "zh-Hans" => "副行字号：{size}", "en" => "Secondary text size: {size}"; size: app.desktop_style.secondary_size })
                    Slider(id: desktop_secondary_size, label: tr! { "zh-Hans" => "副行字号", "en" => "Secondary text size" }, label_hidden: true, continuous: true, current: app.desktop_style.secondary_size, min: 10, max: 72, step: 1) => app.set_desktop_lyric_value(DesktopLyricValue::SecondarySize, app.desktop_style.secondary_size)
                }
                ColorPicker(id: desktop_secondary_color, label: tr! { "zh-Hans" => "副行颜色", "en" => "Secondary color" }, current: app.desktop_style.secondary_rgb) => app.set_desktop_lyric_color(false, app.desktop_style.secondary_rgb)
                Column(gap: 4) {
                    Text(content: tr! { "zh-Hans" => "整体不透明度：{value}%", "en" => "Overall opacity: {value}%"; value: app.desktop_style.opacity })
                    Slider(id: desktop_opacity, label: tr! { "zh-Hans" => "整体不透明度", "en" => "Overall opacity" }, label_hidden: true, continuous: true, current: app.desktop_style.opacity, min: 0, max: 100, step: 1) => app.set_desktop_lyric_value(DesktopLyricValue::Opacity, app.desktop_style.opacity)
                }
                Picker(id: desktop_lyric_effect, label: tr! { "zh-Hans" => "文字效果", "en" => "Text Effect" }, selected: app.desktop_style.effect, style: menu) => app.set_desktop_lyric_effect(app.desktop_style.effect)
            }
        }
    }
}

#[component]
pub fn desktop_lyrics_settings(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:desktop_lyrics") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "桌面歌词", "en" => "Desktop Lyrics" }, style: large_title)
                if app.desktop_lyrics_supported {
                    Stack(variant: card) {
                        Column(gap: 0) {
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "显示桌面歌词", "en" => "Show Desktop Lyrics" }, icon: "captions.bubble", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "显示桌面歌词", "en" => "Show Desktop Lyrics" })
                                Spacer
                                Switch(id: desktop_lyrics, label: tr! { "zh-Hans" => "显示桌面歌词", "en" => "Show Desktop Lyrics" }, label_hidden: true, checked: app.desktop_lyrics, style: switch) => app.set_desktop_lyrics(app.desktop_lyrics)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "锁定桌面歌词", "en" => "Lock Desktop Lyrics" }, icon: "lock", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "锁定桌面歌词", "en" => "Lock Desktop Lyrics" })
                                Spacer
                                Switch(id: desktop_lyrics_locked, label: tr! { "zh-Hans" => "锁定桌面歌词", "en" => "Lock Desktop Lyrics" }, label_hidden: true, checked: app.desktop_lyrics_locked, style: switch) => app.set_desktop_lyrics_locked(app.desktop_lyrics_locked)
                            }
                        }
                    }
                }
                if !window.tv && !window.watch && app.desktop_style_supported {
                    Stack(variant: card) {
                        Column(gap: 0) {
                            Column(gap: 6, padding_x: 16, padding_y: 12) {
                                Text(content: tr! { "zh-Hans" => "主行字号：{size}", "en" => "Primary text size: {size}"; size: app.desktop_style.primary_size })
                                Slider(id: desktop_primary_size, label: tr! { "zh-Hans" => "主行字号", "en" => "Primary text size" }, label_hidden: true, continuous: true, current: app.desktop_style.primary_size, min: 10, max: 72, step: 1) => app.set_desktop_lyric_value(DesktopLyricValue::PrimarySize, app.desktop_style.primary_size)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Text(content: tr! { "zh-Hans" => "主行颜色", "en" => "Primary color" })
                                Spacer
                                ColorPicker(id: desktop_primary_color, label: tr! { "zh-Hans" => "主行颜色", "en" => "Primary color" }, label_hidden: true, current: app.desktop_style.primary_rgb) => app.set_desktop_lyric_color(true, app.desktop_style.primary_rgb)
                            }
                            Column(padding_x: 16) { Divider }
                            Column(gap: 6, padding_x: 16, padding_y: 12) {
                                Text(content: tr! { "zh-Hans" => "副行字号：{size}", "en" => "Secondary text size: {size}"; size: app.desktop_style.secondary_size })
                                Slider(id: desktop_secondary_size, label: tr! { "zh-Hans" => "副行字号", "en" => "Secondary text size" }, label_hidden: true, continuous: true, current: app.desktop_style.secondary_size, min: 10, max: 72, step: 1) => app.set_desktop_lyric_value(DesktopLyricValue::SecondarySize, app.desktop_style.secondary_size)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Text(content: tr! { "zh-Hans" => "副行颜色", "en" => "Secondary color" })
                                Spacer
                                ColorPicker(id: desktop_secondary_color, label: tr! { "zh-Hans" => "副行颜色", "en" => "Secondary color" }, label_hidden: true, current: app.desktop_style.secondary_rgb) => app.set_desktop_lyric_color(false, app.desktop_style.secondary_rgb)
                            }
                            Column(padding_x: 16) { Divider }
                            Column(gap: 6, padding_x: 16, padding_y: 12) {
                                Text(content: tr! { "zh-Hans" => "整体不透明度：{value}%", "en" => "Overall opacity: {value}%"; value: app.desktop_style.opacity })
                                Slider(id: desktop_opacity, label: tr! { "zh-Hans" => "整体不透明度", "en" => "Overall opacity" }, label_hidden: true, continuous: true, current: app.desktop_style.opacity, min: 0, max: 100, step: 1) => app.set_desktop_lyric_value(DesktopLyricValue::Opacity, app.desktop_style.opacity)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Text(content: tr! { "zh-Hans" => "文字效果", "en" => "Text Effect" })
                                Spacer
                                Picker(id: desktop_lyric_effect, label: tr! { "zh-Hans" => "文字效果", "en" => "Text Effect" }, label_hidden: true, selected: app.desktop_style.effect, style: menu) => app.set_desktop_lyric_effect(app.desktop_style.effect)
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn desktop_lyrics_window(app: enji::Client) -> impl View {
    ui! {
        Stack(reduce_motion: app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram)) {
            Form {
                desktop_lyric_type(app: app)
            }
        }
    }
}

#[component]
pub fn plugins_settings(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Stack {
            ScrollView(restore_key: "settings:plugins") {
                Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                    Row(gap: 12, align: center) {
                        Text(content: tr! { "zh-Hans" => "插件", "en" => "Plugins" }, style: large_title)
                        Spacer
                        if !window.tv && !window.watch {
                            Button(id: import_plugin, label: tr! { "zh-Hans" => "导入插件…", "en" => "Import Plugin…" }, icon: "plus", shape: capsule, pick: draft.plugin_file, files: ".enj") => app.import_plugin(draft.plugin_file)
                        }
                        Button(id: refresh_plugin_market, label: tr! { "zh-Hans" => "刷新插件目录", "en" => "Refresh Catalog" }, icon: "arrow.clockwise", shape: capsule, enabled: !app.offers_loading) => app.load_offers()
                    }
                    if app.has_plugins {
                        Column(gap: 8) {
                            Column(padding_x: 16) {
                                Text(content: tr! { "zh-Hans" => "已安装", "en" => "Installed" }, style: footnote, bold: true, emphasis: secondary)
                            }
                            Stack(variant: card) {
                                Column(gap: 0) {
                                    ForEach(items: app.plugins, key: id) |plugin| {
                                        Column(gap: 0, align: leading) {
                                            Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                                                Column(gap: 3, align: leading) {
                                                    Text(content: tr! { "zh-Hans" => "{name} {version}", "en" => "{name} {version}"; name: plugin.name, version: plugin.version }, bold: true)
                                                    Text(content: plugin.description, style: caption, emphasis: secondary, lines: 2)
                                                    plugin_permissions(playback: plugin.playback_control, gain: plugin.audio_gain)
                                                    if !plugin.fits {
                                                        Text(content: tr! { "zh-Hans" => "仅支持 {platforms}", "en" => "{platforms} only"; platforms: plugin.platforms }, style: caption, emphasis: tertiary)
                                                    }
                                                }
                                                Spacer
                                                Switch(id: plugin_enabled, label: plugin.name, label_hidden: true, checked: plugin.enabled, style: switch) => app.set_plugin_enabled(plugin.id, plugin.enabled)
                                                IconButton(id: remove_plugin, icon: "trash", font_size: 15, prominence: plain, label: tr! { "zh-Hans" => "删除插件", "en" => "Remove Plugin" }) => app.remove_plugin(plugin.id)
                                            }
                                            if plugin.fits {
                                                Column(padding_x: 16, padding_y: 4) {
                                                    plugin_settings(app: app, plugin: plugin)
                                                }
                                            }
                                            Column(padding_x: 16) { Divider }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Column(gap: 8) {
                        Column(padding_x: 16) {
                            Text(content: tr! { "zh-Hans" => "插件商店", "en" => "Plugin Market" }, style: footnote, bold: true, emphasis: secondary)
                        }
                        Stack(variant: card) {
                            Column(gap: 0) {
                                ForEach(items: app.offers, key: id, skeleton: app.offers_loading, skeleton_count: 4) |offer| {
                                    Column(gap: 0) {
                                        Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                                            Column(gap: 3, align: leading) {
                                                Text(content: tr! { "zh-Hans" => "{name} {version}", "en" => "{name} {version}"; name: offer.name, version: offer.version }, bold: true)
                                                Text(content: offer.description, style: caption, emphasis: secondary, lines: 2)
                                                plugin_permissions(playback: offer.playback_control, gain: offer.audio_gain)
                                                if !offer.fits {
                                                    Text(content: tr! { "zh-Hans" => "仅支持 {platforms}", "en" => "{platforms} only"; platforms: offer.platforms }, style: caption, emphasis: tertiary)
                                                }
                                            }
                                            Spacer
                                            if offer.installed && !offer.newer {
                                                Text(content: tr! { "zh-Hans" => "已安装", "en" => "Installed" }, style: caption, emphasis: secondary)
                                            } else if offer.newer {
                                                Button(id: update_plugin, label: tr! { "zh-Hans" => "更新", "en" => "Update" }, shape: capsule) => app.install_plugin(offer.id)
                                            } else {
                                                Button(id: install_plugin, label: tr! { "zh-Hans" => "安装", "en" => "Install" }, shape: capsule, prominence: prominent) => app.install_plugin(offer.id)
                                            }
                                        }
                                        Column(padding_x: 16) { Divider }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Watch(value: true) => app.load_offers()
        }
    }
}

#[component]
pub fn optional_settings(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:features") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "可选功能", "en" => "Optional Features" }, style: large_title)
                Stack(variant: card) {
                    Column(gap: 0) {
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "网易云音乐", "en" => "NetEase Cloud Music" }, icon: "music.note.list", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "网易云音乐", "en" => "NetEase Cloud Music" })
                            Spacer
                            Switch(id: netease, label: tr! { "zh-Hans" => "网易云音乐", "en" => "NetEase Cloud Music" }, label_hidden: true, checked: app.netease, style: switch) => app.set_netease(app.netease)
                        }
                        if app.netease {
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" }, icon: "heart", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" })
                                Spacer
                                Switch(id: heart_mode, label: tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" }, label_hidden: true, checked: app.heart_mode, style: switch) => app.set_heart_mode(app.heart_mode)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" }, icon: "headphones", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" })
                                Spacer
                                Switch(id: together, label: tr! { "zh-Hans" => "一起听", "en" => "Listen Together" }, label_hidden: true, checked: app.together, style: switch) => app.set_together(app.together)
                            }
                            if !window.tv {
                                Column(padding_x: 16) { Divider }
                                Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                    Column(width: 22, align: center) {
                                        Stack(variant: quiet) {
                                            Label(title: tr! { "zh-Hans" => "年度听歌报告", "en" => "Annual Report" }, icon: "calendar", display: icon, font_size: 15)
                                        }
                                    }
                                    Text(content: tr! { "zh-Hans" => "年度听歌报告", "en" => "Annual Report" })
                                    Spacer
                                    Switch(id: annual_report, label: tr! { "zh-Hans" => "年度听歌报告", "en" => "Annual Report" }, label_hidden: true, checked: app.annual_report, style: switch) => app.set_annual_report(app.annual_report)
                                }
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "评论区", "en" => "Comments" }, icon: "text.bubble", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "评论区", "en" => "Comments" })
                                Spacer
                                Switch(id: comments_enabled, label: tr! { "zh-Hans" => "评论区", "en" => "Comments" }, label_hidden: true, checked: app.comments_enabled, style: switch) => app.set_comments_enabled(app.comments_enabled)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "歌曲介绍", "en" => "Song Information" }, icon: "info.circle", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "歌曲介绍", "en" => "Song Information" })
                                Spacer
                                Switch(id: details_enabled, label: tr! { "zh-Hans" => "歌曲介绍", "en" => "Song Information" }, label_hidden: true, checked: app.details_enabled, style: switch) => app.set_details_enabled(app.details_enabled)
                            }
                        }
                        Slot(id: feature_switches)
                    }
                }
                Stack(variant: card) {
                    Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                        Column(width: 22, align: center) {
                            Stack(variant: quiet) {
                                Label(title: tr! { "zh-Hans" => "显示 Bern 框架署名", "en" => "Show Bern Credit" }, icon: "sparkles", display: icon, font_size: 15)
                            }
                        }
                        Text(content: tr! { "zh-Hans" => "显示 Bern 框架署名", "en" => "Show Bern Credit" })
                        Spacer
                        Switch(id: bern_credit, label: tr! { "zh-Hans" => "显示 Bern 框架署名", "en" => "Show Bern Credit" }, label_hidden: true, checked: app.bern_credit, style: switch) => app.set_bern_credit(app.bern_credit)
                    }
                }
            }
        }
    }
}

#[component]
pub fn playback_settings(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:playback") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "播放与音频", "en" => "Playback & Audio" }, style: large_title)
                Stack(variant: card) {
                    Column(gap: 0) {
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "音质", "en" => "Quality" }, icon: "waveform", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "音质", "en" => "Quality" })
                            Spacer
                            Picker(id: quality, label: tr! { "zh-Hans" => "音质", "en" => "Quality" }, label_hidden: true, selected: app.quality, style: menu) => app.set_quality(app.quality)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "编码与比特率", "en" => "Codec and Bitrate" }, icon: "info.circle", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "编码与比特率", "en" => "Codec and Bitrate" })
                            Spacer
                            Switch(id: show_format, label: tr! { "zh-Hans" => "编码与比特率", "en" => "Codec and Bitrate" }, label_hidden: true, checked: app.show_format, style: switch) => app.set_show_format(app.show_format)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "播放次数", "en" => "Play Counts" }, icon: "chart.bar", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "播放次数", "en" => "Play Counts" })
                            Spacer
                            Switch(id: play_counts, label: tr! { "zh-Hans" => "播放次数", "en" => "Play Counts" }, label_hidden: true, checked: app.show_plays, style: switch) => app.set_show_plays(app.show_plays)
                        }
                    }
                }
                Stack(variant: card) {
                    loudness_settings(app: app)
                }
                if app.usb_available {
                    Column(gap: 8) {
                        Stack(variant: card) {
                            Column(gap: 0) {
                                Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                    Column(width: 22, align: center) {
                                        Stack(variant: quiet) {
                                            Label(title: tr! { "zh-Hans" => "USB 独占输出", "en" => "USB Exclusive Output" }, icon: "hifispeaker", display: icon, font_size: 15)
                                        }
                                    }
                                    Text(content: tr! { "zh-Hans" => "USB 独占输出", "en" => "USB Exclusive Output" })
                                    Spacer
                                    Switch(id: usb_exclusive, label: tr! { "zh-Hans" => "USB 独占输出", "en" => "USB Exclusive Output" }, label_hidden: true, checked: app.usb_exclusive, style: switch) => app.set_usb_exclusive(app.usb_exclusive)
                                }
                                if app.usb_exclusive {
                                    Column(padding_x: 16, padding_y: 8) {
                                        if app.usb_format != "" {
                                            Text(content: app.usb_format, style: caption, emphasis: secondary)
                                        } else if app.usb_refused {
                                            Text(content: tr! { "zh-Hans" => "这台设备无法独占播放这首歌", "en" => "This device can't play this song exclusively" }, style: caption, emphasis: secondary)
                                        } else if !app.usb_plugged {
                                            Text(content: tr! { "zh-Hans" => "未连接 USB 音频设备", "en" => "No USB audio device" }, style: caption, emphasis: secondary)
                                        }
                                    }
                                }
                            }
                        }
                        Column(padding_x: 16) {
                            Text(content: tr! { "zh-Hans" => "启用独占输出时，系统音量不再生效，请先调低设备音量。", "en" => "In exclusive mode, system volume no longer applies. Turn down the device volume first." }, style: caption, emphasis: secondary)
                        }
                    }
                }
                if app.netease {
                    Stack(variant: card) {
                        Column(gap: 0) {
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "同步听歌记录", "en" => "Sync Listening" }, icon: "clock.arrow.circlepath", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "同步听歌记录", "en" => "Sync Listening" })
                                Spacer
                                Switch(id: report_listening, label: tr! { "zh-Hans" => "同步听歌记录", "en" => "Sync Listening" }, label_hidden: true, checked: app.report_listening, style: switch) => app.set_report_listening(app.report_listening)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "启动时打开私人漫游", "en" => "Start with Roaming" }, icon: "dot.radiowaves.left.and.right", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "启动时打开私人漫游", "en" => "Start with Roaming" })
                                Spacer
                                Switch(id: fm_on_start, label: tr! { "zh-Hans" => "启动时打开私人漫游", "en" => "Start with Roaming" }, label_hidden: true, checked: app.fm_on_start, style: switch) => app.set_fm_on_start(app.fm_on_start)
                            }
                        }
                    }
                }
                if app.desktop {
                    Stack(variant: card) {
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "关闭窗口时", "en" => "When the Window Closes" }, icon: "xmark.circle", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "关闭窗口时", "en" => "When the Window Closes" })
                            Spacer
                            Picker(id: on_close, label: tr! { "zh-Hans" => "关闭窗口时", "en" => "When the Window Closes" }, label_hidden: true, selected: app.on_close, style: menu) => app.set_on_close(app.on_close)
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn local_music_settings(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:local_music") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" }, style: large_title)
                if app.phone_folder == "" && !window.tv && !window.watch {
                    Flow(gap: 10) {
                        Button(id: settings_add_folder, label: tr! { "zh-Hans" => "添加文件夹", "en" => "Add Folder" }, icon: "plus", shape: capsule, pick: draft.folder, files: "folder") => app.add_folder(draft.folder)
                        if app.desktop || app.android {
                            Button(id: settings_auto_scan, label: tr! { "zh-Hans" => "扫描本机音乐", "en" => "Scan Device Music" }, icon: "magnifyingglass", shape: capsule) => app.auto_scan_local()
                        }
                        if app.has_folders {
                            Button(id: settings_rescan, label: tr! { "zh-Hans" => "重新扫描", "en" => "Scan Again" }, icon: "arrow.clockwise", shape: capsule) => app.rescan()
                        }
                    }
                }
                if app.phone_folder != "" {
                    Stack(variant: card) {
                        Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "「文件」App 中的 Enji", "en" => "Enji in the Files App" }, icon: "folder", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "「文件」App 中的 Enji", "en" => "Enji in the Files App" })
                            Spacer
                            Text(content: tr! { "zh-Hans" => "{count} 首", "en" => "{count} songs"; count: app.local_count }, emphasis: secondary)
                        }
                    }
                } else if app.has_folders {
                    Stack(variant: card) {
                        Column(gap: 0) {
                            ForEach(items: app.folders, key: key) |folder| {
                                Column(gap: 0) {
                                    Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                                        Column(width: 22, align: center) {
                                            Stack(variant: quiet) {
                                                Label(title: folder.name, icon: "folder", display: icon, font_size: 15)
                                            }
                                        }
                                        Column(gap: 2, align: leading) {
                                            Text(content: folder.name, lines: 1)
                                            if folder.path != "" {
                                                Text(content: folder.path, style: caption, emphasis: secondary, lines: 1)
                                            }
                                        }
                                        Spacer
                                        Text(content: tr! { "zh-Hans" => "{count} 首", "en" => "{count} songs"; count: folder.count }, emphasis: secondary)
                                        IconButton(id: remove_folder, icon: "xmark", prominence: plain, label: tr! { "zh-Hans" => "移除文件夹", "en" => "Remove Folder" }) => app.remove_folder(folder.key)
                                    }
                                    Column(padding_x: 16) { Divider }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn lyrics_settings(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:lyrics") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "歌词", "en" => "Lyrics" }, style: large_title)
                Stack(variant: card) {
                    Column(gap: 0) {
                        if !window.tv && !window.watch {
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "歌词字号", "en" => "Lyric Size" }, icon: "textformat.size", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "歌词字号", "en" => "Lyric Size" })
                                Spacer
                                if window.compact {
                                    Picker(id: settings_lyric_size_compact, label: tr! { "zh-Hans" => "歌词字号", "en" => "Lyric Size" }, label_hidden: true, selected: app.lyric_size, style: menu) => app.set_lyric_size(app.lyric_size)
                                } else {
                                    Picker(id: settings_lyric_size, label: tr! { "zh-Hans" => "歌词字号", "en" => "Lyric Size" }, label_hidden: true, selected: app.lyric_size, style: segmented) => app.set_lyric_size(app.lyric_size)
                                }
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "歌词对齐", "en" => "Lyric Alignment" }, icon: "textformat", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "歌词对齐", "en" => "Lyric Alignment" })
                                Spacer
                                Picker(id: settings_lyric_align, label: tr! { "zh-Hans" => "歌词对齐", "en" => "Lyric Alignment" }, label_hidden: true, selected: app.lyric_align, style: segmented) => app.set_lyric_align(app.lyric_align)
                            }
                            Column(padding_x: 16) { Divider }
                        }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "歌词翻译", "en" => "Lyric Translations" }, icon: "globe", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "歌词翻译", "en" => "Lyric Translations" })
                            Spacer
                            Switch(id: translation, label: tr! { "zh-Hans" => "歌词翻译", "en" => "Lyric Translations" }, label_hidden: true, checked: app.show_translation, style: switch) => app.set_show_translation(app.show_translation)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "假名注音", "en" => "Furigana" }, icon: "character.phonetic", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "假名注音", "en" => "Furigana" })
                            Spacer
                            Switch(id: furigana, label: tr! { "zh-Hans" => "假名注音", "en" => "Furigana" }, label_hidden: true, checked: app.show_furigana, style: switch) => app.set_show_furigana(app.show_furigana)
                        }
                        if app.phone && !window.tv {
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "封面下的歌词", "en" => "Lyrics Under the Cover" }, icon: "quote.bubble", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "封面下的歌词", "en" => "Lyrics Under the Cover" })
                                Spacer
                                Switch(id: cover_lyrics, label: tr! { "zh-Hans" => "封面下的歌词", "en" => "Lyrics Under the Cover" }, label_hidden: true, checked: app.cover_lyrics, style: switch) => app.set_cover_lyrics(app.cover_lyrics)
                            }
                        }
                    }
                }
                if app.netease {
                    Stack(variant: card) {
                        Column(gap: 0) {
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "在线歌词与封面", "en" => "Online Lyrics and Covers" }, icon: "quote.bubble", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "在线歌词与封面", "en" => "Online Lyrics and Covers" })
                                Spacer
                                Switch(id: online_info, label: tr! { "zh-Hans" => "在线歌词与封面", "en" => "Online Lyrics and Covers" }, label_hidden: true, checked: app.online_info, style: switch) => app.set_online_info(app.online_info)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "逐字歌词", "en" => "Word-by-Word Lyrics" }, icon: "text.bubble", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "逐字歌词", "en" => "Word-by-Word Lyrics" })
                                Spacer
                                Switch(id: word_lyrics, label: tr! { "zh-Hans" => "逐字歌词", "en" => "Word-by-Word Lyrics" }, label_hidden: true, checked: app.word_lyrics, style: switch) => app.set_word_lyrics(app.word_lyrics)
                            }
                        }
                    }
                }
                if app.windows {
                    Stack(variant: card) {
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "音响歌词", "en" => "Speaker Lyrics" }, icon: "speaker.wave.2", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "音响歌词", "en" => "Speaker Lyrics" })
                            Spacer
                            Switch(id: speaker_lyrics, label: tr! { "zh-Hans" => "音响歌词", "en" => "Speaker Lyrics" }, label_hidden: true, checked: app.speaker_lyrics, style: switch) => app.set_speaker_lyrics(app.speaker_lyrics)
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn appearance_settings(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:appearance") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "外观与语言", "en" => "Appearance & Language" }, style: large_title)
                Stack(variant: card) {
                    Column(gap: 0) {
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "外观", "en" => "Appearance" }, icon: "paintpalette", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "外观", "en" => "Appearance" })
                            Spacer
                            Picker(id: appearance, label: tr! { "zh-Hans" => "外观", "en" => "Appearance" }, label_hidden: true, selected: app.appearance, style: segmented) => app.set_appearance(app.appearance)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "封面背景", "en" => "Cover Backdrop" }, icon: "photo", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "封面背景", "en" => "Cover Backdrop" })
                            Spacer
                            Switch(id: backdrop, label: tr! { "zh-Hans" => "封面背景", "en" => "Cover Backdrop" }, label_hidden: true, checked: app.backdrop, style: switch) => app.set_backdrop(app.backdrop)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "低性能模式", "en" => "Low performance mode" }, icon: "speedometer", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "低性能模式", "en" => "Low performance mode" })
                            Spacer
                            Switch(id: low_power, label: tr! { "zh-Hans" => "低性能模式", "en" => "Low performance mode" }, label_hidden: true, checked: app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram), style: switch) => app.set_low_power(app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram))
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "语言", "en" => "Language" }, icon: "globe", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "语言", "en" => "Language" })
                            Spacer
                            LanguagePicker(id: language, label: tr! { "zh-Hans" => "语言", "en" => "Language" }, label_hidden: true)
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn fonts_settings(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:fonts") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "字体", "en" => "Fonts" }, style: large_title)
                Stack(variant: card) {
                    Column(gap: 0) {
                        if window.compact {
                            Column(gap: 8, padding_x: 16, padding_y: 12) {
                                Row(gap: 12, align: center) {
                                    Column(width: 22, align: center) {
                                        Stack(variant: quiet) {
                                            Label(title: tr! { "zh-Hans" => "界面字体", "en" => "Interface Font" }, icon: "textformat", display: icon, font_size: 15)
                                        }
                                    }
                                    Text(content: tr! { "zh-Hans" => "界面字体", "en" => "Interface Font" })
                                }
                                Picker(id: ui_font_compact, label: tr! { "zh-Hans" => "界面字体", "en" => "Interface Font" }, label_hidden: true, selected: app.ui_font, items: app.font_options, key: family, item_label: label, style: combobox, prompt: tr! { "zh-Hans" => "搜索字体", "en" => "Search Fonts" }) => app.set_ui_font(app.ui_font)
                            }
                            Column(padding_x: 16) { Divider }
                            Column(gap: 8, padding_x: 16, padding_y: 12) {
                                Row(gap: 12, align: center) {
                                    Column(width: 22, align: center) {
                                        Stack(variant: quiet) {
                                            Label(title: tr! { "zh-Hans" => "歌词字体", "en" => "Lyrics Font" }, icon: "quote.bubble", display: icon, font_size: 15)
                                        }
                                    }
                                    Text(content: tr! { "zh-Hans" => "歌词字体", "en" => "Lyrics Font" })
                                }
                                Picker(id: lyric_font_compact, label: tr! { "zh-Hans" => "歌词字体", "en" => "Lyrics Font" }, label_hidden: true, selected: app.lyric_font, items: app.font_options, key: family, item_label: label, style: combobox, prompt: tr! { "zh-Hans" => "搜索字体", "en" => "Search Fonts" }) => app.set_lyric_font(app.lyric_font)
                            }
                            Column(padding_x: 16) { Divider }
                            Column(gap: 8, padding_x: 16, padding_y: 12) {
                                Row(gap: 12, align: center) {
                                    Column(width: 22, align: center) {
                                        Stack(variant: quiet) {
                                            Label(title: tr! { "zh-Hans" => "歌曲与作者字体", "en" => "Track & Artist Font" }, icon: "music.note", display: icon, font_size: 15)
                                        }
                                    }
                                    Text(content: tr! { "zh-Hans" => "歌曲与作者字体", "en" => "Track & Artist Font" })
                                }
                                Picker(id: track_font_compact, label: tr! { "zh-Hans" => "歌曲与作者字体", "en" => "Track & Artist Font" }, label_hidden: true, selected: app.track_font, items: app.font_options, key: family, item_label: label, style: combobox, prompt: tr! { "zh-Hans" => "搜索字体", "en" => "Search Fonts" }) => app.set_track_font(app.track_font)
                            }
                        } else {
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "界面字体", "en" => "Interface Font" }, icon: "textformat", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "界面字体", "en" => "Interface Font" })
                                Spacer
                                Column(width: 240) {
                                    Picker(id: ui_font, label: tr! { "zh-Hans" => "界面字体", "en" => "Interface Font" }, label_hidden: true, selected: app.ui_font, items: app.font_options, key: family, item_label: label, style: combobox, prompt: tr! { "zh-Hans" => "搜索字体", "en" => "Search Fonts" }) => app.set_ui_font(app.ui_font)
                                }
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "歌词字体", "en" => "Lyrics Font" }, icon: "quote.bubble", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "歌词字体", "en" => "Lyrics Font" })
                                Spacer
                                Column(width: 240) {
                                    Picker(id: lyric_font, label: tr! { "zh-Hans" => "歌词字体", "en" => "Lyrics Font" }, label_hidden: true, selected: app.lyric_font, items: app.font_options, key: family, item_label: label, style: combobox, prompt: tr! { "zh-Hans" => "搜索字体", "en" => "Search Fonts" }) => app.set_lyric_font(app.lyric_font)
                                }
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "歌曲与作者字体", "en" => "Track & Artist Font" }, icon: "music.note", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "歌曲与作者字体", "en" => "Track & Artist Font" })
                                Spacer
                                Column(width: 240) {
                                    Picker(id: track_font, label: tr! { "zh-Hans" => "歌曲与作者字体", "en" => "Track & Artist Font" }, label_hidden: true, selected: app.track_font, items: app.font_options, key: family, item_label: label, style: combobox, prompt: tr! { "zh-Hans" => "搜索字体", "en" => "Search Fonts" }) => app.set_track_font(app.track_font)
                                }
                            }
                        }
                    }
                }
                Stack(variant: card) {
                    Column(gap: 0) {
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "自定义字体", "en" => "Custom Fonts" }, icon: "doc", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "自定义字体", "en" => "Custom Fonts" })
                            Spacer
                            Button(id: import_font, label: tr! { "zh-Hans" => "导入字体…", "en" => "Import Font…" }, icon: "plus", shape: capsule, pick: draft.font_file, files: ".ttf .otf .ttc") => app.import_font(draft.font_file)
                        }
                        if app.has_custom_fonts {
                            ForEach(items: app.custom_fonts, key: file) |font| {
                                Column(gap: 0) {
                                    Column(padding_x: 16) { Divider }
                                    Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                        Text(content: font.family, font_family: font.family, lines: 1)
                                        Spacer
                                        IconButton(id: remove_custom_font, icon: "trash", prominence: plain, label: tr! { "zh-Hans" => "删除", "en" => "Remove" }) => app.remove_custom_font(font.file)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn web_ui_settings(app: enji::Client, #[session] draft: MainDraft) -> impl View {
    ui! {
        Stack {
            ScrollView(restore_key: "settings:web_ui") {
                Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                    Text(content: tr! { "zh-Hans" => "网页控制", "en" => "WebUI" }, style: large_title)
                    Stack(variant: card) {
                        Column(gap: 0) {
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "网页控制", "en" => "WebUI" }, icon: "globe", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "网页控制", "en" => "WebUI" })
                                Spacer
                                Switch(id: web_ui_enabled, label: tr! { "zh-Hans" => "网页控制", "en" => "WebUI" }, label_hidden: true, checked: app.web_ui_enabled, style: switch) => app.set_web_ui_enabled(app.web_ui_enabled)
                            }
                            Column(padding_x: 16) { Divider }
                            Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                Column(width: 22, align: center) {
                                    Stack(variant: quiet) {
                                        Label(title: tr! { "zh-Hans" => "端口", "en" => "Port" }, icon: "server.rack", display: icon, font_size: 15)
                                    }
                                }
                                Text(content: tr! { "zh-Hans" => "端口", "en" => "Port" })
                                Spacer
                                Column(width: 100) {
                                    TextInput(id: web_ui_port, label: tr! { "zh-Hans" => "端口", "en" => "Port" }, label_hidden: true, value: draft.web_ui_port, prompt: tr! { "zh-Hans" => "8787", "en" => "8787" }) => app.set_web_ui_port(draft.web_ui_port)
                                }
                                Button(id: apply_web_ui_port, label: tr! { "zh-Hans" => "应用", "en" => "Apply" }, shape: capsule) => app.set_web_ui_port(draft.web_ui_port)
                            }
                        }
                    }
                    if app.web_ui_enabled && (app.web_ui_error != "" || app.web_ui_running) {
                        Stack(variant: card) {
                            Column(gap: 0) {
                                if app.web_ui_error != "" {
                                    Row(gap: 12, padding_x: 16, padding_y: 12, align: center) {
                                        Text(content: app.web_ui_error, style: footnote, color: status.error, lines: 2)
                                    }
                                } else if app.web_ui_running {
                                    Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                        Column(width: 22, align: center) {
                                            Stack(variant: quiet) {
                                                Label(title: tr! { "zh-Hans" => "本机", "en" => "Local" }, icon: "house", display: icon, font_size: 15)
                                            }
                                        }
                                        Column(gap: 2, align: leading) {
                                            Text(content: tr! { "zh-Hans" => "本机", "en" => "Local" })
                                            Text(content: app.web_ui_local_url, style: caption, emphasis: secondary, lines: 1)
                                        }
                                        Spacer
                                        if app.web_ui_can_open {
                                            Button(id: open_web_ui, label: tr! { "zh-Hans" => "打开", "en" => "Open" }, icon: "arrow.up.right.square", shape: capsule, prominence: prominent) => app.open_web_ui()
                                        }
                                        Button(id: copy_web_ui_local, label: tr! { "zh-Hans" => "复制", "en" => "Copy" }, icon: "square.on.square", shape: capsule) => app.copy_web_ui_url(app.web_ui_local_url)
                                    }
                                    if app.web_ui_lan_url != "" {
                                        Column(padding_x: 16) { Divider }
                                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                                            Column(width: 22, align: center) {
                                                Stack(variant: quiet) {
                                                    Label(title: tr! { "zh-Hans" => "局域网", "en" => "LAN" }, icon: "wifi", display: icon, font_size: 15)
                                                }
                                            }
                                            Column(gap: 2, align: leading) {
                                                Text(content: tr! { "zh-Hans" => "局域网", "en" => "LAN" })
                                                Text(content: app.web_ui_lan_url, style: caption, emphasis: secondary, lines: 1)
                                            }
                                            Spacer
                                            Button(id: copy_web_ui_lan, label: tr! { "zh-Hans" => "复制", "en" => "Copy" }, icon: "square.on.square", shape: capsule) => app.copy_web_ui_url(app.web_ui_lan_url)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Watch(value: app.web_ui_port) => draft.web_ui_port.set(app.web_ui_port)
        }
    }
}

#[component]
pub fn watch_quality_option(app: enji::Client, quality: Quality) -> impl View {
    ui! {
        if !app.watch_auto_quality && app.quality == quality {
            Button(id: watch_quality_selected, label: quality, icon: "checkmark", prominence: prominent, shape: capsule, height: 44, width: fill) => app.set_quality(quality)
        } else {
            Button(id: watch_quality_option, label: quality, shape: capsule, height: 44, width: fill) => app.set_quality(quality)
        }
    }
}

#[component]
pub fn watch_renewal(status: bool, #[session] draft: MainDraft) -> impl View {
    ui! {
        NativeView(id: renewal_calendar, label: tr! { "zh-Hans" => "续签提醒", "en" => "Renewal reminder" }, swiftui: "renewal.swiftui.swift") {
            NativeValue(name: status, value: status)
            NativeValue(name: retry_tick, value: draft.renewal_retry)
            NativeAction(id: retry, label: tr! { "zh-Hans" => "重试续签提醒", "en" => "Retry renewal reminder" }) => draft.renewal_retry.set(!draft.renewal_retry)
            Fallback { Spacer }
        }
    }
}

#[component]
pub fn watch_settings_list(app: enji::Client) -> impl View {
    ui! {
        // No heading of our own: the page title already sits at the top,
        // and doubling it is what made the top look so empty.
        Form(gap: 8) {
            // The watch runs on its own now: the account, the sound quality
            // and the cache live right here, and the phone only carries the
            // app onto the watch.
            if app.login == Login::In {
                Button(id: open_account, label: app.nickname, icon: "person.crop.circle", shape: capsule, height: 44, width: fill) => app.open_account()
            } else {
                Button(id: settings_sign_in, label: tr! { "zh-Hans" => "扫码登录", "en" => "Sign In" }, icon: "qrcode", prominence: prominent, shape: capsule, height: 46, width: fill) => app.sign_in()
                Text(content: tr! { "zh-Hans" => "扫码登录后，播放、歌单和缓存都在手表上完成", "en" => "Sign in once; playing, playlists and the cache all live on the watch." }, style: caption, emphasis: secondary, lines: 2)
            }
            // Explicit commands avoid watchOS menu picker selection and focus issues.
            Column(gap: 5, align: leading) {
                Text(content: tr! { "zh-Hans" => "播放音质", "en" => "Audio Quality" }, font_size: 15, bold: true)
                if app.format != "" {
                    Text(content: tr! { "zh-Hans" => "当前音源 {format}", "en" => "Source: {format}"; format: app.format }, font_size: 12, emphasis: secondary, lines: 2)
                }
                if app.watch_auto_quality {
                    Button(id: watch_auto_selected, label: tr! { "zh-Hans" => "自动", "en" => "Auto" }, icon: "checkmark", prominence: prominent, shape: capsule, height: 44, width: fill) => app.auto_quality()
                    Text(content: tr! { "zh-Hans" => "优先用缓存，联网时按网速和电量选择音质", "en" => "Cache first. Streaming adapts to speed and battery." }, font_size: 12, emphasis: secondary, lines: 3)
                } else {
                    Button(id: watch_auto_quality, label: tr! { "zh-Hans" => "自动", "en" => "Auto" }, icon: "waveform", shape: capsule, height: 44, width: fill) => app.auto_quality()
                }
                watch_quality_option(app: app, quality: Quality::Exhigh)
                watch_quality_option(app: app, quality: Quality::Lossless)
                watch_quality_option(app: app, quality: Quality::Hires)
            }
            // The disk cache: capped at 10 GB, and clearable now. The cap
            // itself needs no picker on the watch.
            Column(gap: 4, align: leading) {
                Text(content: tr! { "zh-Hans" => "缓存", "en" => "Cache" }, style: subheadline, bold: true)
                Text(content: tr! { "zh-Hans" => "已用 {used} · 上限 {limit}", "en" => "{used} used · cap {limit}"; used: app.cache_usage, limit: app.cache_limit_text }, font_size: 13, emphasis: secondary, lines: 2)
                Button(id: clear_cache, label: tr! { "zh-Hans" => "清理缓存", "en" => "Clear Cache" }, icon: "trash", shape: capsule, height: 44, width: fill) => app.clear_cache()
            }
            Column(gap: 5, align: leading) {
                watch_renewal(status: true)
                Button(id: playback_health, label: tr! { "zh-Hans" => "播放诊断", "en" => "Playback Check" }, icon: "waveform.path.ecg", shape: capsule, height: 44, width: fill) => app.show_playback_health()
                if app.playback_health != "" {
                    Text(content: app.playback_health, font_size: 13, emphasis: secondary, lines: 14)
                    Text(content: tr! { "zh-Hans" => "仅本机 · 再点刷新", "en" => "On device · Tap to refresh" }, font_size: 12, emphasis: secondary)
                }
            }
            Text(content: tr! { "zh-Hans" => "版本 {version}", "en" => "Version {version}"; version: window.app_version }, style: caption, emphasis: secondary)
        }
    }
}

// MARK: - Mini Window Settings & Floating Player

#[component]
pub fn mini_window_settings(app: enji::Client) -> impl View {
    ui! {
        ScrollView(restore_key: "settings:mini_window") {
            Column(gap: 20, padding_x: if window.compact { 16 } else { 32 }, padding_y: if window.compact { 12 } else { 24 }) {
                Text(content: tr! { "zh-Hans" => "Mini 窗口", "en" => "Mini Window" }, style: large_title)
                Stack(variant: card) {
                    Column(gap: 0) {
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "显示 Mini 窗口", "en" => "Show Mini Window" }, icon: "pip.enter", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "显示 Mini 窗口", "en" => "Show Mini Window" })
                            Spacer
                            Switch(id: mini_window_shown, label: tr! { "zh-Hans" => "显示 Mini 窗口", "en" => "Show Mini Window" }, label_hidden: true, checked: app.mini_window, style: switch) => app.set_mini_window(app.mini_window)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "毛玻璃背景", "en" => "Translucent Background" }, icon: "sparkles", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "毛玻璃背景", "en" => "Translucent Background" })
                            Spacer
                            Switch(id: mini_window_blur, label: tr! { "zh-Hans" => "毛玻璃背景", "en" => "Translucent Background" }, label_hidden: true, checked: app.mini_window_blur, style: switch) => app.set_mini_window_blur(app.mini_window_blur)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "外观", "en" => "Appearance" }, icon: "paintpalette", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "外观", "en" => "Appearance" })
                            Spacer
                            Picker(id: mini_window_theme, label: tr! { "zh-Hans" => "外观", "en" => "Appearance" }, label_hidden: true, selected: app.mini_window_theme, style: segmented) => app.set_mini_window_theme(app.mini_window_theme)
                        }
                        Column(padding_x: 16) { Divider }
                        Row(gap: 12, padding_x: 16, padding_y: 10, align: center) {
                            Column(width: 22, align: center) {
                                Stack(variant: quiet) {
                                    Label(title: tr! { "zh-Hans" => "文字效果", "en" => "Text Effect" }, icon: "captions.bubble", display: icon, font_size: 15)
                                }
                            }
                            Text(content: tr! { "zh-Hans" => "文字效果", "en" => "Text Effect" })
                            Spacer
                            Picker(id: mini_window_lyric_effect, label: tr! { "zh-Hans" => "文字效果", "en" => "Text Effect" }, label_hidden: true, selected: app.mini_window_lyric_effect, style: menu) => app.set_mini_window_lyric_effect(app.mini_window_lyric_effect)
                        }
                    }
                }
            }
        }
    }
}

/// Floating borderless Mini player window: 48 DIP main bar plus optional
/// 34 DIP inline volume strip and 300 DIP 10-row queue drawer.
#[component]
pub fn mini_window(app: enji::Client, #[session] draft: MiniDraft) -> impl View {
    ui! {
        Column(gap: 0, reduce_motion: app.low_power == LowPowerMode::On || (app.low_power == LowPowerMode::Auto && window.low_ram)) {
            Stack(height: 48) {
                Row(gap: 0, height: 48, padding_x: 5, align: center) {
                    mini_cover(app: app)
                    Row(gap: 0, padding_x: 8, height: 48, align: center) {
                        Spacer
                        if window.hovered {
                            Row(gap: 10, align: center) {
                                IconButton(id: mini_win_prev, icon: "backward.end.fill", font_size: 13, height: 26, prominence: plain, variant: mini_ctrl, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "上一首", "en" => "Previous" }) => app.previous_song()
                                if app.playing {
                                    IconButton(id: mini_win_pause, icon: "pause.fill", font_size: 13, height: 30, prominence: plain, variant: mini_play_ring, label: tr! { "zh-Hans" => "暂停", "en" => "Pause" }) => app.toggle()
                                } else {
                                    IconButton(id: mini_win_play, icon: "play.fill", font_size: 13, height: 30, prominence: plain, variant: mini_play_ring, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "播放", "en" => "Play" }) => app.toggle()
                                }
                                IconButton(id: mini_win_next, icon: "forward.end.fill", font_size: 13, height: 26, prominence: plain, variant: mini_ctrl, enabled: app.current_id != 0, label: tr! { "zh-Hans" => "下一首", "en" => "Next" }) => app.next_song()
                            }
                        } else {
                            Text(content: app.mini_lyric_text, font_size: app.mini_lyric_size, opacity: app.mini_lyric_opacity, bold: true, lines: 1, effect: app.mini_lyric_effect_name, font_family: app.lyric_font)
                        }
                        Spacer
                    }
                    Row(gap: 4, align: center) {
                        Stack(width: 26, height: 26, align: center, opacity: if app.login == Login::In && app.current_id > 0 { 1.0 } else { 0.38 }) {
                            if app.current_liked {
                                IconButton(id: mini_win_unlike, icon: "heart.fill", font_size: 13, height: 26, prominence: plain, variant: mini_btn_on, enabled: app.login == Login::In && app.current_id > 0, label: tr! { "zh-Hans" => "取消喜欢", "en" => "Unlike" }, nudge: app.current_liked) => app.toggle_like()
                            } else {
                                IconButton(id: mini_win_like, icon: "heart", font_size: 13, height: 26, prominence: plain, variant: mini_btn, enabled: app.login == Login::In && app.current_id > 0, label: tr! { "zh-Hans" => "喜欢", "en" => "Like" }) => app.toggle_like()
                            }
                        }
                        mini_volume_button(app: app)
                        if app.mini_playlist_open {
                            Stack(variant: mini_btn_active, width: 26, height: 26, align: center) {
                                IconButton(id: mini_win_playlist_on, icon: "list.bullet", font_size: 13, height: 26, prominence: plain, variant: mini_btn_on, label: tr! { "zh-Hans" => "播放列表", "en" => "Queue" }) => app.toggle_mini_playlist()
                            }
                        } else {
                            Stack(width: 26, height: 26, align: center) {
                                IconButton(id: mini_win_playlist, icon: "list.bullet", font_size: 13, height: 26, prominence: plain, variant: mini_btn, label: tr! { "zh-Hans" => "播放列表", "en" => "Queue" }) => app.toggle_mini_playlist()
                            }
                        }
                        Column(gap: 2, padding_x: 2, align: center) {
                            IconButton(id: mini_win_close, icon: "xmark", font_size: 10, height: 18, prominence: plain, variant: mini_close_btn, label: tr! { "zh-Hans" => "关闭 Mini 窗口", "en" => "Close Mini Window" }) => app.close_mini_window()
                            IconButton(id: mini_win_restore, icon: "square", font_size: 10, height: 18, prominence: plain, variant: mini_win_btn, label: tr! { "zh-Hans" => "还原主窗口", "en" => "Restore Main Window" }) => app.restore_from_mini()
                        }
                    }
                }
            }
            if app.mini_volume_open {
                mini_volume_strip(app: app)
            }
            if app.mini_playlist_open {
                mini_playlist_drawer(app: app)
            }
            Watch(value: app.mini_playlist_scroll_tick) => draft.queue_pos.set(app.queue_at)
        }
    }
}

#[component]
pub fn mini_cover(app: enji::Client) -> impl View {
    ui! {
        Stack(width: 38, height: 38, align: center) {
            if let Some(song) = app.current {
                Image(source: song.cover, width: 38, height: 38, fit: cover, corner: 6)
                Canvas(width: 38, height: 38) {
                    Shape(kind: rounded, corner: 6, stroke: control.border, stroke_width: 1)
                }
            } else {
                Canvas(width: 38, height: 38) {
                    Shape(kind: rounded, corner: 6, fill: accent, opacity: 0.14)
                    Shape(kind: rounded, corner: 6, stroke: accent, stroke_width: 1, opacity: 0.30)
                }
                Label(title: tr! { "zh-Hans" => "未在播放", "en" => "Not Playing" }, icon: "music.note", display: icon, font_size: 16, color: accent)
            }
        }
    }
}

#[component]
pub fn mini_volume_button(app: enji::Client) -> impl View {
    ui! {
        Stack(width: 26, height: 26, align: center) {
            if app.mini_volume_open {
                Stack(variant: mini_btn_active, width: 26, height: 26, align: center) {
                    if app.volume < 1.0 {
                        IconButton(id: mini_win_vol_on_muted, icon: "speaker.slash.fill", font_size: 13, height: 26, prominence: plain, variant: mini_btn_on, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }) => app.toggle_mini_volume()
                    } else if app.volume < 50.0 {
                        IconButton(id: mini_win_vol_on_low, icon: "speaker.fill", font_size: 13, height: 26, prominence: plain, variant: mini_btn_on, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }) => app.toggle_mini_volume()
                    } else {
                        IconButton(id: mini_win_vol_on_high, icon: "speaker.wave.2", font_size: 13, height: 26, prominence: plain, variant: mini_btn_on, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }) => app.toggle_mini_volume()
                    }
                }
            } else if app.volume < 1.0 {
                IconButton(id: mini_win_vol_muted, icon: "speaker.slash.fill", font_size: 13, height: 26, prominence: plain, variant: mini_btn, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }) => app.toggle_mini_volume()
            } else if app.volume < 50.0 {
                IconButton(id: mini_win_vol_low, icon: "speaker.fill", font_size: 13, height: 26, prominence: plain, variant: mini_btn, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }) => app.toggle_mini_volume()
            } else {
                IconButton(id: mini_win_vol_high, icon: "speaker.wave.2", font_size: 13, height: 26, prominence: plain, variant: mini_btn, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }) => app.toggle_mini_volume()
            }
            WheelUp => app.step_volume(true)
            WheelDown => app.step_volume(false)
        }
    }
}

#[component]
pub fn mini_volume_strip(app: enji::Client) -> impl View {
    ui! {
        Column(gap: 0, height: 34) {
            Divider
            Stack(height: 33) {
                Canvas {
                    Shape(kind: rect, fill: fill.subtle, opacity: 0.45)
                }
                Row(gap: 8, padding_x: 12, height: 33, align: center) {
                    if app.volume < 1.0 {
                        IconButton(id: mini_win_unmute, icon: "speaker.slash.fill", font_size: 13, height: 26, prominence: plain, variant: mini_btn, label: tr! { "zh-Hans" => "取消静音", "en" => "Unmute" }) => app.toggle_mute()
                    } else if app.volume < 50.0 {
                        IconButton(id: mini_win_mute_low, icon: "speaker.fill", font_size: 13, height: 26, prominence: plain, variant: mini_btn, label: tr! { "zh-Hans" => "静音", "en" => "Mute" }) => app.toggle_mute()
                    } else {
                        IconButton(id: mini_win_mute_high, icon: "speaker.wave.2", font_size: 13, height: 26, prominence: plain, variant: mini_btn, label: tr! { "zh-Hans" => "静音", "en" => "Mute" }) => app.toggle_mute()
                    }
                    Slider(id: mini_win_volume_slider, label: tr! { "zh-Hans" => "音量", "en" => "Volume" }, label_hidden: true, current: app.volume, continuous: true, min: 0, max: 100, step: 1) => app.set_volume(app.volume)
                    Column(width: 34, align: trailing) {
                        Text(content: tr! { "zh-Hans" => "{value}%", "en" => "{value}%"; value: app.volume }, font_size: 11, emphasis: secondary, lines: 1)
                    }
                }
                WheelUp => app.step_volume(true)
                WheelDown => app.step_volume(false)
            }
        }
    }
}

#[component]
pub fn mini_playlist_drawer(app: enji::Client, #[session] draft: MiniDraft) -> impl View {
    ui! {
        Column(gap: 0, height: 300) {
            Divider
            if app.mini_has_queue {
                ScrollView(position: draft.queue_pos, anchor: 0.33) {
                    Column(gap: 0) {
                        ForEach(items: app.mini_queue, key: index) |row| {
                            Button(id: mini_win_queue_row, label: row.name, variant: mini_row, width: fill) {
                                Stack(height: 30) {
                                    if row.current {
                                        Canvas {
                                            Shape(kind: rect, fill: accent, opacity: 0.18)
                                        }
                                    } else if row.alt {
                                        Canvas {
                                            Shape(kind: rect, fill: fill.subtle, opacity: 0.42)
                                        }
                                    }
                                    Row(gap: 0, height: 30, align: center) {
                                        Column(width: 22, align: center) {
                                            if row.current {
                                                Label(title: tr! { "zh-Hans" => "正在播放", "en" => "Playing" }, icon: "play.fill", display: icon, font_size: 8, color: accent)
                                            }
                                        }
                                        Row(gap: 6, align: center) {
                                            Text(content: row.name, font_size: 12, bold: row.current, lines: 1, font_family: app.track_font)
                                            if row.artists != "" {
                                                Text(content: row.artists, font_size: 11, emphasis: secondary, lines: 1, font_family: app.track_font)
                                            }
                                        }
                                        Spacer
                                        Column(width: 46, padding_x: 10, align: trailing) {
                                            Text(content: row.duration, font_size: 11, emphasis: tertiary, lines: 1)
                                        }
                                    }
                                }
                            } => app.play_queued(row.index)
                        }
                    }
                }
            } else {
                Stack(height: 299, align: center) {
                    Text(content: tr! { "zh-Hans" => "播放列表为空", "en" => "Queue is Empty" }, font_size: 12, emphasis: secondary)
                }
            }
        }
    }
}

/// Top attached hover strip showing the active lyric line.
#[component]
pub fn mini_lyric_strip(app: enji::Client) -> impl View {
    ui! {
        Stack(height: 28, align: center) {
            if app.mini_window_blur {
                Canvas {
                    Shape(kind: rounded, corner: 6, fill: surface.panel, opacity: 0.80)
                    Shape(kind: rounded, corner: 6, stroke: control.border, stroke_width: 1)
                }
            } else {
                Canvas {
                    Shape(kind: rounded, corner: 6, fill: surface.panel, opacity: 0.98)
                    Shape(kind: rounded, corner: 6, stroke: control.border, stroke_width: 1)
                }
            }
            Row(padding_x: 12, align: center) {
                Spacer
                Text(content: app.mini_lyric_text, font_size: app.mini_lyric_size, opacity: app.mini_lyric_opacity, bold: true, lines: 1, effect: app.mini_lyric_effect_name, font_family: app.lyric_font)
                Spacer
            }
        }
    }
}

/// Bottom attached hover strip showing `<Title> - <Artists>` when no drawer is open.
#[component]
pub fn mini_info_strip(app: enji::Client) -> impl View {
    ui! {
        Stack(height: 26, align: center) {
            if app.mini_window_blur {
                Canvas {
                    Shape(kind: rounded, corner: 6, fill: surface.panel, opacity: 0.80)
                    Shape(kind: rounded, corner: 6, stroke: control.border, stroke_width: 1)
                }
            } else {
                Canvas {
                    Shape(kind: rounded, corner: 6, fill: surface.panel, opacity: 0.98)
                    Shape(kind: rounded, corner: 6, stroke: control.border, stroke_width: 1)
                }
            }
            Row(gap: 4, padding_x: 12, align: center) {
                Spacer
                if let Some(song) = app.current {
                    Text(content: song.name, font_size: 12, lines: 1, font_family: app.track_font)
                    if song.artists != "" {
                        Text(content: tr! { "zh-Hans" => "- {artists}", "en" => "- {artists}"; artists: song.artists }, font_size: 12, emphasis: secondary, lines: 1, font_family: app.track_font)
                    }
                } else {
                    Text(content: tr! { "zh-Hans" => "未在播放", "en" => "Not Playing" }, font_size: 12, emphasis: tertiary, lines: 1)
                }
                Spacer
            }
        }
    }
}
