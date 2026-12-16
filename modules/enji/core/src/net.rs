//! The worker: a thread with its own async runtime that talks to NetEase,
//! keeps the play queue and drives the audio thread. It is the only one
//! that writes the shared state; each change wakes the engine, which copies
//! it for the interface.

mod desktop_style;
mod fonts;
mod normalization;
mod playlist;
mod plugin_api;
mod up_next;
#[cfg(any(target_os = "watchos", test))]
mod watch_quality;
#[cfg(any(target_os = "watchos", test))]
#[cfg_attr(test, allow(dead_code))]
mod watch_stream;

pub use desktop_style::Edit as DesktopEdit;
const BERN_HOMEPAGE: &str = "https://bern.aimes-soft.com";
const DEFAULT_WEB_UI_PORT: &str = "8787";
const MAIN_WINDOW_ID: &str = "main";
const MINI_WINDOW_ID: &str = "mini";
const MINI_BAR_HEIGHT: f64 = 48.0;
const MINI_VOLUME_HEIGHT: f64 = 34.0;
const MINI_PLAYLIST_HEIGHT: f64 = 300.0;
const MINI_OPEN_GRACE: Duration = Duration::from_millis(800);

use normalization::{Normalization, SourceLevel};
use crate::{
    audio::{self, loudness, Audio, Stream},
    audio_cache, convert, downloads,
    listens,
    local, lyrics, plugins, resume,
    shuffle::Shuffle,
    store, together, update, watch_link,
};
use bern::{media::MediaSource, wake::Waker};
use enji_kit::{list, renumbered};
use enji_protocol::enji::{
    self, Appearance, CacheLimit, CloseAction, CustomFont, DesktopLyricEffect, Detail, Download, Folder, ListenYear,
    Login, LowPowerMode, LyricAlign, LyricLine, LyricMetrics, LyricSize, Medal, MiniQueueRow,
    MiniWindowTheme, Offer, Panel, PlayMode, Played, Playlist, Plugin, Profile, Quality, Song,
    SongOrder, Source, State, TogetherUser, TopRange, User,
};
use ncm_api_rs::{ApiClient, ApiResponse, CryptoType, NcmError, Query, RequestOption, util::config::choose_user_agent};
use rand::Rng;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, task::JoinHandle};

/// Reserved locally. This ID must never be passed to the playlist API.
pub(crate) const CACHED_LIST: i64 = -1;

pub enum Job {
    #[cfg(target_os = "watchos")]
    AudioChanged,
    #[cfg(target_os = "watchos")]
    WatchRemote(bern::now_playing::Command),
    #[cfg(any(target_os = "watchos", test))]
    WatchRate { token: u64, bytes_per_sec: u64 },
    AutoQuality,
    PlaybackHealth,
    WatchClock(bool),
    #[cfg(any(target_os = "watchos", test))]
    WatchFallback { token: u64, previous: i64, ids: HashSet<i64> },
    #[cfg(target_os = "watchos")]
    CachedSongs { generation: u64, songs: Vec<Song> },
    Refresh,
    SignIn,
    CancelSignIn,
    /// Save the sign-in code to the phone's photos.
    SaveCode,
    SignOut,
    Open(i64),
    /// Open a playlist shown as a card, its name and cover known.
    Show(Playlist),
    Close,
    LocateCurrentInPlaylist,
    Play(Source, usize),
    Toggle,
    Next,
    Previous,
    Seek(f64),
    SeekLine(i64),
    Volume(f64),
    StepVolume(bool),
    ToggleMute,
    Browse(bool),
    PlayQueued(usize),
    NextMode,
    ShowPanel(Panel),
    TogglePanel(Panel),
    MoreComments,
    SetCommentsEnabled(bool),
    SetDetailsEnabled(bool),
    CommentsLoaded { song: i64, generation: u64, page: u32, result: Result<Value, String> },
    DetailsLoaded { song: i64, generation: u64, album: Value, artist: Value },
    SetQuality(Quality),
    SetCacheLimit(CacheLimit),
    ClearCache,
    /// A cache pass ran; its snapshot updates the usage shown in settings.
    CacheMeasured(audio_cache::CacheSnapshot),
    /// A whole song was just cached: trim once, not often.
    PruneCache,
    /// The phone's configuration push came back.
    WatchSynced(Result<String, String>),
    /// The watch's cache listing came back: rows and a readable total.
    WatchCache(Vec<enji::WatchCacheRow>, String),
    PushWatchConfig,
    LoadWatchCache,
    DeleteWatchCache(String),
    SetMode(PlayMode),
    SetOrder(SongOrder),
    SetOrderReversed(bool),
    SetShowPlays(bool),
    SetReportListening(bool),
    SetHeartMode(bool),
    SetTogether(bool),
    SetUsbExclusive(bool),
    SetWordLyrics(bool),
    SetFurigana(bool),
    SetHotSearch(bool),
    PlayFm,
    FmSongs(Vec<Song>),
    FmDislike,
    SetFmOnStart(bool),
    SetTogetherOpen(bool),
    CreateTogether,
    JoinTogether(String),
    LeaveTogether,
    CopyTogetherLink,
    /// The account is in this room: `fresh` when it was just created, for
    /// what plays here to become its list.
    TogetherEntered { info: Value, inviter: i64, fresh: bool },
    /// The account is in no room, or entering one failed with this.
    TogetherNotEntered(Option<String>),
    /// The room's state read, or the code it failed with.
    TogetherRead(Result<Value, i64>),
    /// Who is in the room; `None` when it is over.
    TogetherMembers(Option<Value>),
    TogetherHeartbeat(Value),
    /// The songs of the room's list, with the command that came with them.
    TogetherList { songs: Vec<Song>, command: Option<together::Command>, received: i64 },
    /// A song the room plays that is not in the queue.
    TogetherSong { song: Option<Song>, command: together::Command, received: i64 },
    /// What the heart mode plays next, as NetEase picked it.
    HeartSongs(Vec<Song>),
    /// NetEase took the listening reports on their way, or not.
    Reported(bool),
    SetDefaultPlaylist(i64),
    PageChanged(bool),
    SetTranslation(bool),
    SetLyricSize(LyricSize),
    StepLyricSize(bool),
    SetLyricAlign(LyricAlign),
    SetBackdrop(bool),
    SetLowPower(bool),
    SetShowFormat(bool),
    SetCoverLyrics(bool),
    SetDesktopLyrics(bool),
    SetDesktopLyricsLocked(bool),
    EditDesktopStyle(DesktopEdit),
    EnterMiniWindow,
    SetMiniWindow(bool),
    ToggleMiniWindow,
    RestoreFromMini,
    CloseMiniWindow,
    ToggleMiniVolume,
    ToggleMiniPlaylist,
    SetMiniWindowBlur(bool),
    SetMiniWindowTheme(MiniWindowTheme),
    SetMiniWindowLyricEffect(DesktopLyricEffect),
    SetBernCredit(bool),
    OpenBernHomepage,
    CheckUpdate,
    UpdateChecked(Result<update::Release, String>),
    DismissUpdateModal,
    OpenUpdateRelease,
    OpenGithubRepo,
    SetSpeakerLyrics(bool),
    Download(Source, usize),
    DownloadCurrent,
    DownloadProgress { id: i64, progress: f64 },
    Downloaded { song: Song, path: PathBuf },
    /// The playing song's cover, read for the system's now playing.
    NowArtwork { token: u64, bytes: Arc<Vec<u8>> },
    SetLoudnessEnabled(bool),
    SetLoudnessProvider(String),
    SetPluginBool(String, String, bool),
    SetPluginNumberPosition(String, String, f64),
    SetPluginChoice(String, String, String),
    OpenPluginActions(Song, bool),
    ClosePluginActions(i64),
    RunPluginAction(String, String, i64),
    SetPluginEnabled(String, bool),
    RemovePlugin(String),
    OpenAccount,
    SetAnnualReport(bool),
    SetOnClose(CloseAction),
    /// What NetEase says of the account.
    ProfileRead(Box<AccountRead>),
    SetTopRange(TopRange),
    OpenReport(i64),
    CloseReport,
    /// The address of the latest annual report.
    SetPluginsOpen(bool),
    LoadOffers,
    Offers(Vec<plugins::Listing>, Option<String>),
    InstallPlugin(String),
    ImportPlugin(String),
    /// A plugin package was unpacked, or why it was not.
    PluginInstalled(Result<plugins::Pack, String>),
    DownloadFailed { id: i64, message: String },
    SetAppearance(Appearance),
    SetWebUiEnabled(bool),
    SetWebUiPort(String),
    OpenWebUi,
    CopyWebUiUrl(String),
    ToggleLike,
    Shuffle(Source),
    OpenAlbum(i64),
    OpenArtist(i64),
    OpenUser(i64),
    Back,
    SetDetailOverlay(bool),
    Liked { uid: i64, ids: Vec<i64> },
    LikeFinished { uid: i64, song: i64, like: bool, ok: bool },
    DismissError,
    AddFolder(String),
    BeginMatching(Source, usize),
    CancelMatching,
    SearchMatching(String),
    ChooseMatch(i64),
    Unmatch,
    /// A local file matched with NetEase in the background: `None` when the
    /// search failed, to be tried again; `Some(None)` when nothing matched.
    Matched { url: String, found: Option<Option<Found>> },
    MatchingDone,
    /// A folder that cannot be read here was not added.
    RefuseFolder,
    Naming(bool),
    RemoveFolder(usize),
    AutoScanLocal,
    Rescan,
    PlayNext(Source, usize),
    AddToQueue(Source, usize),
    RemoveFromQueue(usize),
    ClearPlayNext,
    RemoveHistory(usize),
    ClearHistory,
    ChoosePlaylist(Source, usize),
    CancelChoosing,
    AddToPlaylist(i64),
    RemoveFromPlaylist(usize),
    CreatePlaylist(String),
    AskDelete(i64),
    ConfirmDelete,
    CancelDelete,
    AskDeleteDownload { url: String, title: String },
    ConfirmDeleteDownload,
    CancelDeleteDownload,
    PlayPlaylist(i64),
    /// The songs a module lists under a source.
    SetSongs(Source, Vec<Song>),
    /// A module's failure, said to the person.
    Fail(String),
    SetNetease(bool),
    SetOnlineInfo(bool),
    SetUiFont(String),
    SetLyricFont(String),
    SetTrackFont(String),
    ImportFont(String),
    FontImported(Result<CustomFont, String>),
    RemoveCustomFont(String),
    // Results of the worker's own tasks.
    /// Files a scan has read so far, and how many of how many.
    ScanRead { tracks: Vec<local::Track>, done: usize, total: usize },
    Scanned(local::Library),
    /// The full picture of the playing local file.
    Artwork { token: u64, path: PathBuf },
    /// The open playlist's songs arrived.
    Opened(i64),
    /// The open playlist was restored from disk cache while `outline()` validates it.
    PlaylistCached { id: i64, generation: u64, entry: Box<playlist::CachedPlaylist> },
    /// Playlist metadata from `outline()`, shown before track details arrive.
    PlaylistOutline { id: i64, generation: u64, info: Value, total: usize, track_ids: HashSet<i64> },
    /// A batch of songs for the open playlist (first screen, stream chunk, or diff).
    PlaylistBatch(Box<PlaylistBatch>),
    /// Cached playlist matched `trackUpdateTime`; only metadata refreshed.
    PlaylistUnchanged { id: i64, generation: u64, info: Value, changed: i64 },
    /// Background validation ended without replacing already-shown cached data.
    PlaylistLoadEnded { id: i64, generation: u64 },
    /// Cold playlist load failed before any songs could be shown.
    PlaylistFailed { id: i64, generation: u64, message: String },
    /// Play counts changed: the lists show them again.
    Counted,
    /// Lyrics and a cover found on NetEase for a local song.
    LocalInfo { token: u64, lines: Vec<lyrics::Line>, cover: String },
    SignedIn(String),
    Account(i64),
    /// The saved sign-in was confirmed expired by NetEase.
    AccountExpired,
    /// The account's playlists finished refreshing.
    PlaylistsRefreshed,
    /// Identifies this particular encode before it opens; plugins must never hold up Ready.
    SourcePrepared { token: u64, level: SourceLevel },
    /// Only clean, complete, non-preview transfers are eligible for whole-track analysis.
    SourceComplete { token: u64, stream: Stream },
    SourceIncomplete { token: u64 },
    SourceMeasured { token: u64, key: Option<String>, info: Option<loudness::Info> },
    Ready { token: u64, stream: Stream, preview: bool, lines: Vec<lyrics::Line>, format: String, cached: Option<Quality> },
    /// How the playing local file is encoded, read from its header.
    Format { token: u64, format: String },
    Failed { token: u64, message: String },
}

/// The state at launch, with the settings saved last.
pub fn initial_state() -> State {
    state_from_settings(&store::settings())
}

fn state_from_settings(saved: &Value) -> State {
    let pick = |name: &str| saved[name].as_str().unwrap_or("").to_string();
    let netease = saved["netease"].as_bool().unwrap_or(true);
    let heart_mode = saved["heart_mode"].as_bool().unwrap_or(false);
    let ui_font = pick("ui_font").trim().to_string();
    let lyric_font = pick("lyric_font").trim().to_string();
    let track_font = pick("track_font").trim().to_string();
    let custom_fonts = fonts::load_custom_fonts(saved);
    let has_custom_fonts = !custom_fonts.is_empty();
    let font_options = fonts::build_options(
        &custom_fonts,
        &[],
        &[&ui_font, &lyric_font, &track_font],
    );
    let state = State {
        login: Login::Out,
        nickname: String::new(),
        avatar: MediaSource::new(""),
        qr: MediaSource::new(""),
        scanner: String::new(),
        scanner_avatar: MediaSource::new(""),
        // A phone cannot scan a code it shows: the NetEase app on it scans
        // it from the album.
        saves_code: cfg!(any(target_os = "ios", target_os = "android")),
        code_saved: false,
        save_error: String::new(),
        mine: Vec::new(),
        liked_list: None,
        created: Vec::new(),
        has_created: false,
        collected: Vec::new(),
        has_collected: false,
        default_playlist: saved["default_playlist"].as_i64().unwrap_or(0),
        detail: Detail::Page,
        overlay_detail: Detail::Page,
        detail_overlay: false,
        album: None,
        album_scroll_key: String::new(),
        album_songs: Vec::new(),
        album_description: String::new(),
        album_artist: String::new(),
        album_meta: String::new(),
        album_loading: false,
        artist: None,
        artist_scroll_key: String::new(),
        artist_songs: Vec::new(),
        artist_albums: Vec::new(),
        artist_description: String::new(),
        artist_loading: false,
        user: None,
        user_scroll_key: String::new(),
        user_level: 0,
        user_follows: String::new(),
        user_followeds: String::new(),
        user_listen_songs: String::new(),
        user_years: String::new(),
        user_created_playlists: Vec::new(),
        user_has_created_playlists: false,
        user_subscribed_playlists: Vec::new(),
        user_has_subscribed_playlists: false,
        user_top_songs: Vec::new(),
        user_has_top_songs: false,
        user_loading: false,
        user_error: String::new(),
        opened: None,
        opened_scroll_key: String::new(),
        opened_songs: Vec::new(),
        opened_description: String::new(),
        opened_loading: false,
        opened_more: false,
        opened_loaded: 0,
        opened_total: 0,
        opened_owner_id: 0,
        opened_owner: String::new(),
        opened_owner_avatar: MediaSource::new(""),
        opened_meta: String::new(),
        opened_is_default: false,
        opened_has_current: false,
        opened_locate_index: 0,
        opened_locate_tick: 0,
        opened_locating: false,
        order: match pick("order").as_str() {
            "Plays" => SongOrder::Plays,
            "Name" => SongOrder::Name,
            "Artist" => SongOrder::Artist,
            "Added" => SongOrder::Added,
            _ => SongOrder::Default,
        },
        order_reversed: saved["order_reversed"].as_bool().unwrap_or(false),
        show_plays: saved["show_plays"].as_bool().unwrap_or(true),
        opened_owned: false,
        local: Vec::new(),
        has_local: false,
        local_count: 0,
        local_hours: 0,
        local_minutes: 0,
        folders: Vec::new(),
        has_folders: false,
        scanning: false,
        scan_done: 0,
        scan_total: 0,
        auto_matching: false,
        match_done: 0,
        match_total: 0,
        matching: None,
        match_candidates: Vec::new(),
        match_loading: false,
        has_match_candidates: false,
        phone_folder: String::new(),
        history: Vec::new(),
        has_history: false,
        adding: None,
        deleting: None,
        delete_download_url: String::new(),
        delete_download_title: String::new(),
        delete_download_open: false,
        naming: false,
        current: None,
        current_id: 0,
        current_liked: false,
        queue: Vec::new(),
        queue_at: 0,
        play_next_count: 0,
        mode: match pick("mode").as_str() {
            "RepeatOne" => PlayMode::RepeatOne,
            "Shuffle" => PlayMode::Shuffle,
            "Heart" if netease && heart_mode => PlayMode::Heart,
            _ => PlayMode::RepeatAll,
        },
        playing: false,
        buffering: false,
        preview: false,
        profile: None,
        account_scroll_key: String::new(),
        listen_years: Vec::new(),
        has_listen_years: false,
        top_songs: Vec::new(),
        has_top_songs: false,
        top_range: TopRange::All,
        medals: Vec::new(),
        has_medals: false,
        medal_count: 0,
        annual_report: saved["annual_report"].as_bool().unwrap_or(true),
        // On a Mac closing a window has never quit an application.
        on_close: match pick("on_close").as_str() {
            "Background" => CloseAction::Background,
            "Quit" => CloseAction::Quit,
            _ if cfg!(target_os = "macos") => CloseAction::Background,
            _ => CloseAction::Quit,
        },
        desktop: cfg!(not(any(target_os = "android", target_os = "ios", target_os = "tvos", target_os = "watchos"))),
        report_url: String::new(),
        cookie_file: String::new(),
        cookie_domain: ".music.163.com".into(),
        report_close: ".btn-close".into(),
        report_agent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 NeteaseMusic/9.4.30".into(),
        plugins_open: false,
        loudness_enabled: saved["loudness_enabled"].as_bool().unwrap_or(false),
        loudness_provider: pick("loudness_provider"),
        has_gain_plugins: false,
        has_track_actions: false,
        has_player_actions: false,
        plugin_action_song: None,
        plugin_action_player: false,
        plugin_action_token: 0,
        plugins: Vec::new(),
        has_plugins: false,
        offers: Vec::new(),
        has_offers: false,
        offers_loading: false,
        downloads: Vec::new(),
        has_downloads: false,
        current_downloading: false,
        current_download: 0.0,
        format: String::new(),
        lyric_now: String::new(),
        lyric_now_translation: String::new(),
        lyric_now_path: String::new(),
        lyric_now_ruby: String::new(),
        lyric_next_ruby: String::new(),
        lyric_next: String::new(),
        total: "0:00".into(),
        progress: 0.0,
        elapsed: "0:00".into(),
        lyric_lit: -1.0,
        lyric_clock: 0.0,
        lyric_since: 0.0,
        cover_pulse_soft: 0,
        cover_pulse: 0,
        cover_pulse_strong: 0,
        volume: (saved["volume"].as_f64().unwrap_or(0.8).clamp(0.0, 1.0) * 100.0).round() + 0.0,
        lyrics: Vec::new(),
        lyrics_near: Vec::new(),
        has_lyrics: false,
        line: 0,
        scroll_to: 0,
        scroll_tick: 0,
        browsing: false,
        panel: Panel::Lyrics,
        panel_open: false,
        comments_enabled: saved["comments_enabled"].as_bool().unwrap_or(true),
        details_enabled: saved["details_enabled"].as_bool().unwrap_or(true),
        comments: Vec::new(),
        comments_total: 0,
        comments_loading: false,
        comments_more: false,
        details: None,
        details_loading: false,
        netease,
        online_info: saved["online_info"].as_bool().unwrap_or(true),
        report_listening: saved["report_listening"].as_bool().unwrap_or(true),
        heart_mode,
        fm: false,
        fm_on_start: saved["fm_on_start"].as_bool().unwrap_or(false),
        fm_opened: 0,
        android: cfg!(target_os = "android"),
        ios: cfg!(target_os = "ios"),
        windows: cfg!(target_os = "windows"),
        usb_exclusive: saved["usb_exclusive"].as_bool().unwrap_or(false),
        usb_available: crate::audio::exclusive_available(),
        usb_plugged: false,
        usb_refused: false,
        usb_format: String::new(),
        together: saved["together"].as_bool().unwrap_or(false),
        together_open: false,
        together_room: String::new(),
        together_busy: false,
        together_struggling: false,
        together_users: Vec::new(),
        together_alone: false,
        together_link: String::new(),
        quality: match pick("quality").as_str() {
            "Standard" if !cfg!(target_os = "watchos") => Quality::Standard,
            "Higher" if !cfg!(target_os = "watchos") => Quality::Higher,
            "Lossless" => Quality::Lossless,
            "Hires" => Quality::Hires,
            _ => Quality::Exhigh,
        },
        watch_auto_quality: saved["watch_auto_quality"].as_bool().unwrap_or_else(|| {
            cfg!(target_os = "watchos") && matches!(pick("quality").as_str(), "" | "Standard" | "Higher")
        }),
        playback_health: String::new(),
        cache_limit: if cfg!(target_os = "watchos") {
            CacheLimit::Gb10
        } else {
            audio_cache::parse_limit(pick("cache_limit").as_str())
        },
        cache_usage: String::new(),
        cache_limit_text: String::new(),
        watch_supported: {
            #[cfg(target_os = "ios")]
            let supported = watch_link::supported();
            #[cfg(not(target_os = "ios"))]
            let supported = false;
            supported
        },
        watch_syncing: false,
        watch_cache_loading: false,
        watch_cache_used: String::new(),
        watch_cache_rows: Vec::new(),
        has_watch_cache_rows: false,
        show_translation: saved["show_translation"].as_bool().unwrap_or(true),
        show_furigana: saved["show_furigana"].as_bool().unwrap_or(true),
        lyric_size: parse_lyric_size(&pick("lyric_size")),
        lyric_align: parse_lyric_align(&pick("lyric_align")),
        lyric_metrics: lyric_metrics(&parse_lyric_size(&pick("lyric_size"))),
        backdrop: saved["backdrop"].as_bool().unwrap_or(true),
        low_power: match saved["low_power"].as_bool() {
            Some(true) => LowPowerMode::On,
            Some(false) => LowPowerMode::Off,
            None => LowPowerMode::Auto,
        },
        show_format: saved["show_format"].as_bool().unwrap_or(true),
        cover_lyrics: saved["cover_lyrics"].as_bool().unwrap_or(true),
        word_lyrics: saved["word_lyrics"].as_bool().unwrap_or(true),
        hot_search: saved["hot_search"].as_bool().unwrap_or(true),
        desktop_lyrics: saved["desktop_lyrics"].as_bool().unwrap_or(false),
        desktop_lyrics_locked: saved["desktop_lyrics_locked"].as_bool().unwrap_or(false),
        desktop_lyrics_supported: bern::overlay::supported(),
        desktop_style_supported: bern::overlay::supported(),
        desktop_style: desktop_style::load(&saved["desktop_style"]),
        bern_credit: saved["bern_credit"].as_bool().unwrap_or(true),
        bern_link_supported: false,
        github_link_supported: false,
        update_checking: false,
        update_modal_open: false,
        update_version: String::new(),
        update_notes: String::new(),
        update_url: String::new(),
        speaker_lyrics: saved["speaker_lyrics"].as_bool().unwrap_or(true),
        phone: cfg!(any(target_os = "ios", target_os = "android")),
        appearance: match pick("appearance").as_str() {
            "Light" => Appearance::Light,
            "Dark" => Appearance::Dark,
            _ => Appearance::System,
        },
        web_ui_available: false,
        web_ui_enabled: saved["web_ui_enabled"].as_bool().unwrap_or(false),
        web_ui_port: saved["web_ui_port"]
            .as_str()
            .map(str::trim)
            .map(str::to_string)
            .unwrap_or_else(|| DEFAULT_WEB_UI_PORT.into()),
        web_ui_running: false,
        web_ui_local_url: String::new(),
        web_ui_lan_url: String::new(),
        web_ui_can_open: false,
        web_ui_error: String::new(),
        notice: String::new(),
        notice_key: 0,
        has_notice: false,
        error: String::new(),
        error_key: 0,
        has_error: false,
        folder_refused: false,
        folder_refused_key: 0,
        mini_window_supported: cfg!(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux"
        )),
        mini_window: false,
        mini_window_blur: saved["mini_window_blur"].as_bool().unwrap_or(true),
        mini_window_theme: match pick("mini_window_theme").as_str() {
            "Light" => MiniWindowTheme::Light,
            "Dark" => MiniWindowTheme::Dark,
            _ => MiniWindowTheme::Follow,
        },
        mini_window_lyric_effect: match pick("mini_window_lyric_effect").as_str() {
            "None" | "none" => DesktopLyricEffect::None,
            "Outline" | "outline" => DesktopLyricEffect::Outline,
            _ => DesktopLyricEffect::Shadow,
        },
        mini_volume_open: false,
        mini_playlist_open: false,
        mini_playlist_scroll_tick: 0,
        mini_height: MINI_BAR_HEIGHT,
        mini_backdrop: String::new(),
        mini_appearance: String::new(),
        mini_lyric_effect_name: String::new(),
        mini_lyric_size: 12.79,
        mini_lyric_opacity: 1.0,
        mini_lyric_text: "Enji Music".into(),
        mini_queue: Vec::new(),
        mini_has_queue: false,
        ui_font,
        lyric_font,
        track_font,
        fonts_available: false,
        font_options,
        custom_fonts,
        has_custom_fonts,
    };
    let mut state = state;
    sync_mini_derived(&mut state);
    // One read-only pass over the cache directories at launch; nothing is
    // evicted here, so opening the app stays cheap.
    let snapshot = audio_cache::measure(&state.cache_limit);
    state.cache_usage = snapshot.usage_text();
    state.cache_limit_text = snapshot.limit_text();
    state
}

fn sync_mini_derived(s: &mut State) {
    // Mini-window rows duplicate every title and artist in the queue.
    if cfg!(target_os = "watchos") { return; }
    s.mini_height = MINI_BAR_HEIGHT
        + if s.mini_volume_open { MINI_VOLUME_HEIGHT } else { 0.0 }
        + if s.mini_playlist_open { MINI_PLAYLIST_HEIGHT } else { 0.0 };

    let backdrop = if s.mini_window_blur { "acrylic" } else { "solid" };
    if s.mini_backdrop != backdrop {
        s.mini_backdrop.clear();
        s.mini_backdrop.push_str(backdrop);
    }

    let appearance = match s.mini_window_theme {
        MiniWindowTheme::Light => "light",
        MiniWindowTheme::Dark => "dark",
        MiniWindowTheme::Follow => match s.appearance {
            Appearance::Light => "light",
            Appearance::Dark => "dark",
            Appearance::System => "system",
        },
    };
    if s.mini_appearance != appearance {
        s.mini_appearance.clear();
        s.mini_appearance.push_str(appearance);
    }

    let effect = match s.mini_window_lyric_effect {
        DesktopLyricEffect::None => "none",
        DesktopLyricEffect::Shadow => "shadow",
        DesktopLyricEffect::Outline => "outline",
    };
    if s.mini_lyric_effect_name != effect {
        s.mini_lyric_effect_name.clear();
        s.mini_lyric_effect_name.push_str(effect);
    }

    let primary = s.desktop_style.primary_size.clamp(10.0, 72.0);
    s.mini_lyric_size = 11.5 + ((primary - 10.0) / 62.0) * 4.0;
    s.mini_lyric_opacity = s.desktop_style.opacity.clamp(35.0, 100.0) / 100.0;

    let lyric = s.lyric_now.trim();
    let next_text = if !lyric.is_empty() {
        lyric
    } else if let Some(title) = s.current.as_ref().map(|c| c.name.trim()).filter(|t| !t.is_empty()) {
        title
    } else {
        "Enji Music"
    };
    if s.mini_lyric_text != next_text {
        s.mini_lyric_text.clear();
        s.mini_lyric_text.push_str(next_text);
    }

    s.mini_has_queue = !s.queue.is_empty();
    let queue_matches = s.mini_queue.len() == s.queue.len()
        && s.mini_queue.iter().zip(s.queue.iter()).all(|(row, song)| {
            row.index == song.index
                && row.current == (song.index == s.queue_at)
                && row.name == song.name
                && row.artists == song.artists
                && row.duration == song.duration
        });
    if !queue_matches {
        s.mini_queue = s
            .queue
            .iter()
            .map(|song| MiniQueueRow {
                index: song.index,
                name: song.name.clone(),
                artists: song.artists.clone(),
                duration: song.duration.clone(),
                alt: song.index % 2 != 0,
                current: song.index == s.queue_at,
            })
            .collect();
    }
}

fn parse_lyric_size(raw: &str) -> LyricSize {
    match raw {
        "ExtraSmall" => LyricSize::ExtraSmall,
        "Small" => LyricSize::Small,
        "Large" => LyricSize::Large,
        "ExtraLarge" => LyricSize::ExtraLarge,
        _ => LyricSize::Standard,
    }
}

fn parse_lyric_align(raw: &str) -> LyricAlign {
    match raw {
        "Center" => LyricAlign::Center,
        "Trailing" => LyricAlign::Trailing,
        _ => LyricAlign::Leading,
    }
}

fn step_lyric_size(size: &LyricSize, larger: bool) -> LyricSize {
    match (size, larger) {
        (LyricSize::ExtraSmall, false) => LyricSize::ExtraSmall,
        (LyricSize::ExtraSmall, true) => LyricSize::Small,
        (LyricSize::Small, false) => LyricSize::ExtraSmall,
        (LyricSize::Small, true) => LyricSize::Standard,
        (LyricSize::Standard, false) => LyricSize::Small,
        (LyricSize::Standard, true) => LyricSize::Large,
        (LyricSize::Large, false) => LyricSize::Standard,
        (LyricSize::Large, true) => LyricSize::ExtraLarge,
        (LyricSize::ExtraLarge, false) => LyricSize::Large,
        (LyricSize::ExtraLarge, true) => LyricSize::ExtraLarge,
    }
}

fn lyric_metrics(size: &LyricSize) -> LyricMetrics {
    match size {
        LyricSize::ExtraSmall => LyricMetrics {
            desktop_current: 25,
            desktop_other: 20,
            desktop_tr_current: 14,
            desktop_tr_other: 13,
            compact_current: 20,
            compact_other: 16,
            compact_tr: 12,
            padding_y: 8,
        },
        LyricSize::Small => LyricMetrics {
            desktop_current: 28,
            desktop_other: 23,
            desktop_tr_current: 16,
            desktop_tr_other: 14,
            compact_current: 23,
            compact_other: 18,
            compact_tr: 13,
            padding_y: 9,
        },
        LyricSize::Standard => LyricMetrics {
            desktop_current: 32,
            desktop_other: 26,
            desktop_tr_current: 18,
            desktop_tr_other: 16,
            compact_current: 26,
            compact_other: 21,
            compact_tr: 15,
            padding_y: 10,
        },
        LyricSize::Large => LyricMetrics {
            desktop_current: 37,
            desktop_other: 30,
            desktop_tr_current: 21,
            desktop_tr_other: 18,
            compact_current: 30,
            compact_other: 24,
            compact_tr: 17,
            padding_y: 11,
        },
        LyricSize::ExtraLarge => LyricMetrics {
            desktop_current: 43,
            desktop_other: 35,
            desktop_tr_current: 24,
            desktop_tr_other: 21,
            compact_current: 35,
            compact_other: 28,
            compact_tr: 20,
            padding_y: 12,
        },
    }
}

/// The settings of `state` as they are kept.
fn save_settings(state: &State) {
    store::save_settings(&settings_value(state));
}

fn settings_value(state: &State) -> Value {
    let mut map = serde_json::Map::new();
    let mut set = |key: &str, value: Value| {
        map.insert(key.to_string(), value);
    };
    set("volume", json!(state.volume / 100.0));
    set("loudness_enabled", json!(state.loudness_enabled));
    set("loudness_provider", json!(state.loudness_provider));
    set("mode", json!(format!("{:?}", state.mode)));
    set("quality", json!(format!("{:?}", state.quality)));
    set("watch_auto_quality", json!(state.watch_auto_quality));
    set("cache_limit", json!(audio_cache::limit_key(&state.cache_limit)));
    set("show_translation", json!(state.show_translation));
    set("show_furigana", json!(state.show_furigana));
    set("lyric_size", json!(format!("{:?}", state.lyric_size)));
    set("lyric_align", json!(format!("{:?}", state.lyric_align)));
    set("backdrop", json!(state.backdrop));
    set(
        "low_power",
        match state.low_power {
            LowPowerMode::On => Value::Bool(true),
            LowPowerMode::Off => Value::Bool(false),
            LowPowerMode::Auto => Value::Null,
        },
    );
    set("show_format", json!(state.show_format));
    set("cover_lyrics", json!(state.cover_lyrics));
    set("word_lyrics", json!(state.word_lyrics));
    set("hot_search", json!(state.hot_search));
    set("desktop_lyrics", json!(state.desktop_lyrics));
    set("desktop_lyrics_locked", json!(state.desktop_lyrics_locked));
    set("desktop_style", desktop_style::save(&state.desktop_style));
    set("mini_window_blur", json!(state.mini_window_blur));
    set(
        "mini_window_theme",
        json!(format!("{:?}", state.mini_window_theme)),
    );
    set(
        "mini_window_lyric_effect",
        json!(format!("{:?}", state.mini_window_lyric_effect)),
    );
    set("bern_credit", json!(state.bern_credit));
    set("speaker_lyrics", json!(state.speaker_lyrics));
    set(
        "plugins",
        json!(
            state
                .plugins
                .iter()
                .filter(|plugin| plugin.enabled)
                .map(|plugin| plugin.id.clone())
                .collect::<Vec<_>>()
        ),
    );
    set(
        "plugin_writes",
        Value::Object(
            state
                .plugins
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    (
                        p.id.clone(),
                        json!({
                            "playback_control": p.playback_control,
                            "audio_gain": p.audio_gain,
                        }),
                    )
                })
                .collect(),
        ),
    );
    set("appearance", json!(format!("{:?}", state.appearance)));
    set("web_ui_enabled", json!(state.web_ui_enabled));
    set("web_ui_port", json!(state.web_ui_port));
    set("netease", json!(state.netease));
    set("online_info", json!(state.online_info));
    set("comments_enabled", json!(state.comments_enabled));
    set("details_enabled", json!(state.details_enabled));
    set("report_listening", json!(state.report_listening));
    set("annual_report", json!(state.annual_report));
    set("on_close", json!(format!("{:?}", state.on_close)));
    set("heart_mode", json!(state.heart_mode));
    set("fm_on_start", json!(state.fm_on_start));
    set("usb_exclusive", json!(state.usb_exclusive));
    set("together", json!(state.together));
    set("order", json!(format!("{:?}", state.order)));
    set("order_reversed", json!(state.order_reversed));
    set("show_plays", json!(state.show_plays));
    set("default_playlist", json!(state.default_playlist));
    set("ui_font", json!(state.ui_font));
    set("lyric_font", json!(state.lyric_font));
    set("track_font", json!(state.track_font));
    set("custom_fonts", fonts::save_custom_fonts(&state.custom_fonts));
    Value::Object(map)
}

/// How long to wait before each new try at a song's address, all told a
/// few seconds, as long as a refusal has been seen to last.
const SONG_URL_WAITS: [Duration; 9] = [
    Duration::from_millis(200),
    Duration::from_millis(300),
    Duration::from_millis(500),
    Duration::from_millis(700),
    Duration::from_millis(1000),
    Duration::from_millis(1000),
    Duration::from_millis(1500),
    Duration::from_millis(1500),
    Duration::from_millis(2000),
];

/// `call` until it is not refused, waiting `waits` between tries. NetEase
/// can answer a call for a song's address with code -460, "your network
/// looks risky", and give the address on another try; the client reports
/// any such code as an invalid parameter, which these calls, with their
/// fixed parameters, never have.
async fn retried<T, F: Future<Output = Result<T, NcmError>>>(waits: &[Duration], mut call: impl FnMut() -> F) -> Result<T, NcmError> {
    for wait in waits {
        match call().await {
            Err(NcmError::InvalidParam(_)) => tokio::time::sleep(*wait).await,
            answer => return answer,
        }
    }
    call().await
}

/// The answer to where the song `name` plays from, or what to tell the
/// listener: a refusal is tried again, and shown only if it lasts.
pub(crate) async fn song_url(client: &ApiClient, name: &str, id: &str, level: &str) -> Result<ApiResponse, String> {
    let mut query = Query::new().param("id", id).param("level", level);
    // The client's cookies call it a Windows PC, on every system. Beside
    // them its default user agent, an iPhone's, gets half of these calls
    // refused; this one none in thirty.
    query.ua = Some(choose_user_agent("api", "pc").to_string());
    retried(&SONG_URL_WAITS, || client.song_url_v1(&query)).await.map_err(|e| match e {
        NcmError::InvalidParam(_) => format!("网易云暂时取不到《{name}》的音源，请稍后再试"),
        e => format!("取不到《{name}》的音源：{e}"),
    })
}

struct TrackAddress {
    url: String,
    preview: bool,
    format: String,
    key: Option<String>,
    #[cfg(any(target_os = "watchos", test))]
    cache_quality: Option<Quality>,
}

async fn resolve_track(client: &ApiClient, song: &Song, quality: &Quality) -> Result<TrackAddress, String> {
    let level = audio_cache::quality_tag(quality);
    let reply = song_url(client, &song.name, &param(song.id), level).await?;
    let data = &reply.body["data"][0];
    let url = data["url"].as_str().filter(|s| !s.is_empty())
        .ok_or_else(|| format!("《{}》暂时不能播放", song.name))?;
    Ok(TrackAddress {
        url: url.to_owned(),
        preview: !data["freeTrialInfo"].is_null(),
        format: streamed(data),
        key: loudness::online_key(song.id, data),
        #[cfg(any(target_os = "watchos", test))]
        cache_quality: match data["level"].as_str() {
            None => Some(quality.clone()),
            Some(value) if value == level => Some(quality.clone()),
            Some("exhigh") => Some(Quality::Exhigh),
            Some("lossless") => Some(Quality::Lossless),
            Some("hires") => Some(Quality::Hires),
            _ => None,
        },
    })
}

fn quality_label(tag: &str) -> &'static str {
    match tag {
        "standard" => "标准",
        "higher" => "较高",
        "exhigh" => "极高",
        "lossless" => "无损",
        "hires" => "Hi-Res",
        _ => "歌曲",
    }
}

/// The watch's cache listing, read as rows for the phone and a total.
fn parse_watch_cache(reply: String) -> Result<(Vec<enji::WatchCacheRow>, String), String> {
    let body: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    if body["error"].as_str().is_some() {
        return Err(String::from("手表没有返回缓存信息"));
    }
    let mut rows = Vec::new();
    for row in body["rows"].as_array().unwrap_or(&Vec::new()) {
        let key = row["key"].as_str().unwrap_or("").to_string();
        if key.is_empty() {
            continue;
        }
        // `s{id}_{quality}`: read it back so the phone shows a song, not a key.
        let key_text = key.trim_start_matches('s').to_string();
        let (id, tag) = key_text.split_once('_').unwrap_or((&key_text, ""));
        let quality_label = quality_label(tag);
        rows.push(enji::WatchCacheRow {
            key,
            label: format!("歌曲 {id} · {quality_label}"),
            size: audio_cache::format_bytes(row["bytes"].as_u64().unwrap_or(0)),
        });
    }
    let used = audio_cache::format_bytes(body["used"].as_u64().unwrap_or(0));
    Ok((rows, used))
}

/// Writes the shared state and wakes the engine.
#[derive(Clone)]
struct Shared {
    state: Arc<Mutex<State>>,
    waker: Option<Waker>,
    /// The state changed since the engine last took it in.
    changed: Arc<AtomicBool>,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut State)) {
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut state);
            sync_mini_derived(&mut state);
        }
        self.changed.store(true, Ordering::Release);
        if let Some(waker) = &self.waker {
            waker.wake();
        }
    }

    /// Change what moves many times a second. The core's state, with every
    /// list in it, stays out of this: it costs too much to send so often.
    fn live(&self, change: impl FnOnce(&mut enji_kit::live::Live)) {
        if !enji_kit::live::update(change) {
            return;
        }
        if let Some(waker) = &self.waker {
            waker.wake();
        }
    }

    fn read<T>(&self, read: impl FnOnce(&State) -> T) -> T {
        read(&self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn tell(&self, message: impl Into<String>) {
        let message = message.into();
        // One at a time: the newest says what just happened.
        self.update(|s| {
            s.notice = message;
            s.notice_key += 1;
            s.has_notice = true;
            s.has_error = false;
        });
    }

    fn fail(&self, message: impl Into<String>) {
        let message = message.into();
        self.update(|s| {
            s.error = message;
            s.error_key += 1;
            s.has_error = true;
            s.has_notice = false;
        });
    }
}

struct LocalReader {
    url: String,
    stream: Stream,
    done: Arc<(Mutex<bool>, Condvar)>,
}

struct DoneGuard(Arc<(Mutex<bool>, Condvar)>);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
        *done = true;
        cvar.notify_all();
    }
}

struct Worker {
    #[cfg(any(target_os = "watchos", test))]
    watch: watch_stream::Playback,
    #[cfg(any(target_os = "watchos", test))]
    watch_clock: bool,
    http: crate::http::Client,
    jobs: mpsc::UnboundedSender<Job>,
    shared: Shared,
    audio: Audio,
    normalization: Normalization,
    queue_revision: u64,
    lyrics_revision: u64,
    menu_playback: Option<u64>,
    uid: i64,
    signing_in: Option<JoinHandle<()>>,
    queue: Vec<Song>,
    at: usize,
    /// Each song started gets a new token; late answers for an older one
    /// are dropped.
    token: u64,
    /// The token of the song last counted as played.
    counted: u64,
    /// Songs that failed one after the other, so a list of grey songs does
    /// not skip forever.
    failures: u32,
    lines: Vec<lyrics::Line>,
    position: f64,
    paused: bool,
    /// The song downloading, stopped when another starts.
    stream: Option<Stream>,
    /// Active local-file reader thread, tracked so its OS file handle can be
    /// deterministically closed before deleting the file on Windows.
    local_reader: Option<LocalReader>,
    /// The lyrics are being scrolled by hand right now, and when that last
    /// stopped.
    scrolling: bool,
    scrolled_at: Instant,
    /// The queue's shuffled order, kept as Misuzu Music keeps it.
    shuffle: Shuffle,
    /// Consecutive Play Next requests immediately after `at`, latest first.
    play_next_count: usize,
    /// The songs whose comments and details are loaded, and the comment
    /// page reached.
    comments_for: i64,
    comments_page: u32,
    details_for: i64,
    comments_generation: u64,
    details_generation: u64,
    /// The songs the account likes.
    liked: HashSet<i64>,
    pending_likes: HashSet<i64>,
    /// The volume before muting, to come back to.
    unmuted: f64,
    /// The local library as it is kept.
    library: local::Library,
    /// The NetEase songs of the downloaded files.
    downloaded: downloads::Index,
    /// The playing song's cover for the system's now playing, by the token
    /// of the song it is for.
    now_artwork: Option<(u64, Arc<Vec<u8>>)>,
    /// What was last sent to an external speaker screen, for which song token.
    speaker_shown: Option<(u64, String)>,
    /// The enabled plugins, running.
    plugins: plugins::Plugins,
    /// The ids of the enabled plugins, kept in the settings.
    enabled_plugins: Vec<String>,
    /// Debounce disk writes while dragging sliders in desktop lyrics style controls.
    desktop_save_after: Option<Instant>,
    /// What the plugin market lists.
    listings: Vec<plugins::Listing>,
    /// The overlays plugins put up, to take down with them.
    plugin_overlays: std::collections::HashSet<String>,
    /// Transient in-memory desktop lyric color overrides from running plugins (last writer wins).
    desktop_lyric_colors: Vec<(String, Option<i64>, Option<i64>)>,
    /// How many beats the plugins heard of.
    beats_told: u32,
    /// When the plugins last heard the music.
    plugins_heard: Instant,
    /// When visual animation plugins last received a frame tick.
    plugins_framed: Instant,
    /// Monotonic origin for plugin animation frame timestamps.
    plugins_started: Instant,
    /// Cached system taskbar theme (`true` = light taskbar, `false` = dark).
    taskbar_light: bool,
    /// When the system taskbar theme was last polled for running plugins.
    taskbar_theme_checked: Instant,
    /// What was played, the latest first.
    history: Vec<Entry>,
    /// What was listened to, for the account's record on NetEase.
    listens: listens::Listens,
    /// What the account listened to most, of all time and this week.
    top_all: Vec<Song>,
    top_week: Vec<Song>,
    /// Where playback stands, kept for the next launch.
    resume: resume::Resume,
    /// Opened with the song left last time: how far it was, until it plays.
    left_at: Option<f64>,
    // Do not show Play as successful while watchOS is still routing audio.
    output_pending: Option<(u64, Instant)>,
    /// Where to go once the song that is starting has loaded.
    start_at: Option<f64>,
    /// Changing the encoding of a track isn't another play in history.
    source_recorded: bool,
    /// The playlist the queue was started from; 0 for any other list.
    queue_list: i64,
    /// When the listening reports were last sent.
    reported_at: Instant,
    /// What played before the heart mode: the queue and its playlist.
    before_heart: Option<(Vec<Song>, i64)>,
    /// The heart mode asked NetEase for songs, and has some.
    heart_asking: bool,
    heart_filled: bool,
    /// A heart-mode seed waiting for the account's playlists to load.
    heart_pending: Option<i64>,
    fm_asking: bool,
    /// What comes back starts the roaming, rather than going on with it.
    fm_starting: bool,
    /// The next song was asked for before NetEase sent any.
    fm_waiting: bool,
    /// It may start by itself, once, as the app opens.
    fm_on_start_due: bool,
    /// Where a seek is going, and when it was asked.
    seeking: Option<(f64, Instant)>,
    /// The room listened together in.
    room: Option<together::Room>,
    /// Its reports, sent in order by a task of their own.
    room_reports: Option<mpsc::UnboundedSender<together::Report>>,
    /// The room was asked for its state.
    room_reading: bool,
    /// What happens now comes from the room: it is not reported back.
    following: bool,
    /// Where the room's song should be once it has started here.
    room_pending: Option<(u64, together::Command, i64)>,
    /// The song ended and the other side moves the room on.
    room_song_ended: Option<Instant>,
    /// A playlist to play once its songs arrive.
    play_opened: Option<i64>,
    /// The `(song, quality)` key of the audio playing now, so cache eviction
    /// and the phone's cleanup never delete it.
    playing_key: Option<String>,
    /// The last automatic cache prune, so trimming never runs often.
    last_prune: Option<Instant>,
    /// The songs the modules list: today's songs, what a search found in
    /// NetEase and in the local music.
    daily: Vec<Song>,
    results: Vec<Song>,
    local_results: Vec<Song>,
    /// Detail stacks for the base pages and any full-screen overlay above them.
    details: DetailStacks,
    /// Local files are being matched with NetEase in the background.
    auto_matching: bool,
    /// A scan is reading the folders; another was asked for meanwhile.
    scanning: bool,
    scan_again: bool,
    /// When the library was last shown while a scan reads.
    shown_at: Instant,
    /// The playlists opened before, by the account and the list.
    kept: Arc<Mutex<HashMap<(i64, i64), playlist::CachedPlaylist>>>,
    /// Active background task loading the open playlist, aborted on switch or close.
    open_task: Option<JoinHandle<()>>,
    /// Generation counter for playlist opens so late messages from aborted tasks are dropped.
    open_generation: u64,
    /// Playlist whose background load was interrupted before completion, reloaded if returned to.
    open_incomplete: Option<i64>,
    /// All track ids reported by the open playlist's `outline()`, used while batches stream in.
    opened_track_ids: HashSet<i64>,
    /// Queued `(playlist_id, song_id)` locate request waiting for streaming batches or final sort.
    pending_playlist_locate: Option<(i64, i64)>,
    /// Last located `(playlist_id, song_id, row_index)` so repeated clicks cycle duplicate tracks.
    last_playlist_locate: Option<(i64, i64, i64)>,
    /// Playlists whose cached tracks changed locally and must diff on next open.
    dirty_playlists: std::collections::HashSet<(i64, i64)>,
    /// Last observed `(available, status)` from `bern::web_ui`.
    web_ui_observed: (bool, bern::web_ui::Status),
    /// Short grace window after requesting `bern::window::open("mini")` so
    /// `tick()` does not flip `mini_window` back to false before the UI thread
    /// registers the newly opened window.
    mini_opening_until: Option<Instant>,
    /// System-installed font family names enumerated at startup.
    system_fonts: Vec<String>,
    /// Last observed host UI language tag so the "Follow System" font option stays localized.
    ui_lang_observed: String,
}

pub struct PlaylistBatch {
    id: i64,
    generation: u64,
    info: Value,
    songs: Vec<Song>,
    total: usize,
    replace_all: bool,
    first_screen: bool,
    finished: bool,
    presorted: bool,
    start_order: SongOrder,
    start_reversed: bool,
    canonical: Option<Vec<Song>>,
    changed: i64,
}

fn parse_web_ui_port(raw: &str) -> Result<(u16, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((0, String::new()));
    }
    if trimmed == "0" {
        return Ok((0, "0".into()));
    }
    if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err("端口需为 1–65535 的数字，或留空自动分配".into());
    }
    match trimmed.parse::<u16>() {
        Ok(0) => Ok((0, "0".into())),
        Ok(port) => Ok((port, port.to_string())),
        Err(_) => Err("端口需为 1–65535 的数字，或留空自动分配".into()),
    }
}

fn lan_web_ui_url(port: u16) -> String {
    let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") else {
        return String::new();
    };
    if socket.connect("8.8.8.8:80").is_err() {
        return String::new();
    }
    let Ok(std::net::SocketAddr::V4(addr)) = socket.local_addr() else {
        return String::new();
    };
    let ip = *addr.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        return String::new();
    }
    format!("http://{ip}:{port}/")
}

fn sync_web_ui_state(shared: &Shared, available: bool, status: &bern::web_ui::Status) {
    if !available {
        shared.update(|s| {
            s.web_ui_available = false;
            s.web_ui_running = false;
            s.web_ui_local_url.clear();
            s.web_ui_lan_url.clear();
            s.web_ui_can_open = false;
            s.web_ui_error.clear();
        });
        return;
    }
    match status {
        bern::web_ui::Status::Running { port } => {
            let local_url = format!("http://127.0.0.1:{port}/");
            let lan_url = lan_web_ui_url(*port);
            let can_open = bern::platform::can_open_local_http(&local_url);
            shared.update(|s| {
                s.web_ui_available = true;
                s.web_ui_running = true;
                s.web_ui_local_url = local_url;
                s.web_ui_lan_url = lan_url;
                s.web_ui_can_open = can_open;
                s.web_ui_error.clear();
            });
        }
        bern::web_ui::Status::Failed(err) => {
            let err = err.clone();
            shared.update(|s| {
                s.web_ui_available = true;
                s.web_ui_running = false;
                s.web_ui_local_url.clear();
                s.web_ui_lan_url.clear();
                s.web_ui_can_open = false;
                s.web_ui_error = err;
            });
        }
        bern::web_ui::Status::Stopped => {
            shared.update(|s| {
                s.web_ui_available = true;
                s.web_ui_running = false;
                s.web_ui_local_url.clear();
                s.web_ui_lan_url.clear();
                s.web_ui_can_open = false;
                s.web_ui_error.clear();
            });
        }
    }
}

fn apply_web_ui(shared: &Shared) -> bern::web_ui::Status {
    let available = bern::web_ui::available();
    let (enabled, port_raw) = shared.read(|s| (s.web_ui_enabled, s.web_ui_port.clone()));
    if enabled {
        match parse_web_ui_port(&port_raw) {
            Ok((port, _)) => {
                bern::web_ui::set(Some(bern::web_ui::Options { port, routes: None }));
            }
            Err(err) => {
                bern::web_ui::set(None);
                let status = bern::web_ui::Status::Failed(err);
                sync_web_ui_state(shared, available, &status);
                return status;
            }
        }
    } else {
        bern::web_ui::set(None);
    }
    let status = bern::web_ui::status();
    sync_web_ui_state(shared, available, &status);
    status
}

/// Detail stacks for the base pages and a full-screen overlay (such as phone
/// search) sitting over them, so opening an overlay from a subpage starts
/// clean without discarding the subpage underneath.
#[derive(Default)]
struct DetailStacks {
    base: Vec<(Detail, i64)>,
    overlay: Vec<(Detail, i64)>,
    overlay_active: bool,
}

impl DetailStacks {
    fn base_detail(&self) -> Detail {
        self.base.last().map_or(Detail::Page, |(kind, _)| kind.clone())
    }

    fn overlay_detail(&self) -> Detail {
        self.overlay.last().map_or(Detail::Page, |(kind, _)| kind.clone())
    }

    /// The entry whose payload should be loaded in shared state: the overlay's
    /// top while the overlay has pushed a detail, otherwise the page's top.
    fn active_top(&self) -> Option<(Detail, i64)> {
        if self.overlay_active && !self.overlay.is_empty() {
            self.overlay.last().cloned()
        } else {
            self.base.last().cloned()
        }
    }

    fn push(&mut self, kind: Detail, id: i64) {
        let target = if self.overlay_active { &mut self.overlay } else { &mut self.base };
        if target.last() != Some(&(kind.clone(), id)) {
            target.push((kind, id));
        }
    }

    fn pop(&mut self) -> bool {
        if self.overlay_active {
            self.overlay.pop().is_some()
        } else {
            self.base.pop().is_some()
        }
    }

    fn set_overlay(&mut self, active: bool) -> bool {
        if self.overlay_active == active {
            return false;
        }
        self.overlay_active = active;
        self.overlay.clear();
        true
    }

    fn clear(&mut self) {
        self.base.clear();
        self.overlay.clear();
    }

    fn remove_kind(&mut self, kind: &Detail) {
        self.base.retain(|(entry, _)| entry != kind);
        self.overlay.retain(|(entry, _)| entry != kind);
    }
}

/// The NetEase song a local file is.
pub struct Found {
    id: i64,
    album: i64,
    artist: i64,
    cover: String,
}

/// A song in the play history.
struct Entry {
    song: Song,
    /// When it last played, in milliseconds since 1970.
    at: i64,
    plays: i64,
}

/// How many songs the play history keeps.
const HISTORY: usize = 200;
/// How close to a seek's target the player must say it is, and how long it
/// is waited for.
const SEEK_ARRIVED: f64 = 3.0;
const SEEK_WAIT: Duration = Duration::from_secs(20);
/// How long after a song ended the side that follows waits to be moved on.
const ROOM_MOVES_ON: Duration = Duration::from_secs(3);
/// Where NetEase's web player sends what it played, and the page it says
/// it comes from: from anywhere else the log is taken and then ignored.
const LOG_URL: &str = "https://clientlogusf.music.163.com/weapi/feedback/weblog";
const LOG_PAGE: &str = "https://music.163.com";
/// How soon listening reports that could not be sent are tried again.
const REPORT_AGAIN: Duration = Duration::from_secs(300);

fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

/// When a song was played, as the history shows it: the time today, the
/// day before as yesterday, the date before that.
fn when(at: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(time) = Local.timestamp_millis_opt(at).single() else { return String::new() };
    let today = Local::now().date_naive();
    let day = time.date_naive();
    if day == today {
        time.format("%H:%M").to_string()
    } else if Some(day) == today.pred_opt() {
        format!("昨天 {}", time.format("%H:%M"))
    } else if day.year() == today.year() {
        time.format("%m-%d").to_string()
    } else {
        time.format("%Y-%m-%d").to_string()
    }
}

pub async fn run(
    mut receive: mpsc::UnboundedReceiver<Job>,
    jobs: mpsc::UnboundedSender<Job>,
    state: Arc<Mutex<State>>,
    changed: Arc<AtomicBool>,
    waker: Option<Waker>,
) {
    let shared = Shared { state, waker, changed };
    let opens_links = bern::platform::can_open_https(BERN_HOMEPAGE);
    let github_links = bern::platform::can_open_https(update::GITHUB_REPO_URL);
    let web_ui_available = bern::web_ui::available();
    let saved_custom_fonts = shared.read(|s| s.custom_fonts.clone());
    let init_fonts = fonts::initialize(&saved_custom_fonts);
    let ui_lang_observed = bern::platform::ui_language();
    shared.update(|s| {
        s.bern_link_supported = opens_links;
        s.github_link_supported = github_links;
        s.desktop_style_supported = bern::overlay::supported();
        s.desktop_lyrics_supported = bern::overlay::supported();
        s.web_ui_available = web_ui_available;
        s.fonts_available = init_fonts.fonts_available;
        s.custom_fonts = init_fonts.custom_fonts;
        s.has_custom_fonts = !s.custom_fonts.is_empty();
        s.font_options = fonts::build_options(
            &s.custom_fonts,
            &init_fonts.system_fonts,
            &[&s.ui_font, &s.lyric_font, &s.track_font],
        );
        if init_fonts.cleaned {
            save_settings(s);
        }
    });
    if shared.read(|s| s.web_ui_enabled) {
        apply_web_ui(&shared);
    }
    let web_ui_observed = (bern::web_ui::available(), bern::web_ui::status());
    let (volume, exclusive) = shared.read(|s| (s.volume, s.usb_exclusive));
    let cookie = store::cookie();
    #[cfg(target_os = "watchos")]
    let audio_jobs = jobs.clone();
    let mut worker = Worker {
        #[cfg(any(target_os = "watchos", test))]
        watch: watch_stream::Playback::default(),
        #[cfg(any(target_os = "watchos", test))]
        watch_clock: false,
        http: crate::http::Client::builder()
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)")
            .build()
            .unwrap_or_default(),
        jobs,
        shared,
        audio: Audio::start(
            (volume / 100.0) as f32, exclusive,
            #[cfg(target_os = "watchos")]
            move || { let _ = audio_jobs.send(Job::AudioChanged); },
        ),
        normalization: Normalization::load(),
        queue_revision: 0,
        lyrics_revision: 0,
        menu_playback: None,
        uid: 0,
        signing_in: None,
        queue: Vec::new(),
        at: 0,
        token: 0,
        counted: 0,
        failures: 0,
        lines: Vec::new(),
        position: 0.0,
        paused: false,
        stream: None,
        local_reader: None,
        scrolling: false,
        scrolled_at: Instant::now(),
        shuffle: Shuffle::default(),
        play_next_count: 0,
        comments_for: 0,
        comments_page: 0,
        details_for: 0,
        comments_generation: 0,
        details_generation: 0,
        liked: Default::default(),
        pending_likes: HashSet::new(),
        unmuted: if volume >= 1.0 { volume } else { 80.0 },
        library: local::Library::load(),
        downloaded: downloads::Index::load(),
        now_artwork: None,
        speaker_shown: None,
        plugins: plugins::Plugins::default(),
        enabled_plugins: store::settings()["plugins"]
            .as_array()
            .map(|ids| ids.iter().filter_map(|id| id.as_str().map(String::from)).collect())
            .unwrap_or_default(),
        desktop_save_after: None,
        listings: Vec::new(),
        plugin_overlays: std::collections::HashSet::new(),
        desktop_lyric_colors: Vec::new(),
        beats_told: 0,
        plugins_heard: Instant::now(),
        plugins_framed: Instant::now(),
        plugins_started: Instant::now(),
        taskbar_light: bern::overlay::taskbar_light(),
        taskbar_theme_checked: Instant::now(),
        history: Vec::new(),
        listens: listens::Listens::load(),
        top_all: Vec::new(),
        top_week: Vec::new(),
        resume: resume::Resume::default(),
        left_at: None,
        output_pending: None,
        start_at: None,
        source_recorded: false,
        queue_list: 0,
        reported_at: Instant::now(),
        before_heart: None,
        heart_asking: false,
        heart_filled: false,
        heart_pending: None,
        fm_asking: false,
        fm_starting: false,
        fm_waiting: false,
        fm_on_start_due: true,
        seeking: None,
        room: None,
        room_reports: None,
        room_reading: false,
        following: false,
        room_pending: None,
        room_song_ended: None,
        play_opened: None,
        playing_key: None,
        last_prune: None,
        daily: Vec::new(),
        results: Vec::new(),
        local_results: Vec::new(),
        details: DetailStacks::default(),
        auto_matching: false,
        scanning: false,
        scan_again: false,
        shown_at: Instant::now(),
        kept: Default::default(),
        open_task: None,
        open_generation: 0,
        open_incomplete: None,
        opened_track_ids: HashSet::new(),
        pending_playlist_locate: None,
        last_playlist_locate: None,
        dirty_playlists: Default::default(),
        web_ui_observed,
        mini_opening_until: None,
        system_fonts: init_fonts.system_fonts,
        ui_lang_observed,
    };
    worker.load_history();
    if let Some(folder) = store::phone_music_dir() {
        let _ = std::fs::create_dir_all(&folder);
        worker.library.folders = vec![local::Folder::new(local::file_url(&folder))];
        worker.shared.update(|s| s.phone_folder = folder.to_string_lossy().to_string());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "tvos", target_os = "watchos")))]
    if !worker.library.default_music_seeded {
        worker.library.default_music_seeded = true;
        if let Some(music) = dirs::audio_dir().filter(|dir| dir.is_dir()) {
            let url = local::file_url(&music);
            if !worker.library.folders.iter().any(|folder| folder.url == url) {
                worker.library.folders.push(local::Folder::new(url));
            }
        }
        worker.library.save();
    }
    #[cfg(not(target_os = "watchos"))]
    {
        worker.publish_library();
        worker.open_left();
        worker.start_plugins();
        worker.rescan();
    }
    #[cfg(target_os = "watchos")]
    {
        crate::watch_media::listen(worker.jobs.clone());
        worker.open_left();
    }
    if cookie.is_some() && worker.shared.read(|s| s.netease) {
        worker.fetch_account(false);
    } else if worker.in_heart_mode() {
        worker.set_mode(PlayMode::RepeatAll);
    }
    worker.refresh();
    let mut tick = tokio::time::interval(Duration::from_millis(if cfg!(target_os = "watchos") { 1000 } else { 200 }));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Plugins hear the music's loudness and answer more often than that:
    // often enough for a pulse to land on the beat.
    let mut quick = tokio::time::interval(Duration::from_millis(25));
    let mut words = tokio::time::interval(Duration::from_millis(40));
    #[cfg(target_os = "watchos")]
    words.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        #[cfg(target_os = "watchos")]
        let hold = watch_stream::hold_timeout(worker.watch.held_since);
        #[cfg(not(target_os = "watchos"))]
        let hold = std::future::pending::<()>();
        #[cfg(target_os = "watchos")]
        let animate = worker.watch_clock && !worker.paused;
        #[cfg(not(target_os = "watchos"))]
        let animate = true;
        tokio::select! {
            _ = hold => {
                #[cfg(target_os = "watchos")]
                if worker.watch.held_since.take().is_some() && worker.paused
                    && worker.stream.as_ref().is_some_and(|s| !s.is_complete())
                {
                    worker.stop_loading();
                }
            },
            job = receive.recv() => match job {
                Some(job) => worker.handle(job),
                None => break,
            },
            _ = tick.tick(), if !cfg!(target_os = "watchos")
                || (!worker.paused && !worker.queue.is_empty())
                || worker.output_pending.is_some() || worker.room.is_some() => worker.tick(),
            _ = quick.tick(), if !worker.plugins.is_empty() => worker.plugin_tick(),
            _ = words.tick(), if animate && worker.lines.iter().any(|line| !line.words.is_empty()) => worker.word_tick(),
        }
    }
}

/// How far the song's place may stray from the clock of the sung words
/// before they are told: the place itself only moves every few hundredths.
const CLOCK_SLACK: f64 = 0.15;

fn unix_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
}

/// How often plugins hear the music's loudness between beats.
const HEARD_EVERY: Duration = Duration::from_millis(100);
/// Cadence for visual animation frames delivered to opted-in overlay plugins (~40 fps).
const FRAME_EVERY: Duration = Duration::from_millis(24);

/// How far through a song `position` is, in steps a slider shows: a finer
/// change would only have the screen laid out again.
fn progress_at(position: f64, length: f64) -> f64 {
    if length > 0.0 {
        ((position / length).clamp(0.0, 1.0) * 500.0).round() / 500.0
    } else {
        0.0
    }
}

fn param(value: impl ToString) -> String {
    value.to_string()
}

#[cfg(any(target_os = "watchos", test))]
fn watch_remote_command(
    command: bern::now_playing::Command,
    sync_paused: impl FnOnce() -> bool,
) -> bern::now_playing::Command {
    use bern::now_playing::Command;
    // AudioChanged and headset commands have different senders. Consume any
    // published interruption before resolving Toggle for both metrics and playback.
    match command {
        Command::Play | Command::Pause => {
            sync_paused();
            command
        }
        Command::Toggle => if sync_paused() { Command::Play } else { Command::Pause },
        _ => command,
    }
}

impl Worker {
    fn handle(&mut self, job: Job) {
        match job {
            #[cfg(target_os = "watchos")]
            Job::AudioChanged => self.tick(),
            #[cfg(target_os = "watchos")]
            Job::WatchRemote(command) => {
                use bern::now_playing::Command;
                let command = watch_remote_command(command, || {
                    self.tick();
                    self.paused
                });
                match command {
                    Command::Play => crate::watch_health::HEALTH.remote(true),
                    Command::Pause => crate::watch_health::HEALTH.remote(false),
                    _ => {}
                }
                self.media_command(command);
            }
            #[cfg(any(target_os = "watchos", test))]
            Job::WatchRate { token, bytes_per_sec } => {
                if token == self.token { self.watch.link.observe(bytes_per_sec); }
            }
            Job::AutoQuality => {
                #[cfg(any(target_os = "watchos", test))]
                if !self.shared.read(|s| s.watch_auto_quality) {
                    self.watch.cancel_next();
                    self.shared.update(|s| {
                        s.watch_auto_quality = true;
                        save_settings(s);
                    });
                }
            }
            Job::PlaybackHealth => {
                #[cfg(any(target_os = "watchos", test))]
                self.shared.update(|s| s.playback_health = crate::watch_health::HEALTH.summary());
            }
            Job::WatchClock(visible) => {
                #[cfg(any(target_os = "watchos", test))]
                {
                    self.watch_clock = visible;
                    if visible {
                        let length = self.queue.get(self.at).map_or(0.0, |song| song.seconds);
                        self.shared.live(|live| {
                            live.progress = progress_at(self.position, length);
                            live.elapsed = convert::clock(self.position);
                        });
                    }
                }
                #[cfg(not(any(target_os = "watchos", test)))]
                let _ = visible;
            }
            #[cfg(any(target_os = "watchos", test))]
            Job::WatchFallback { token, previous, ids } => self.substitute_cached(token, previous, ids),
            Job::Refresh => {
                if self.uid <= 0 && store::cookie().is_some() {
                    self.fetch_account(false);
                } else if cfg!(target_os = "watchos") && self.uid <= 0 {
                    self.shared.fail("请先扫码登录");
                } else {
                    self.refresh();
                }
            }
            Job::SignIn => {
                if self.shared.read(|s| s.login != Login::In) {
                    self.show_code();
                }
            }
            Job::CancelSignIn => {
                if let Some(task) = self.signing_in.take() {
                    task.abort();
                }
                self.shared.update(|s| s.login = Login::Out);
            }
            Job::SaveCode => self.save_code(),
            Job::SignOut => {
                #[cfg(target_os = "watchos")]
                self.watch.cancel_next();
                self.cancel_open();
                self.open_incomplete = None;
                store::forget_cookie();
                enji_kit::set_cookie(None);
                self.leave_room();
                self.uid = 0;
                self.pending_likes.clear();
                self.listens.forget();
                if self.in_heart_mode() {
                    self.set_mode(PlayMode::RepeatAll);
                }
                self.liked.clear();
                self.details.remove_kind(&Detail::Account);
                self.sync_details();
                self.shared.update(|s| {
                    s.login = Login::Out;
                    s.current_liked = false;
                    s.nickname.clear();
                    s.avatar = MediaSource::new("");
                    s.profile = None;
                    s.account_scroll_key.clear();
                    s.listen_years.clear();
                    s.has_listen_years = false;
                    s.top_songs.clear();
                    s.has_top_songs = false;
                    s.medals.clear();
                    s.has_medals = false;
                    s.medal_count = 0;
                    s.mine.clear();
                    sort_playlists(s);
                });
                self.show_now_playing(None);
            }
            Job::SignedIn(cookie) => {
                if let Err(e) = store::save_cookie(&cookie) {
                    self.shared.fail(format!("无法保存登录状态：{e}"));
                }
                self.signing_in = None;
                enji_kit::set_cookie(Some(cookie));
                // Signing in is not the app opening.
                self.fm_on_start_due = false;
                self.fetch_account(true);
            }
            Job::Account(uid) => {
                if self.uid != uid {
                    #[cfg(target_os = "watchos")]
                    self.watch.queue_changed();
                    self.liked.clear();
                    self.pending_likes.clear();
                }
                self.uid = uid;
                self.shared.update(|s| s.account_scroll_key = scroll_key("account", uid));
                if std::mem::take(&mut self.fm_on_start_due) && self.shared.read(|s| s.fm_on_start && s.netease) {
                    self.shared.update(|s| s.fm_opened += 1);
                    self.start_fm();
                }
                self.refresh();
                self.load_likes();
                self.load_plays();
                self.report_listens();
                self.find_room();
                self.show_now_playing(None);
            }
            Job::AccountExpired => {
                #[cfg(target_os = "watchos")]
                self.watch.queue_changed();
                self.uid = 0;
                self.pending_likes.clear();
                self.heart_pending = None;
                if self.in_heart_mode() {
                    self.set_mode(PlayMode::RepeatAll);
                }
            }
            Job::PlaylistsRefreshed => {
                if self.in_heart_mode() {
                    if let Some(seed) = self.heart_pending.take() {
                        if self.heart_pid() > 0 {
                            self.ask_heart(seed);
                        }
                    }
                }
            }
            Job::Counted => self.show_counts(),
            Job::SetReportListening(on) => {
                self.shared.update(|s| {
                    s.report_listening = on;
                    save_settings(s);
                });
                if on {
                    self.report_listens();
                } else {
                    self.listens.forget();
                }
            }
            Job::Reported(taken) => {
                self.listens.sent(taken);
                // More may wait than one request carries.
                if taken {
                    self.report_listens();
                }
            }
            Job::LikeFinished { uid, song, like, ok } => {
                if self.uid != uid || !self.pending_likes.remove(&song) { return; }
                if !ok {
                    if like { self.liked.remove(&song); } else { self.liked.insert(song); }
                    self.shared.update(|s| {
                        if s.current_id == song { s.current_liked = !like; }
                    });
                    self.show_now_playing(None);
                    self.shared.fail(if like { "收藏没有成功" } else { "取消收藏没有成功" });
                } else if let Some(id) = self.shared.read(|s| s.liked_list.as_ref().map(|list| list.id)) {
                    self.mark_playlist_dirty(id);
                }
            }
            Job::Liked { uid, ids } => {
                if self.uid != uid { return; }
                let mut confirmed = ids.into_iter().collect::<HashSet<_>>();
                for id in &self.pending_likes {
                    if self.liked.contains(id) { confirmed.insert(*id); } else { confirmed.remove(id); }
                }
                self.liked = confirmed;
                let liked = &self.liked;
                self.shared.update(|s| s.current_liked = liked.contains(&s.current_id));
                self.show_now_playing(None);
            }
            Job::ToggleLike => self.toggle_like(),
            Job::Shuffle(source) => {
                let list = self.list_of(&source);
                if !list.is_empty() {
                    self.failures = 0;
                    self.queue_list = if source == Source::Playlist { self.shared.read(|s| s.opened.as_ref().map_or(0, |list| list.id)) } else { 0 };
                    self.shared.update(|s| {
                        s.mode = PlayMode::Shuffle;
                        save_settings(s);
                    });
                    self.before_heart = None;
                    self.heart_pending = None;
                    self.heart_filled = false;
                    let first = rand::thread_rng().gen_range(0..list.len());
                    self.set_queue(list, first);
                    self.start(first);
                }
            }
            #[cfg(target_os = "watchos")]
            Job::CachedSongs { generation, mut songs } => {
                if generation != self.open_generation { return; }
                self.open_task = None;
                self.open_incomplete = None;
                self.opened_track_ids = songs.iter().map(|song| song.id).collect();
                let (order, reversed) = self.shared.read(|s| (s.order.clone(), s.order_reversed));
                if order == SongOrder::Plays { crate::plays::dress(&mut songs); }
                arrange(&mut songs, &order, reversed);
                self.shared.update(|s| {
                    s.opened_loading = false;
                    s.opened_total = songs.len() as i64;
                    s.opened_loaded = s.opened_total;
                    s.opened_meta = format!("{} 首 · 仅本机", songs.len());
                    s.opened_songs = songs;
                    s.opened_has_current = self.opened_track_ids.contains(&s.current_id);
                });
            }
            Job::Open(id) => {
                self.push(Detail::Playlist, id);
                self.open(id, None);
            }
            Job::Show(list) => {
                self.push(Detail::Playlist, list.id);
                self.open(list.id, Some(list));
            }
            Job::OpenAlbum(id) => {
                self.cancel_open_for_leave();
                self.push(Detail::Album, id);
                self.load_album(id);
            }
            Job::OpenArtist(id) => {
                self.cancel_open_for_leave();
                self.push(Detail::Artist, id);
                self.load_artist(id);
            }
            Job::OpenUser(id) => {
                if id <= 0 {
                    return;
                }
                self.cancel_open_for_leave();
                self.push(Detail::User, id);
                self.load_user(id);
            }
            Job::Back => {
                if self.details.pop() {
                    self.sync_details();
                }
            }
            Job::SetDetailOverlay(active) => {
                if self.details.set_overlay(active) {
                    self.sync_details();
                }
            }
            Job::Close => {
                self.cancel_open();
                self.open_incomplete = None;
                self.clear_opened_locate_state();
                self.details.clear();
                let overlay_active = self.details.overlay_active;
                self.shared.update(|s| {
                    s.detail = Detail::Page;
                    s.overlay_detail = Detail::Page;
                    s.detail_overlay = overlay_active;
                    s.opened = None;
                    s.opened_scroll_key.clear();
                    s.opened_loading = false;
                    s.opened_more = false;
                    s.opened_loaded = 0;
                    s.opened_total = 0;
                    s.opened_has_current = false;
                    s.opened_locating = false;
                    s.album = None;
                    s.album_scroll_key.clear();
                    s.artist = None;
                    s.artist_scroll_key.clear();
                    s.user = None;
                    s.user_scroll_key.clear();
                    s.user_loading = false;
                    s.user_error.clear();
                });
            }
            Job::LocateCurrentInPlaylist => self.locate_current_in_playlist(true),
            Job::Play(source, index) => {
                let list = self.list_of(&source);
                if index < list.len() {
                    self.failures = 0;
                    self.queue_list = if source == Source::Playlist { self.shared.read(|s| s.opened.as_ref().map_or(0, |list| list.id)) } else { 0 };
                    self.set_queue(list, index);
                    self.start(index);
                    if self.queue_list != CACHED_LIST && self.in_heart_mode() {
                        // The heart mode goes on from the new song.
                        self.before_heart = None;
                        self.enter_heart();
                    }
                }
            }
            Job::PlayQueued(index) => {
                if index < self.queue.len() {
                    self.failures = 0;
                    self.start(index);
                }
            }
            // Roaming has no modes: it goes on from song to song.
            Job::NextMode if self.in_fm() => {}
            Job::SetMode(mode) => {
                if !self.in_fm() { self.set_mode(mode); }
            }
            Job::NextMode => {
                let heart = self.can_heart();
                let mode = self.shared.read(|s| match s.mode {
                    PlayMode::RepeatAll => PlayMode::RepeatOne,
                    PlayMode::RepeatOne => PlayMode::Shuffle,
                    PlayMode::Shuffle if heart => PlayMode::Heart,
                    PlayMode::Shuffle | PlayMode::Heart => PlayMode::RepeatAll,
                });
                self.set_mode(mode);
            }
            Job::SetHeartMode(on) => {
                self.shared.update(|s| {
                    s.heart_mode = on;
                    save_settings(s);
                });
                if !on && self.in_heart_mode() {
                    self.set_mode(PlayMode::RepeatAll);
                }
            }
            Job::HeartSongs(songs) => self.heart_songs(songs),
            Job::PlayFm => self.start_fm(),
            Job::FmSongs(songs) => self.fm_songs(songs),
            Job::FmDislike => self.fm_dislike(),
            Job::SetFmOnStart(on) => self.shared.update(|s| {
                s.fm_on_start = on;
                save_settings(s);
            }),
            Job::SetHotSearch(on) => self.shared.update(|s| {
                s.hot_search = on;
                save_settings(s);
            }),
            Job::SetFurigana(shown) => {
                self.shared.update(|s| {
                    s.show_furigana = shown;
                    save_settings(s);
                });
                self.show_desktop_lyrics();
            }
            Job::SetWordLyrics(on) => {
                self.shared.update(|s| {
                    s.word_lyrics = on;
                    save_settings(s);
                });
                self.shared.live(|live| live.lit = -1.0);
                // The song's own lines as the setting has them now.
                if let Some(song) = self.queue.get(self.at).filter(|song| song.file.is_empty()).cloned() {
                    self.lines.clear();
                    self.tell_lyrics();
                    self.lyrics_of(song.id);
                }
            }
            Job::SetUsbExclusive(on) => {
                self.audio.exclusive(on);
                self.shared.update(|s| {
                    s.usb_exclusive = on;
                    save_settings(s);
                });
            }
            Job::SetTogether(on) => {
                self.shared.update(|s| {
                    s.together = on;
                    save_settings(s);
                });
                if on {
                    self.find_room();
                } else {
                    self.leave_room();
                }
            }
            Job::SetTogetherOpen(open) => self.shared.update(|s| s.together_open = open),
            Job::CreateTogether => self.enter_room(None),
            Job::JoinTogether(link) => match together::invitation(&link) {
                Ok(invitation) => self.enter_room(Some(invitation)),
                Err(message) => self.shared.fail(message),
            },
            Job::LeaveTogether => self.leave_room(),
            Job::CopyTogetherLink => {
                let link = self.shared.read(|s| s.together_link.clone());
                match bern::platform::copy_text(&link) {
                    Ok(()) => self.shared.tell("已复制邀请链接"),
                    Err(_) => self.shared.fail("无法复制邀请链接"),
                }
            }
            Job::TogetherEntered { info, inviter, fresh } => self.room_entered(&info, inviter, fresh),
            Job::TogetherNotEntered(message) => {
                self.shared.update(|s| s.together_busy = false);
                if let Some(message) = message {
                    self.shared.fail(message);
                }
            }
            Job::TogetherRead(answer) => self.room_read(answer),
            Job::TogetherMembers(info) => self.room_members(info),
            Job::TogetherHeartbeat(data) => {
                if let Some(room) = &mut self.room {
                    room.heartbeat_answered(&data);
                }
            }
            Job::TogetherList { songs, command, received } => {
                if self.room.is_some() {
                    let at = command.as_ref().and_then(|command| songs.iter().position(|song| song.id == command.playback.song)).unwrap_or(0);
                    self.following = true;
                    self.queue_list = 0;
                    self.set_queue(songs, at);
                    self.following = false;
                    if let Some(command) = command {
                        self.follow_room(command, received);
                    }
                }
            }
            Job::TogetherSong { song, command, received } => {
                if let (Some(song), true) = (song, self.room.is_some()) {
                    self.following = true;
                    self.queue.push(song);
                    self.publish_queue();
                    self.following = false;
                    self.follow_room(command, received);
                }
            }
            Job::Toggle => self.toggle(),
            Job::Next => self.advance(true, false),
            Job::Previous => {
                if self.position > 3.0 || self.queue.len() < 2 {
                    self.audio.seek(0.0);
                    self.show_now_playing(Some(0.0));
                    self.moved_to(0.0);
                } else {
                    self.advance(false, false);
                }
            }
            Job::ShowPanel(panel) => {
                if !self.shared.read(|s| panel_allowed(s, &panel)) {
                    return;
                }
                self.shared.update(|s| s.panel = if s.panel == panel { Panel::Lyrics } else { panel });
                self.load_panel();
            }
            Job::TogglePanel(panel) => {
                if !self.shared.read(|s| panel_allowed(s, &panel)) {
                    return;
                }
                self.shared.update(|s| {
                    if s.panel_open && s.panel == panel {
                        s.panel_open = false;
                    } else {
                        s.panel = panel;
                        s.panel_open = true;
                    }
                });
                self.load_panel();
            }
            Job::SetCommentsEnabled(on) => self.set_panel_feature(Panel::Comments, on),
            Job::SetDetailsEnabled(on) => self.set_panel_feature(Panel::Details, on),
            Job::MoreComments => {
                let song = self.shared.read(|s| {
                    (panel_allowed(s, &Panel::Comments) && !s.comments_loading && s.comments_more)
                        .then_some(s.current_id)
                });
                if let Some(song) = song.filter(|song| *song > 0 && *song == self.comments_for) {
                    self.load_comments(song, self.comments_page + 1);
                }
            }
            Job::CommentsLoaded { song, generation, page, result } => {
                if !self.shared.read(|s| panel_response_current(s, &Panel::Comments, song, generation, self.comments_generation))
                {
                    return;
                }
                match result {
                    Ok(data) => {
                        self.comments_page = page;
                        self.shared.update(|s| {
                            let more: Vec<_> = data["comments"].as_array()
                                .map(|all| all.iter().map(convert::comment).collect()).unwrap_or_default();
                            if page == 1 { s.comments = more; } else { s.comments.extend(more); }
                            s.comments_total = data["totalCount"].as_i64().unwrap_or(s.comments.len() as i64);
                            s.comments_more = data["hasMore"].as_bool().unwrap_or(false);
                            s.comments_loading = false;
                        });
                    }
                    Err(message) => {
                        if page == 1 { self.comments_for = 0; }
                        self.shared.update(|s| s.comments_loading = false);
                        self.shared.fail(format!("评论加载失败：{message}"));
                    }
                }
            }
            Job::DetailsLoaded { song, generation, album, artist } => {
                self.shared.update(|s| {
                    if panel_response_current(s, &Panel::Details, song, generation, self.details_generation) {
                        s.details = Some(convert::details(&album, &artist));
                        s.details_loading = false;
                    }
                });
            }
            Job::SetOrder(order) => {
                if self.shared.read(|s| s.order == order) { return; }
                self.last_playlist_locate = None;
                self.shared.update(|s| {
                    if cfg!(target_os = "watchos") && order == SongOrder::Plays {
                        crate::plays::dress(&mut s.opened_songs);
                    }
                    arrange(&mut s.opened_songs, &order, s.order_reversed);
                    arrange(&mut s.local, &order, s.order_reversed);
                    s.order = order;
                    save_settings(s);
                });
                self.fulfill_pending_playlist_locate();
            }
            Job::SetOrderReversed(reversed) => {
                self.last_playlist_locate = None;
                self.shared.update(|s| {
                    arrange(&mut s.opened_songs, &s.order, reversed);
                    arrange(&mut s.local, &s.order, reversed);
                    s.order_reversed = reversed;
                    save_settings(s);
                });
                self.fulfill_pending_playlist_locate();
            }
            Job::SetShowPlays(shown) => self.shared.update(|s| {
                s.show_plays = shown;
                save_settings(s);
            }),
            Job::SetDefaultPlaylist(id) => self.shared.update(|s| {
                s.default_playlist = id;
                s.opened_is_default = id != 0 && s.opened.as_ref().is_some_and(|list| list.id == id);
                save_settings(s);
            }),
            Job::PageChanged(library) => {
                self.handle(Job::Close);
                let (open, signed_in) = self.shared.read(|s| (s.default_playlist, s.login == Login::In));
                if library && open != 0 && signed_in {
                    self.handle(Job::Open(open));
                }
            }
            Job::SetQuality(quality) => self.set_quality(quality),
            Job::SetCacheLimit(limit) => {
                self.shared.update(|s| {
                    s.cache_limit = limit;
                    save_settings(s);
                });
                self.prune_cache(true);
            }
            Job::ClearCache => {
                let jobs = self.jobs.clone();
                let limit = self.shared.read(|s| s.cache_limit.clone());
                let protected = self.playing_key.clone();
                // Disk work stays off the worker thread; the result refreshes
                // the usage text the settings page shows.
                let _ = tokio::task::spawn_blocking(move || {
                    let snap = audio_cache::clear_unprotected(&limit, protected.as_deref());
                    let _ = jobs.send(Job::CacheMeasured(snap));
                });
            }
            Job::CacheMeasured(snapshot) => {
                self.shared.update(|s| {
                    s.cache_usage = snapshot.usage_text();
                    s.cache_limit_text = snapshot.limit_text();
                });
                if self.shared.read(|s| s.opened.as_ref().is_some_and(|list| list.id == CACHED_LIST)) {
                    self.open(CACHED_LIST, None);
                }
            }
            Job::PruneCache => self.prune_cache(false),
            Job::PushWatchConfig => {
                let cookie = store::cookie().unwrap_or_default();
                let (quality, report, loudness) = self.shared.read(|s| {
                    (s.quality.clone(), s.report_listening, s.loudness_enabled)
                });
                let payload = json!({
                    "kind": "config",
                    "config": {
                        "cookie": cookie,
                        "quality": format!("{quality:?}"),
                        "report_listening": report,
                        "loudness_enabled": loudness,
                    }
                });
                self.shared.update(|s| s.watch_syncing = true);
                let jobs = self.jobs.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let outcome = watch_link::push_context(&payload.to_string())
                        .map(|_| String::from("设置已同步到手表，打开手表上的 Enji 即可生效"))
                        .map_err(String::from);
                    let _ = jobs.send(Job::WatchSynced(outcome));
                });
            }
            Job::WatchSynced(Ok(message)) => {
                self.shared.update(|s| s.watch_syncing = false);
                self.shared.tell(message);
            }
            Job::WatchSynced(Err(message)) => {
                self.shared.update(|s| s.watch_syncing = false);
                self.shared.fail(message);
            }
            Job::LoadWatchCache => {
                if self.shared.read(|s| s.watch_cache_loading) {
                    return;
                }
                self.shared.update(|s| s.watch_cache_loading = true);
                let jobs = self.jobs.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let (rows, used) = watch_link::send_request(r#"{"kind":"cache_list"}"#, Duration::from_secs(10))
                        .and_then(parse_watch_cache)
                        .unwrap_or_default();
                    let _ = jobs.send(Job::WatchCache(rows, used));
                });
            }
            Job::WatchCache(rows, used) => self.shared.update(|s| {
                s.watch_cache_loading = false;
                s.watch_cache_rows = rows;
                s.watch_cache_used = used;
                s.has_watch_cache_rows = !s.watch_cache_rows.is_empty();
            }),
            Job::DeleteWatchCache(keys) => {
                let request = if keys == "all" {
                    json!({"kind": "cache_delete", "all": true}).to_string()
                } else {
                    let list: Vec<&str> = keys.split(',').filter(|key| !key.is_empty()).collect();
                    json!({"kind": "cache_delete", "keys": list}).to_string()
                };
                let jobs = self.jobs.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let outcome = watch_link::send_request(&request, Duration::from_secs(10));
                    match outcome {
                        Ok(_) => {
                            let _ = jobs.send(Job::WatchSynced(Ok(String::from("手表缓存已清理"))));
                            let _ = jobs.send(Job::LoadWatchCache);
                        }
                        Err(message) => {
                            let _ = jobs.send(Job::WatchSynced(Err(message)));
                        }
                    }
                });
            }
            Job::SetTranslation(shown) => self.shared.update(|s| {
                s.show_translation = shown;
                save_settings(s);
            }),
            Job::SetLyricSize(size) => self.shared.update(|s| {
                s.lyric_metrics = lyric_metrics(&size);
                s.lyric_size = size;
                save_settings(s);
            }),
            Job::StepLyricSize(larger) => self.shared.update(|s| {
                let next = step_lyric_size(&s.lyric_size, larger);
                if next != s.lyric_size {
                    s.lyric_metrics = lyric_metrics(&next);
                    s.lyric_size = next;
                    save_settings(s);
                }
            }),
            Job::SetLyricAlign(align) => self.shared.update(|s| {
                s.lyric_align = align;
                save_settings(s);
            }),
            Job::SetBackdrop(shown) => self.shared.update(|s| {
                s.backdrop = shown;
                save_settings(s);
            }),
            Job::SetLowPower(enabled) => self.shared.update(|s| {
                s.low_power = if enabled {
                    LowPowerMode::On
                } else {
                    LowPowerMode::Off
                };
                save_settings(s);
            }),
            Job::SetShowFormat(shown) => self.shared.update(|s| {
                s.show_format = shown;
                save_settings(s);
            }),
            Job::SetCoverLyrics(shown) => self.shared.update(|s| {
                s.cover_lyrics = shown;
                save_settings(s);
            }),
            Job::SetDesktopLyrics(shown) => {
                // Android asks the user first; the lyrics show once allowed.
                if shown && !bern::overlay::allowed() {
                    bern::overlay::ask();
                }
                if !shown {
                    self.flush_desktop_style();
                    bern::window::close(desktop_style::SETTINGS_WINDOW_ID);
                }
                self.shared.update(|s| {
                    s.desktop_lyrics = shown;
                    save_settings(s);
                });
                self.desktop_lyrics();
            }
            Job::SetDesktopLyricsLocked(locked) => {
                if locked {
                    self.flush_desktop_style();
                    bern::window::close(desktop_style::SETTINGS_WINDOW_ID);
                }
                self.shared.update(|s| {
                    s.desktop_lyrics_locked = locked;
                    save_settings(s);
                });
                self.desktop_lyrics();
            }
            Job::EditDesktopStyle(edit) => self.edit_desktop_style(edit),
            Job::EnterMiniWindow => self.enter_mini_window(),
            Job::SetMiniWindow(shown) => self.set_mini_window(shown),
            Job::ToggleMiniWindow => self.toggle_mini_window(),
            Job::RestoreFromMini => self.restore_from_mini(),
            Job::CloseMiniWindow => self.close_mini_window(),
            Job::ToggleMiniVolume => self.shared.update(|s| {
                s.mini_volume_open = !s.mini_volume_open;
            }),
            Job::ToggleMiniPlaylist => self.shared.update(|s| {
                s.mini_playlist_open = !s.mini_playlist_open;
                if s.mini_playlist_open {
                    s.mini_playlist_scroll_tick += 1;
                }
            }),
            Job::SetMiniWindowBlur(on) => self.shared.update(|s| {
                s.mini_window_blur = on;
                save_settings(s);
            }),
            Job::SetMiniWindowTheme(theme) => self.shared.update(|s| {
                s.mini_window_theme = theme;
                save_settings(s);
            }),
            Job::SetMiniWindowLyricEffect(effect) => self.shared.update(|s| {
                s.mini_window_lyric_effect = effect;
                save_settings(s);
            }),
            Job::SetUiFont(family) => {
                let family = family.trim().to_string();
                let system_fonts = self.system_fonts.clone();
                self.shared.update(|s| {
                    s.ui_font = family;
                    s.font_options = fonts::build_options(
                        &s.custom_fonts,
                        &system_fonts,
                        &[&s.ui_font, &s.lyric_font, &s.track_font],
                    );
                    save_settings(s);
                });
                self.show_desktop_lyrics();
            }
            Job::SetLyricFont(family) => {
                let family = family.trim().to_string();
                let system_fonts = self.system_fonts.clone();
                self.shared.update(|s| {
                    s.lyric_font = family;
                    s.font_options = fonts::build_options(
                        &s.custom_fonts,
                        &system_fonts,
                        &[&s.ui_font, &s.lyric_font, &s.track_font],
                    );
                    save_settings(s);
                });
                self.show_desktop_lyrics();
            }
            Job::SetTrackFont(family) => {
                let family = family.trim().to_string();
                let system_fonts = self.system_fonts.clone();
                self.shared.update(|s| {
                    s.track_font = family;
                    s.font_options = fonts::build_options(
                        &s.custom_fonts,
                        &system_fonts,
                        &[&s.ui_font, &s.lyric_font, &s.track_font],
                    );
                    save_settings(s);
                });
            }
            Job::ImportFont(url) => {
                let jobs = self.jobs.clone();
                let existing_custom = self.shared.read(|s| s.custom_fonts.clone());
                tokio::task::spawn_blocking(move || {
                    let result = fonts::import_font_file(&url, &existing_custom);
                    let _ = jobs.send(Job::FontImported(result));
                });
            }
            Job::FontImported(result) => match result {
                Ok(imported) => {
                    let imported_label = imported.family.clone();
                    let imported_key = imported.family.to_lowercase();
                    let system_fonts = self.system_fonts.clone();
                    let mut obsolete_files = Vec::new();
                    self.shared.update(|s| {
                        s.custom_fonts.retain(|existing| {
                            let duplicate = existing.file == imported.file
                                || existing.family.to_lowercase() == imported_key;
                            if duplicate && existing.file != imported.file {
                                obsolete_files.push(existing.file.clone());
                            }
                            !duplicate
                        });
                        s.custom_fonts.push(imported);
                        s.has_custom_fonts = !s.custom_fonts.is_empty();
                        s.font_options = fonts::build_options(
                            &s.custom_fonts,
                            &system_fonts,
                            &[&s.ui_font, &s.lyric_font, &s.track_font],
                        );
                        save_settings(s);
                    });
                    for old in obsolete_files {
                        fonts::delete_font_file(&old);
                    }
                    self.shared.tell(format!("已导入字体「{imported_label}」"));
                }
                Err(message) => self.shared.fail(message),
            },
            Job::RemoveCustomFont(file) => {
                let system_fonts = self.system_fonts.clone();
                let mut overlay_changed = false;
                let mut removed_file: Option<String> = None;
                self.shared.update(|s| {
                    let Some(pos) = s.custom_fonts.iter().position(|f| f.file == file) else {
                        return;
                    };
                    let removed = s.custom_fonts.remove(pos);
                    removed_file = Some(removed.file);
                    let removed_families = if removed.families.is_empty() {
                        vec![removed.family]
                    } else {
                        removed.families
                    };
                    overlay_changed = fonts::reset_removed_slots(
                        &mut s.ui_font,
                        &mut s.lyric_font,
                        &mut s.track_font,
                        &removed_families,
                        &s.custom_fonts,
                        &system_fonts,
                    );
                    s.has_custom_fonts = !s.custom_fonts.is_empty();
                    s.font_options = fonts::build_options(
                        &s.custom_fonts,
                        &system_fonts,
                        &[&s.ui_font, &s.lyric_font, &s.track_font],
                    );
                    save_settings(s);
                });
                if let Some(file) = removed_file {
                    fonts::delete_font_file(&file);
                }
                if overlay_changed {
                    self.show_desktop_lyrics();
                }
            }
            Job::SetBernCredit(on) => self.shared.update(|s| {
                s.bern_credit = on;
                save_settings(s);
            }),
            Job::OpenBernHomepage => {
                if self.shared.read(|s| s.bern_credit && s.bern_link_supported)
                    && let Err(error) = bern::platform::open_https(BERN_HOMEPAGE)
                {
                    let supported = bern::platform::can_open_https(BERN_HOMEPAGE);
                    self.shared.update(|s| s.bern_link_supported = supported);
                    self.shared.fail(error.message);
                }
            }
            Job::CheckUpdate => {
                if self.shared.read(|s| s.update_checking) {
                    return;
                }
                self.shared.update(|s| s.update_checking = true);
                let (http, jobs) = (self.http.clone(), self.jobs.clone());
                tokio::spawn(async move {
                    let result = update::fetch_latest(&http, env!("CARGO_PKG_VERSION")).await;
                    let _ = jobs.send(Job::UpdateChecked(result));
                });
            }
            Job::UpdateChecked(result) => match result {
                Ok(release) => {
                    if update::is_newer(&release.version, env!("CARGO_PKG_VERSION")) {
                        self.shared.update(|s| {
                            s.update_checking = false;
                            s.update_version = release.version;
                            s.update_notes = release.notes;
                            s.update_url = release.url;
                            s.update_modal_open = true;
                        });
                    } else {
                        self.shared.update(|s| s.update_checking = false);
                        self.shared.tell("已是最新版本");
                    }
                }
                Err(message) => {
                    self.shared.update(|s| s.update_checking = false);
                    self.shared.fail(message);
                }
            },
            Job::DismissUpdateModal => {
                self.shared.update(|s| s.update_modal_open = false);
            }
            Job::OpenUpdateRelease => {
                let url = self.shared.read(|s| {
                    if s.update_url.starts_with("https://") {
                        s.update_url.clone()
                    } else {
                        update::GITHUB_RELEASES_LATEST_URL.to_string()
                    }
                });
                self.shared.update(|s| s.update_modal_open = false);
                if self.shared.read(|s| s.github_link_supported)
                    && let Err(error) = bern::platform::open_https(&url)
                {
                    let supported = bern::platform::can_open_https(&url);
                    self.shared.update(|s| s.github_link_supported = supported);
                    self.shared.fail(error.message);
                }
            }
            Job::OpenGithubRepo => {
                if self.shared.read(|s| s.github_link_supported)
                    && let Err(error) = bern::platform::open_https(update::GITHUB_REPO_URL)
                {
                    let supported = bern::platform::can_open_https(update::GITHUB_REPO_URL);
                    self.shared.update(|s| s.github_link_supported = supported);
                    self.shared.fail(error.message);
                }
            }
            Job::SetWebUiEnabled(enabled) => {
                self.shared.update(|s| {
                    s.web_ui_enabled = enabled;
                    save_settings(s);
                });
                let status = apply_web_ui(&self.shared);
                self.web_ui_observed = (bern::web_ui::available(), status.clone());
                if enabled && let bern::web_ui::Status::Failed(err) = status {
                    self.shared.fail(format!("网页控制启动失败：{err}"));
                }
            }
            Job::SetWebUiPort(raw) => match parse_web_ui_port(&raw) {
                Ok((_, normalized)) => {
                    let enabled = self.shared.read(|s| s.web_ui_enabled);
                    self.shared.update(|s| {
                        s.web_ui_port = normalized;
                        save_settings(s);
                    });
                    if enabled {
                        let status = apply_web_ui(&self.shared);
                        self.web_ui_observed = (bern::web_ui::available(), status.clone());
                        match status {
                            bern::web_ui::Status::Running { port } => {
                                self.shared.tell(format!("网页控制已在端口 {port} 启动"));
                            }
                            bern::web_ui::Status::Failed(err) => {
                                self.shared.fail(format!("网页控制启动失败：{err}"));
                            }
                            bern::web_ui::Status::Stopped => {}
                        }
                    } else {
                        self.shared.tell("端口已更新");
                    }
                }
                Err(message) => self.shared.fail(message),
            },
            Job::OpenWebUi => {
                let url = self.shared.read(|s| {
                    (s.web_ui_running && !s.web_ui_local_url.is_empty())
                        .then(|| s.web_ui_local_url.clone())
                });
                if let Some(url) = url
                    && let Err(error) = bern::platform::open_local_http(&url)
                {
                    let can_open = bern::platform::can_open_local_http(&url);
                    self.shared.update(|s| s.web_ui_can_open = can_open);
                    self.shared.fail(error.message);
                }
            }
            Job::CopyWebUiUrl(url) => {
                let url = url.trim();
                if !url.is_empty() {
                    match bern::platform::copy_text(url) {
                        Ok(()) => self.shared.tell("已复制地址"),
                        Err(_) => self.shared.fail("无法复制地址"),
                    }
                }
            }
            Job::SetSpeakerLyrics(shown) => {
                self.shared.update(|s| {
                    s.speaker_lyrics = shown;
                    save_settings(s);
                });
                self.speaker_lyrics();
            }
            Job::Download(source, index) => {
                if let Some(song) = self.song_at(&source, index) {
                    self.download(song);
                }
            }
            Job::DownloadCurrent => {
                if let Some(song) = self.shared.read(|s| s.current.clone()) {
                    self.download(song);
                }
            }
            Job::DownloadProgress { id, progress } => self.shared.update(|s| {
                if let Some(download) = s.downloads.iter_mut().find(|download| download.id == id) {
                    download.progress = progress;
                }
                downloads_changed(s);
            }),
            Job::Downloaded { song, path } => {
                let url = local::file_url(&path);
                self.downloaded.insert(url.clone(), downloads::Origin { id: song.id, album: song.album_id, artist: song.artist_id });
                // The library reads the downloads folder without auto-scan filtering.
                let covered = self.library.folders.iter().any(|folder| {
                    !folder.auto_scan && {
                        let folder = folder.url.trim_end_matches('/');
                        url.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
                    }
                });
                if !covered {
                    self.library.folders.push(local::Folder::new(local::file_url(&downloads::dir())));
                    self.library.save();
                    self.publish_library();
                }
                for queued in &mut self.queue {
                    downloaded_copy(queued, song.id, &url);
                }
                self.shared.update(|s| {
                    if let Some(current) = &mut s.current {
                        downloaded_copy(current, song.id, &url);
                    }
                    for list in [&mut s.queue, &mut s.opened_songs, &mut s.album_songs, &mut s.artist_songs, &mut s.user_top_songs, &mut s.top_songs] {
                        for listed in list {
                            downloaded_copy(listed, song.id, &url);
                        }
                    }
                    s.downloads.retain(|download| download.id != song.id);
                    downloads_changed(s);
                });
                self.shared.tell(format!("《{}》已下载", song.name));
                self.rescan();
            }
            Job::DownloadFailed { id, message } => {
                self.shared.update(|s| {
                    s.downloads.retain(|download| download.id != id);
                    downloads_changed(s);
                });
                self.shared.fail(message);
            }
            Job::SetAppearance(appearance) => self.shared.update(|s| {
                s.appearance = appearance;
                save_settings(s);
            }),
            Job::Seek(progress) => {
                let length = self.shared.read(|s| s.current.as_ref().map_or(0.0, |song| song.seconds));
                if self.left_at.is_some() {
                    return self.show_left(progress.clamp(0.0, 1.0) * length, true);
                }
                self.audio.seek(progress.clamp(0.0, 1.0) * length);
                self.show_now_playing(Some(progress.clamp(0.0, 1.0) * length));
                self.moved_to(progress.clamp(0.0, 1.0) * length);
                self.report_to_room(true);
            }
            Job::SeekLine(key) => {
                if let Some(line) = self.lines.get(key as usize) {
                    if self.left_at.is_some() {
                        let time = line.time;
                        self.show_left(time, true);
                        return self.toggle();
                    }
                    self.audio.seek(line.time);
                    self.show_now_playing(Some(line.time));
                    self.moved_to(line.time);
                    self.report_to_room(true);
                    self.scrolling = false;
                    self.settle(Some(key));
                    if self.paused {
                        self.toggle();
                    }
                }
            }
            Job::Browse(active) => {
                self.scrolling = active;
                if active {
                    self.shared.update(|s| {
                        if !s.browsing {
                            s.browsing = true;
                            dress(&mut s.lyrics, s.line, true);
                        }
                    });
                } else {
                    self.scrolled_at = Instant::now();
                }
            }
            Job::Volume(volume) => self.set_volume(volume),
            Job::StepVolume(up) => {
                let volume = self.shared.read(|s| s.volume);
                self.set_volume((volume + if up { 5.0 } else { -5.0 }).clamp(0.0, 100.0));
            }
            Job::ToggleMute => {
                let volume = self.shared.read(|s| s.volume);
                if volume >= 1.0 {
                    self.unmuted = volume;
                    self.set_volume(0.0);
                } else {
                    self.set_volume(self.unmuted.max(5.0));
                }
            }
            Job::DismissError => self.shared.update(|s| s.has_error = false),
            Job::AddFolder(url) => {
                if !self.library.folders.iter().any(|folder| folder.url == url) {
                    self.library.folders.push(local::Folder::new(url));
                    self.library.save();
                    self.publish_library();
                    self.rescan();
                }
            }
            Job::RemoveFolder(index) => {
                if index < self.library.folders.len() {
                    let folder = self.library.folders.remove(index);
                    self.library.tracks.retain(|track| track.folder != folder.url);
                    self.library.save();
                    self.publish_library();
                }
            }
            Job::AutoScanLocal => self.auto_scan_local(),
            Job::Rescan => self.rescan(),
            Job::RefuseFolder => self.shared.update(|s| {
                s.folder_refused = true;
                s.folder_refused_key += 1;
            }),
            Job::Naming(naming) => self.shared.update(|s| s.naming = naming),
            Job::ScanRead { tracks, done, total } => {
                // Songs come in as they are read and can be played at once.
                let places: HashMap<String, usize> =
                    self.library.tracks.iter().enumerate().map(|(i, track)| (track.url.clone(), i)).collect();
                let folders = &self.library.folders;
                let mut tracks = tracks;
                self.downloaded_origins(&mut tracks);
                for track in tracks.into_iter().filter(|track| folders.iter().any(|folder| track.folder == folder.url)) {
                    match places.get(&track.url) {
                        Some(&i) => self.library.tracks[i] = track,
                        None => self.library.tracks.push(track),
                    }
                }
                self.shared.update(|s| {
                    s.scan_done = done as i64;
                    s.scan_total = total as i64;
                });
                if done == total || self.shown_at.elapsed() >= Duration::from_secs(1) {
                    self.shown_at = Instant::now();
                    self.publish_library();
                }
            }
            Job::Scanned(mut library) => {
                self.downloaded_origins(&mut library.tracks);
                // Folders added or removed while it read stay as they are now.
                let folders = self.library.folders.clone();
                let default_music_seeded = self.library.default_music_seeded;
                self.library = local::Library {
                    tracks: library.tracks.into_iter().filter(|track| folders.iter().any(|folder| track.folder == folder.url)).collect(),
                    folders,
                    default_music_seeded,
                };
                self.library.save();
                self.scanning = false;
                self.shared.update(|s| {
                    s.scanning = false;
                    s.scan_done = 0;
                    s.scan_total = 0;
                });
                self.publish_library();
                if std::mem::take(&mut self.scan_again) {
                    self.rescan();
                } else {
                    let library = self.library.clone();
                    tokio::task::spawn_blocking(move || local::tidy_covers(&library));
                    self.match_library();
                }
            }
            Job::Artwork { token, path } => {
                if token == self.token {
                    let artwork = MediaSource::new(local::file_url(&path));
                    self.shared.update(|s| {
                        if let Some(current) = s.current.as_mut() {
                            current.artwork = artwork;
                        }
                    });
                    if let Ok(bytes) = std::fs::read(&path) {
                        self.now_artwork = Some((token, Arc::new(bytes)));
                        self.show_now_playing(None);
                    }
                }
            }
            Job::NowArtwork { token, bytes } => {
                if token == self.token {
                    self.now_artwork = Some((token, bytes));
                    self.show_now_playing(None);
                }
            }
            Job::SetLoudnessEnabled(on) => {
                if !on { self.normalization.cancel_measurements(); }
                self.shared.update(|s| { s.loudness_enabled = on; save_settings(s); });
                self.tell_loudness();
            }
            Job::SetLoudnessProvider(id) => {
                if id.is_empty() || self.plugins.has_permission(&id, "audio_gain") {
                    self.shared.update(|s| { s.loudness_provider = id; save_settings(s); });
                    self.tell_loudness();
                }
            }
            Job::SetPluginBool(id, key, value) => self.change_plugin_setting(&id, &key, json!(value)),
            Job::SetPluginChoice(id, key, value) => self.change_plugin_setting(&id, &key, json!(value)),
            Job::SetPluginNumberPosition(id, key, position) => self.change_plugin_number(&id, &key, position),
            Job::OpenPluginActions(song, player) => self.open_plugin_actions(song, player),
            Job::ClosePluginActions(token) => self.close_plugin_actions(token),
            Job::RunPluginAction(id, action, token) => self.run_plugin_action(&id, &action, token),
            Job::SetPluginEnabled(id, on) => {
                if let Err(message) = self.plugins.set_running(&id, on) {
                    self.shared.fail(message);
                    return self.publish_plugins();
                }
                self.enabled_plugins.retain(|enabled| *enabled != id);
                if on {
                    self.enabled_plugins.push(id.clone());
                    self.greet_plugins();
                } else {
                    self.hide_plugin_overlays(&id);
                }
                self.publish_plugins();
                self.shared.update(|s| save_settings(s));
            }
            Job::RemovePlugin(id) => {
                let _ = self.plugins.set_running(&id, false);
                self.hide_plugin_overlays(&id);
                self.enabled_plugins.retain(|enabled| *enabled != id);
                plugins::remove(&id);
                self.publish_plugins();
                self.shared.update(|s| save_settings(s));
            }
            Job::OpenAccount => {
                if self.uid <= 0 {
                    return self.shared.fail("登录后才能看账号");
                }
                self.cancel_open_for_leave();
                self.push(Detail::Account, self.uid);
                self.load_profile();
            }
            Job::ProfileRead(read) => {
                let read = *read;
                self.top_all = read.top_all;
                self.top_week = read.top_week;
                self.shared.update(|s| {
                    if let Some(profile) = read.profile {
                        s.account_scroll_key = scroll_key("account", profile.id);
                        s.profile = Some(profile);
                    }
                    s.has_listen_years = !read.years.is_empty();
                    s.listen_years = read.years;
                    s.has_medals = !read.medals.is_empty();
                    s.medals = read.medals;
                    s.medal_count = read.medal_count;
                });
                self.show_top_songs();
            }
            Job::SetTopRange(range) => {
                self.shared.update(|s| s.top_range = range);
                self.show_top_songs();
            }
            Job::SetOnClose(action) => self.shared.update(|s| {
                s.on_close = action;
                save_settings(s);
            }),
            Job::SetAnnualReport(on) => self.shared.update(|s| {
                s.annual_report = on;
                save_settings(s);
            }),
            Job::OpenReport(year) => {
                if self.uid <= 0 {
                    return self.shared.fail("登录后才能看年度听歌报告");
                }
                let file = enji_kit::store::cookie_path().to_string_lossy().to_string();
                self.shared.update(|s| {
                    s.report_url = report_address(year);
                    s.cookie_file = file;
                });
            }
            Job::CloseReport => self.shared.update(|s| s.report_url.clear()),
            Job::SetPluginsOpen(open) => {
                self.shared.update(|s| s.plugins_open = open);
                if open {
                    self.handle(Job::LoadOffers);
                }
            }
            Job::LoadOffers => {
                if self.shared.read(|s| s.offers_loading) { return; }
                self.shared.update(|s| s.offers_loading = true);
                let jobs = self.jobs.clone();
                tokio::spawn(async move {
                    let mut found = Vec::new();
                    let mut error = None;
                    for index in plugins::indexes() {
                        let text = if index.starts_with("http://") || index.starts_with("https://") {
                            match plugins::download::read_index(&index).await {
                                Ok(text) => text,
                                Err(e) => {
                                    error.get_or_insert(e);
                                    String::new()
                                }
                            }
                        } else {
                            match std::fs::read_to_string(&index) {
                                Ok(text) => text,
                                Err(e) => {
                                    error.get_or_insert_with(|| e.to_string());
                                    String::new()
                                }
                            }
                        };
                        found.extend(plugins::listings(&index, &text));
                    }
                    let _ = jobs.send(Job::Offers(found, error));
                });
            }
            Job::Offers(listings, error) => {
                if listings.is_empty() {
                    self.shared.fail(error.unwrap_or_else(|| "连不上插件商店，稍后再试".into()));
                }
                self.listings = listings;
                self.shared.update(|s| s.offers_loading = false);
                self.publish_plugins();
            }
            Job::InstallPlugin(id) => {
                let Some(listing) = self.listings.iter().find(|listing| listing.pack.id == id).cloned() else { return };
                if let Err(message) = listing.pack.check_compatibility() { return self.shared.fail(message); }
                let jobs = self.jobs.clone();
                tokio::spawn(async move {
                    let package = if listing.package.starts_with("http://") || listing.package.starts_with("https://") {
                        plugins::download::read_package(&listing.package, &listing.pack).await
                    } else {
                        std::fs::read(&listing.package).map_err(|e| e.to_string())
                    };
                    let result = package
                        .map_err(|e| format!("下载插件「{}」失败：{e}", listing.pack.name))
                        .and_then(|bytes| plugins::unpack_for(&bytes, &listing.pack));
                    let _ = jobs.send(Job::PluginInstalled(result));
                });
            }
            Job::ImportPlugin(url) => {
                let jobs = self.jobs.clone();
                tokio::task::spawn_blocking(move || {
                    let result = bern::files::open(&url)
                        .map_err(|e| format!("打不开插件包：{}", e.message))
                        .and_then(|mut file| {
                            let mut bytes = Vec::new();
                            file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                            Ok(bytes)
                        })
                        .and_then(|bytes| plugins::unpack(&bytes));
                    let _ = jobs.send(Job::PluginInstalled(result));
                });
            }
            Job::PluginInstalled(result) => match result {
                Ok(pack) => {
                    // A running plugin starts again in its new version.
                    if self.enabled_plugins.contains(&pack.id) {
                        let authorized = plugin_api::writes_granted(&pack, |permission| self.plugins.has_permission(&pack.id, permission));
                        let _ = self.plugins.set_running(&pack.id, false);
                        self.hide_plugin_overlays(&pack.id);
                        if !authorized {
                            self.enabled_plugins.retain(|id| id != &pack.id);
                            self.publish_plugins();
                            self.shared.update(|s| save_settings(s));
                            return self.shared.tell(format!("插件「{}」申请了新的播放权限，请查看权限后重新启用", pack.name));
                        }
                        if let Err(message) = self.plugins.set_running(&pack.id, true) {
                            self.shared.fail(message);
                        }
                        self.greet_plugins();
                    }
                    self.shared.tell(format!("已安装插件「{}」{}", pack.name, pack.version));
                    self.publish_plugins();
                }
                Err(message) => self.shared.fail(message),
            },
            Job::BeginMatching(source, index) => self.begin_matching(source, index),
            Job::CancelMatching => self.shared.update(|s| s.matching = None),
            Job::SearchMatching(text) => {
                if !text.trim().is_empty() && self.shared.read(|s| s.matching.is_some()) {
                    self.find_candidates(text.trim().to_string(), String::new());
                }
            }
            Job::ChooseMatch(id) => {
                let chosen = self.shared.read(|s| s.match_candidates.iter().find(|song| song.id == id).cloned());
                if let Some(chosen) = chosen {
                    let found = Found {
                        id: chosen.id,
                        album: chosen.album_id,
                        artist: chosen.artist_id,
                        cover: chosen.cover.url.split('?').next().unwrap_or("").to_string(),
                    };
                    self.set_match(Some(found), "manual");
                }
            }
            Job::Unmatch => self.set_match(None, "manual"),
            Job::Matched { url, found } => {
                if let Some(found) = found
                    && let Some(track) = self.library.tracks.iter_mut().find(|track| track.url == url)
                {
                    apply_match(track, found, "auto");
                }
                let done = self.shared.read(|s| s.match_done) + 1;
                self.shared.update(|s| s.match_done = done);
                if done % 10 == 0 {
                    self.library.save();
                    self.publish_library();
                }
            }
            Job::MatchingDone => {
                self.auto_matching = false;
                self.shared.update(|s| s.auto_matching = false);
                self.library.save();
                self.publish_library();
            }
            Job::PlayNext(source, index) => {
                if let Some(song) = self.song_at(&source, index) {
                    let was_empty = self.queue.is_empty();
                    let at = if was_empty { 0 } else { self.at + 1 };
                    if !was_empty {
                        self.play_next_count += 1;
                        if self.shuffling() {
                            self.shuffle.insert_next(self.queue.len(), self.at, at);
                        }
                    }
                    self.queue.insert(at, song);
                    if was_empty {
                        self.at = 0;
                        self.start(0);
                    } else {
                        self.queue_edited();
                        self.shared.tell("将在下一首播放");
                    }
                }
            }
            Job::AddToQueue(source, index) => {
                if let Some(song) = self.song_at(&source, index) {
                    let was_empty = self.queue.is_empty();
                    self.queue.push(song);
                    if was_empty {
                        self.at = 0;
                    }
                    if self.shuffling() {
                        self.shuffle.generate(self.queue.len(), self.at);
                    }
                    if was_empty {
                        self.start(0);
                    } else {
                        self.queue_edited();
                        self.shared.tell("已加入播放队列");
                    }
                }
            }
            Job::RemoveFromQueue(index) => {
                if index < self.queue.len() && index != self.at {
                    self.queue.remove(index);
                    if up_next::range(self.at, self.play_next_count).contains(&index) {
                        self.play_next_count -= 1;
                    }
                    if index < self.at {
                        self.at -= 1;
                    }
                    // The order no longer fits the queue: publishing it
                    // shuffles anew, as Misuzu Music does.
                    self.queue_edited();
                }
            }
            Job::ClearPlayNext => {
                if self.play_next_count > 0 {
                    up_next::discard(&mut self.queue, &mut self.shuffle.order, up_next::range(self.at, self.play_next_count));
                    self.play_next_count = 0;
                    self.queue_edited();
                }
            }
            Job::RemoveHistory(index) => {
                let id = self.shared.read(|s| s.history.get(index).map(|played| played.song.id));
                if let Some(id) = id {
                    self.history.retain(|entry| entry.song.id != id);
                    self.save_history();
                }
            }
            Job::ClearHistory => {
                let netease = self.shared.read(|s| s.netease);
                // With NetEase off only the local songs show, and only they go.
                self.history.retain(|entry| !netease && entry.song.file.is_empty());
                self.save_history();
            }
            Job::ChoosePlaylist(source, index) => {
                let Some(song) = self.song_at(&source, index) else { return };
                if song.id <= 0 {
                    return self.shared.fail("本地歌曲还不能加入网易云歌单");
                }
                if self.uid == 0 {
                    return self.shared.fail("登录后才能把歌曲加入歌单");
                }
                self.shared.update(|s| s.adding = Some(song));
            }
            Job::CancelChoosing => self.shared.update(|s| s.adding = None),
            Job::AddToPlaylist(id) => self.add_to_playlist(id),
            Job::RemoveFromPlaylist(index) => self.remove_from_playlist(index),
            Job::CreatePlaylist(name) => self.create_playlist(name),
            Job::AskDelete(id) => self.shared.update(|s| {
                s.deleting = s.mine.iter().find(|list| list.id == id && list.owned).cloned();
            }),
            Job::CancelDelete => self.shared.update(|s| s.deleting = None),
            Job::ConfirmDelete => self.delete_playlist(),
            Job::AskDeleteDownload { url, title } => {
                if downloads::holds(&url) {
                    self.shared.update(|s| {
                        s.delete_download_url = url;
                        s.delete_download_title = title;
                        s.delete_download_open = true;
                    });
                }
            }
            Job::CancelDeleteDownload => self.shared.update(|s| {
                s.delete_download_open = false;
                s.delete_download_url.clear();
                s.delete_download_title.clear();
            }),
            Job::ConfirmDeleteDownload => self.delete_download(),
            Job::PlayPlaylist(id) => {
                self.play_opened = Some(id);
                self.open(id, None);
            }
            Job::Fail(message) => self.shared.fail(message),
            Job::SetSongs(source, songs) => match source {
                Source::Daily => self.daily = songs,
                Source::Search => self.results = songs,
                Source::LocalResults => self.local_results = songs,
                // The core's own lists are its own.
                _ => {}
            },
            Job::Opened(id) => {
                // A list just opened is likely played from its top.
                #[cfg(not(target_os = "watchos"))]
                if let Some(top) = self.shared.read(|s| s.opened_songs.first().cloned()) {
                    crate::covers::prefetch(&self.http, &[top]);
                }
                if self.play_opened == Some(id) {
                    self.play_opened = None;
                    let _ = self.jobs.send(Job::Play(Source::Playlist, 0));
                }
            }
            Job::PlaylistCached { id, generation, entry } => {
                if generation != self.open_generation {
                    return;
                }
                let entry = *entry;
                self.kept.lock().unwrap_or_else(|e| e.into_inner()).insert((self.uid, id), entry.clone());
                let uid = self.uid;
                let mut shown = false;
                let track_ids = &self.opened_track_ids;
                self.shared.update(|s| {
                    if s.opened.as_ref().is_some_and(|p| p.id == id) {
                        show_opened(s, id, &entry.info, entry.songs, uid);
                        s.opened_has_current = opened_has_current_in(s, track_ids);
                        shown = true;
                    }
                });
                if shown {
                    let _ = self.jobs.send(Job::Opened(id));
                    self.fulfill_pending_playlist_locate();
                }
            }
            Job::PlaylistOutline { id, generation, info, total, track_ids } => {
                if generation != self.open_generation {
                    return;
                }
                self.opened_track_ids = track_ids;
                let uid = self.uid;
                let track_ids = &self.opened_track_ids;
                self.shared.update(|s| {
                    if s.opened.as_ref().is_some_and(|p| p.id == id) {
                        show_opened_meta(s, id, &info, uid);
                        if s.opened_loading {
                            s.opened_total = total as i64;
                        }
                        s.opened_has_current = opened_has_current_in(s, track_ids);
                    }
                });
            }
            Job::PlaylistBatch(batch) => self.handle_playlist_batch(*batch),
            Job::PlaylistUnchanged { id, generation, info, changed } => {
                if generation != self.open_generation {
                    return;
                }
                self.open_task = None;
                self.open_incomplete = None;
                self.opened_track_ids.clear();
                if let Some(entry) = self.kept.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&(self.uid, id)) {
                    entry.changed = changed;
                    entry.info = info.clone();
                }
                let uid = self.uid;
                let track_ids = &self.opened_track_ids;
                self.shared.update(|s| {
                    if s.opened.as_ref().is_some_and(|p| p.id == id) {
                        show_opened_meta(s, id, &info, uid);
                        s.opened_loading = false;
                        s.opened_more = false;
                        s.opened_loaded = s.opened_songs.len() as i64;
                        s.opened_total = s.opened_songs.len() as i64;
                        s.opened_has_current = opened_has_current_in(s, track_ids);
                    }
                });
                self.fulfill_pending_playlist_locate();
            }
            Job::PlaylistLoadEnded { id, generation } => {
                if generation != self.open_generation {
                    return;
                }
                self.open_task = None;
                self.open_incomplete = None;
                self.opened_track_ids.clear();
                let track_ids = &self.opened_track_ids;
                self.shared.update(|s| {
                    if s.opened.as_ref().is_some_and(|p| p.id == id) {
                        s.opened_loading = false;
                        s.opened_more = false;
                        s.opened_has_current = opened_has_current_in(s, track_ids);
                    }
                });
                self.fulfill_pending_playlist_locate();
            }
            Job::PlaylistFailed { id, generation, message } => {
                if generation != self.open_generation {
                    return;
                }
                self.open_task = None;
                self.open_incomplete = None;
                self.opened_track_ids.clear();
                let track_ids = &self.opened_track_ids;
                self.shared.update(|s| {
                    if s.opened.as_ref().is_some_and(|p| p.id == id) {
                        s.opened_loading = false;
                        s.opened_more = false;
                        s.opened_has_current = opened_has_current_in(s, track_ids);
                    }
                });
                self.fulfill_pending_playlist_locate();
                self.shared.fail(format!("歌单加载失败：{message}"));
            }
            Job::SetNetease(on) => {
                if !on {
                    self.cancel_open();
                    self.open_incomplete = None;
                    self.clear_opened_locate_state();
                }
                self.shared.update(|s| {
                    s.netease = on;
                    if !on {
                        s.opened = None;
                        s.opened_scroll_key.clear();
                        s.opened_loading = false;
                        s.opened_more = false;
                        s.opened_loaded = 0;
                        s.opened_total = 0;
                        s.opened_has_current = false;
                        s.opened_locating = false;
                    }
                    save_settings(s);
                });
                if !on {
                    if self.in_heart_mode() {
                        self.set_mode(PlayMode::RepeatAll);
                    }
                    self.invalidate_panel(Panel::Comments);
                    self.invalidate_panel(Panel::Details);
                }
                self.publish_history();
                if on {
                    if store::cookie().is_some() && self.uid == 0 {
                        self.fetch_account(false);
                    }
                    self.refresh();
                    self.match_library();
                }
            }
            Job::SetOnlineInfo(on) => {
                self.shared.update(|s| {
                    s.online_info = on;
                    save_settings(s);
                });
                self.match_library();
            }
            Job::LocalInfo { token, lines, cover } => {
                if token != self.token {
                    return;
                }
                if !lines.is_empty() && self.lines.is_empty() {
                    let shown = shown_lines(&lines);
                    self.lines = lines;
                    self.shared.update(|s| {
                        s.has_lyrics = true;
                        s.lyrics = shown;
                        s.line = 0;
                        dress(&mut s.lyrics, 0, s.browsing);
                        sung(s);
                        s.scroll_to = 0;
                        s.scroll_tick += 1;
                    });
                    self.tell_lyrics();
                    self.desktop_lyrics();
                    self.speaker_lyrics();
                }
                if !cover.is_empty() {
                    if let Some(song) = self.queue.get(self.at).cloned() {
                        if let Some(track) = self.library.tracks.iter_mut().find(|track| track.url == song.file) {
                            track.online_cover = cover.clone();
                            self.library.save();
                        }
                        self.shared.update(|s| {
                            if let Some(current) = s.current.as_mut() {
                                current.cover = convert::cover(&cover, 200);
                                current.artwork = convert::cover(&cover, 800);
                            }
                        });
                        self.publish_library();
                    }
                }
            }
            Job::SourcePrepared { token, level } => {
                if token == self.token {
                    self.normalization.prepare(level);
                    self.tell_loudness();
                }
            }
            Job::SourceComplete { token, stream } => {
                #[cfg(target_os = "watchos")]
                if token == self.token { self.watch.held_since = None; }
                if token == self.token && self.shared.read(|s| s.loudness_enabled) {
                    let seconds = self.shared.read(|s| s.current.as_ref().map_or(0.0, |song| song.seconds));
                    self.normalization.analyze(token, stream, seconds, &self.jobs);
                    self.tell_loudness();
                }
            }
            Job::SourceIncomplete { token } => {
                if token == self.token {
                    #[cfg(target_os = "watchos")]
                    self.watch.link.observe(0);
                    self.normalization.incomplete();
                    self.tell_loudness();
                }
            }
            Job::SourceMeasured { token, key, info } => {
                self.normalization.measured(token == self.token, key, info);
                if token == self.token { self.tell_loudness(); }
            }
            Job::Ready { token, stream, preview, lines, format, cached } => {
                if token != self.token {
                    stream.cancel();
                    return;
                }
                #[cfg(target_os = "watchos")]
                if let Some((_, since)) = self.watch.opening.take() {
                    crate::watch_health::HEALTH.source_ready(since.elapsed());
                }
                self.failures = 0;
                self.paused = false;
                // Remember which cached file is playing so eviction and the
                // phone's cleanup keep it.
                let quality_now = cached.unwrap_or_else(|| self.shared.read(|s| s.quality.clone()));
                let playing_id = self.queue.get(self.at).map_or(0, |song| song.id);
                self.playing_key = (playing_id > 0)
                    .then(|| audio_cache::cache_key(playing_id, &quality_now));
                audio_cache::set_playing_marker(self.playing_key.as_deref());
                self.stream = Some(stream.clone());
                let gain = self.shared.read(|s| self.normalization.gain_for_play(s.loudness_enabled, &s.loudness_provider));
                let from = self.start_at.take().unwrap_or(0.0);
                self.audio.play(token, stream, gain, from);
                if cfg!(target_os = "watchos") {
                    self.output_pending = Some((token, Instant::now()));
                }
                if from > 0.0 {
                    #[cfg(not(target_os = "watchos"))]
                    self.audio.seek(from);
                    self.moved_to(from);
                }
                if !self.source_recorded && let Some(song) = self.queue.get(self.at).cloned() {
                    self.record(song);
                    self.source_recorded = true;
                }
                // A local lookup can finish while its audio file is opening. Do not erase
                // those lines with an empty Ready payload.
                if !lines.is_empty() {
                    self.lines = lines;
                    self.tell_lyrics();
                }
                let shown = shown_lines(&self.lines);
                self.shared.update(|s| {
                    #[cfg(target_os = "watchos")]
                    { s.has_error = false; }
                    s.buffering = cfg!(target_os = "watchos");
                    s.playing = !s.buffering;
                    s.preview = preview;
                    if !format.is_empty() {
                        s.format = format;
                    }
                    s.has_lyrics = !shown.is_empty();
                    s.lyrics = shown;
                    s.line = 0;
                    s.browsing = false;
                    dress(&mut s.lyrics, 0, false);
                    sung(s);
                    s.scroll_to = 0;
                    s.scroll_tick += 1;
                });
                self.tell_playback();
                self.show_now_playing(Some(from));
                self.desktop_lyrics();
                self.speaker_lyrics();
            }
            Job::Format { token, format } => {
                if token == self.token {
                    self.shared.update(|s| s.format = format);
                }
            }
            Job::Failed { token, message } => {
                if token != self.token {
                    return;
                }
                #[cfg(target_os = "watchos")]
                if self.watch.opening.take().is_some() {
                    crate::watch_health::HEALTH.source_failed();
                }
                self.shared.update(|s| {
                    s.buffering = false;
                    s.playing = false;
                });
                if cfg!(target_os = "watchos") {
                    self.paused = true;
                    let from = self.start_at.take().unwrap_or(self.position);
                    self.show_left(from, true);
                }
                self.normalization.incomplete();
                self.tell_playback();
                self.tell_loudness();
                self.show_now_playing(None);
                self.speaker_lyrics();
                self.shared.fail(message);
                self.failures += 1;
                if !cfg!(target_os = "watchos") && self.start_at.is_none() && self.failures < 5 && self.queue.len() > 1 {
                    self.advance(true, false);
                }
            }
        }
    }

    /// Trim the cache back under its cap, off the worker thread. Runs at
    /// most once every few minutes unless `force` (a change of the cap, or
    /// the user asking for a clean-up).
    fn prune_cache(&mut self, force: bool) {
        if !force && self.last_prune.is_some_and(|at| at.elapsed() < audio_cache::AUTO_PRUNE_MIN_GAP) {
            return;
        }
        self.last_prune = Some(Instant::now());
        let jobs = self.jobs.clone();
        let limit = self.shared.read(|s| s.cache_limit.clone());
        let protected = self.playing_key.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let snap = audio_cache::enforce_limit(&limit, protected.as_deref());
            let _ = jobs.send(Job::CacheMeasured(snap));
        });
    }

    fn set_volume(&mut self, volume: f64) {
        if !volume.is_finite() {
            return;
        }
        let volume = volume.clamp(0.0, 100.0).round() + 0.0;
        if self.shared.read(|s| s.volume == volume) {
            return;
        }
        if volume >= 1.0 {
            self.unmuted = volume;
        }
        self.audio.volume((volume / 100.0) as f32);
        self.shared.update(|s| {
            s.volume = volume;
            save_settings(s);
        });
    }

    // MARK: Local music, history and the queue

    fn from_list<T>(&self, source: &Source, select: impl FnOnce(&mut dyn Iterator<Item = &Song>) -> T) -> T {
        self.shared.read(|s| {
            let songs = match source {
                Source::Daily => &self.daily,
                Source::Playlist => &s.opened_songs,
                Source::Search => &self.results,
                Source::Local => &s.local,
                Source::LocalResults => &self.local_results,
                Source::History => return select(&mut s.history.iter().map(|played| &played.song)),
                Source::Album => &s.album_songs,
                Source::Top => &s.top_songs,
                Source::Artist => &s.artist_songs,
                Source::UserTop => &s.user_top_songs,
            };
            select(&mut songs.iter())
        })
    }

    fn list_of(&self, source: &Source) -> Vec<Song> {
        self.from_list(source, |songs| songs.cloned().collect())
    }

    fn song_at(&self, source: &Source, index: usize) -> Option<Song> {
        self.from_list(source, |songs| songs.nth(index).cloned())
    }

    /// A new queue, `at` playing; Misuzu Music's `setQueue`.
    fn set_queue(&mut self, songs: Vec<Song>, at: usize) {
        self.shared.update(|s| s.fm = false);
        self.fm_waiting = false;
        self.queue = songs;
        self.play_next_count = 0;
        self.shuffle.clear();
        self.at = at.min(self.queue.len().saturating_sub(1));
        if self.shuffling() && self.queue.len() > 1 {
            self.shuffle.generate(self.queue.len(), self.at);
        }
        // A normal watch selection immediately calls start(), which publishes
        // the same queue together with the new track and token.
        if !cfg!(target_os = "watchos") || self.following { self.publish_queue(); }
    }

    fn shuffling(&self) -> bool {
        self.shared.read(|s| s.mode == PlayMode::Shuffle)
    }

    fn queue_edited(&mut self) {
        #[cfg(target_os = "watchos")]
        self.watch.queue_changed();
        self.resume.update(&self.queue, self.at, self.position, self.play_next_count);
        self.publish_queue();
    }

    /// The queue as it plays from the playing song on, round to the songs
    /// before it: in shuffled order while shuffling. Each song keeps its
    /// place in the queue as `index`.
    fn publish_queue(&mut self) {
        self.queue = renumbered(std::mem::take(&mut self.queue));
        let (mut places, playing) = if self.shuffling() && self.queue.len() > 1 {
            self.shuffle.sync(self.queue.len(), self.at);
            (self.shuffle.order.clone(), self.shuffle.position)
        } else {
            ((0..self.queue.len()).collect::<Vec<_>>(), self.at)
        };
        let first = playing.min(places.len());
        places.rotate_left(first);
        if self.shuffling() {
            up_next::show(&mut places, up_next::range(self.at, self.play_next_count));
        }
        #[cfg(not(target_os = "watchos"))]
        {
            // Prefetch the first two upcoming covers, the preceding cover and the current one.
            let soon: Vec<Song> = places
                .iter()
                .skip(1)
                .take(2)
                .map(|&i| &self.queue[i])
                .chain(places.last().filter(|_| places.len() > 3).map(|&i| &self.queue[i]))
                .chain(places.first().map(|&i| &self.queue[i]))
                .cloned()
                .collect();
            crate::covers::prefetch(&self.http, &soon);
        }
        let shown = places.iter().map(|&i| self.queue[i].clone()).collect();
        let at = self.at as i64;
        let play_next_count = self.play_next_count as i64;
        self.shared.update(|s| {
            s.queue = shown;
            s.queue_at = at;
            s.play_next_count = play_next_count;
        });
        self.tell_queue();
        self.report_to_room(false);
    }

    /// Add automatic whole-device / home-directory scan roots (without
    /// duplicating existing entries) and trigger a scan.
    fn auto_scan_local(&mut self) {
        let roots = local::auto_scan_roots();
        if roots.is_empty() {
            return self.shared.fail("未找到可扫描的本机目录");
        }
        let mut added = false;
        for root in roots {
            if !self.library.folders.iter().any(|folder| folder.url == root.url) {
                self.library.folders.push(root);
                added = true;
            }
        }
        if added {
            self.library.save();
            self.publish_library();
        }
        self.rescan();
    }

    /// Wait until any active local-file reader thread holding `url` has exited
    /// and closed its OS file handle (required on Windows before `remove_file`).
    fn release_local_reader(&mut self, url: &str) {
        if self.local_reader.as_ref().is_some_and(|reader| reader.url == url)
            && let Some(reader) = self.local_reader.take()
        {
            reader.stream.cancel();
            let (lock, cvar) = &*reader.done;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let _ = cvar.wait_timeout_while(guard, Duration::from_secs(2), |done| !*done);
        }
    }

    /// Remove entries from `self.queue` that do not satisfy `playable`,
    /// preserving `self.at` and `self.play_next_count`.
    fn remove_unplayable_from_queue(&mut self, playable: impl Fn(&Song) -> bool) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i < self.queue.len() {
            if playable(&self.queue[i]) {
                i += 1;
                continue;
            }
            changed = true;
            self.queue.remove(i);
            if up_next::range(self.at, self.play_next_count).contains(&i) {
                self.play_next_count = self.play_next_count.saturating_sub(1);
            }
            if i < self.at {
                self.at = self.at.saturating_sub(1);
            }
        }
        if self.queue.is_empty() {
            self.at = 0;
            self.play_next_count = 0;
            self.shuffle.clear();
        } else {
            self.at = self.at.min(self.queue.len() - 1);
            let max_next = self.queue.len().saturating_sub(self.at + 1);
            self.play_next_count = self.play_next_count.min(max_next);
        }
        changed
    }

    /// Clear playback completely when no playable track remains in the queue.
    fn clear_playback(&mut self) {
        #[cfg(target_os = "watchos")]
        self.watch.clear();
        self.at = 0;
        self.play_next_count = 0;
        self.shuffle.clear();
        self.position = 0.0;
        self.output_pending = None;
        self.left_at = None;
        self.start_at = None;
        self.paused = false;
        self.lines.clear();
        self.resume.update(&[], 0, 0.0, 0);
        self.shared.update(|s| {
            s.current = None;
            s.current_id = 0;
            s.current_liked = false;
            s.playing = false;
            s.buffering = false;
            s.preview = false;
            s.total = "0:00".into();
            s.format.clear();
            s.lyrics.clear();
            s.lyrics_near.clear();
            s.has_lyrics = false;
            s.line = 0;
            s.browsing = false;
            downloads_changed(s);
            sung(s);
        });
        self.sync_opened_current();
        self.shared.live(|live| {
            live.progress = 0.0;
            live.elapsed = "0:00".into();
            live.lit = -1.0;
        });
        self.publish_queue();
        self.tell_lyrics();
        self.show_now_playing(None);
        self.desktop_lyrics();
        self.speaker_lyrics();
        self.tell_playback();
    }

    /// Delete the Enji-downloaded local file awaiting confirmation, releasing
    /// any active playback file handle first and synchronizing all lists.
    fn delete_download(&mut self) {
        let (url, title) = self.shared.read(|s| {
            if s.delete_download_open {
                (s.delete_download_url.clone(), s.delete_download_title.clone())
            } else {
                (String::new(), String::new())
            }
        });
        self.shared.update(|s| {
            s.delete_download_open = false;
            s.delete_download_url.clear();
            s.delete_download_title.clear();
        });
        if url.is_empty() {
            return;
        }
        if !downloads::holds(&url) {
            return self.shared.fail("只能删除 Enji 下载的本地文件");
        }
        let (was_current, was_playing) = self.shared.read(|s| {
            let current_hit = s.current.as_ref().is_some_and(|song| song.file == url);
            (current_hit, s.playing || s.buffering)
        });
        let reader_hit = self.local_reader.as_ref().is_some_and(|reader| reader.url == url);
        let saved_position = self.position;
        if was_current || reader_hit {
            self.finish_listening();
            self.token += 1;
            self.audio.stop();
            if let Some(stream) = self.stream.take() {
                stream.cancel();
            }
            self.release_local_reader(&url);
            self.paused = true;
            self.seeking = None;
            self.normalization.reset_track();
        }
        if let Err(message) = downloads::remove_download(&mut self.downloaded, &url) {
            if was_current {
                self.shared.update(|s| {
                    s.playing = false;
                    s.buffering = false;
                });
                self.show_left(saved_position, false);
                self.show_now_playing(None);
                self.show_desktop_lyrics();
                self.speaker_lyrics();
                self.tell_playback();
            }
            return self.shared.fail(message);
        }
        if self.library.remove_track(&url) {
            let library = self.library.clone();
            tokio::task::spawn_blocking(move || local::tidy_covers(&library));
        }
        self.publish_library();
        let netease = self.shared.read(|s| s.netease);
        let playable = |song: &Song| !song.file.is_empty() || (netease && song.id > 0);
        if was_current {
            if self.queue.get(self.at).is_some_and(playable) {
                self.lines.clear();
                self.shared.update(|s| {
                    s.playing = false;
                    s.buffering = false;
                    s.format.clear();
                    s.lyrics.clear();
                    s.lyrics_near.clear();
                    s.has_lyrics = false;
                    s.line = 0;
                    s.browsing = false;
                    sung(s);
                });
                self.show_left(0.0, true);
                self.publish_queue();
                self.tell_lyrics();
                self.show_now_playing(Some(0.0));
                self.desktop_lyrics();
                self.speaker_lyrics();
                self.tell_playback();
            } else {
                self.remove_unplayable_from_queue(playable);
                if self.queue.is_empty() {
                    self.clear_playback();
                } else if was_playing {
                    self.start(self.at);
                } else {
                    let next = self.queue[self.at].clone();
                    let liked = self.liked.contains(&next.id);
                    self.lines.clear();
                    self.shared.update(|s| {
                        s.current = Some(next.clone());
                        s.current_id = next.id;
                        s.current_liked = liked;
                        s.playing = false;
                        s.buffering = false;
                        s.preview = false;
                        s.total = next.duration.clone();
                        s.format.clear();
                        s.lyrics.clear();
                        s.lyrics_near.clear();
                        s.has_lyrics = false;
                        s.line = 0;
                        s.browsing = false;
                        downloads_changed(s);
                        sung(s);
                    });
                    self.sync_opened_current();
                    self.show_left(0.0, true);
                    self.publish_queue();
                    self.tell_lyrics();
                    self.show_now_playing(Some(0.0));
                    self.desktop_lyrics();
                    self.speaker_lyrics();
                    self.tell_playback();
                }
            }
        } else {
            self.remove_unplayable_from_queue(playable);
            self.queue_edited();
        }
        self.shared.tell(format!("已删除《{title}》的本地文件"));
    }

    /// Read the local folders again, away from the worker; while a scan
    /// reads, the next one waits for it.
    fn rescan(&mut self) {
        if self.library.folders.is_empty() {
            return;
        }
        if self.scanning {
            self.scan_again = true;
            return;
        }
        self.scanning = true;
        let library = self.library.clone();
        let jobs = self.jobs.clone();
        self.shared.update(|s| s.scanning = true);
        tokio::task::spawn_blocking(move || {
            let report = |tracks, done, total| {
                let _ = jobs.send(Job::ScanRead { tracks, done, total });
            };
            let library = library.scan(now_ms(), report);
            let _ = jobs.send(Job::Scanned(library));
        });
    }

    /// The playing song as the system shows it, at `position` seconds or
    /// where it plays now; nothing when no song is on.
    fn show_now_playing(&self, position: Option<f64>) {
        let current = self.shared.read(|s| {
            s.current.clone().map(|song| {
                let liked = (s.login == Login::In && song.id > 0).then_some(s.current_liked);
                (song, s.playing, liked)
            })
        });
        let now = current.map(|(song, playing, liked)| bern::now_playing::NowPlaying {
            title: song.name,
            artist: song.artists,
            album: song.album,
            artwork: self.now_artwork.as_ref().filter(|(token, _)| *token == self.token).map(|(_, bytes)| bytes.clone()),
            duration: song.seconds,
            position: position.unwrap_or(self.position),
            playing,
            liked,
        });
        #[cfg(target_os = "watchos")]
        crate::watch_media::update(now);
        #[cfg(not(target_os = "watchos"))]
        bern::now_playing::update(now.as_ref());
    }

    /// The sung line and the next (or its translation) floating over the
    /// screen while desktop lyrics are on; the song's name before its lyrics
    /// come; nothing when they are off or no song is on.
    fn desktop_lyrics(&mut self) {
        let line = self.shared.read(|s| {
            json!({ "text": s.lyric_now, "translation": s.lyric_now_translation, "next": s.lyric_next, "index": s.line })
        });
        self.send_plugins("lyric", line);
        self.show_desktop_lyrics();
    }

    /// The desktop lyrics as they are now, with their bar: playback, the
    /// lock and closing; locked, only the lock.
    fn show_desktop_lyrics(&self) {
        use bern::overlay::{Button, Line, Overlay};
        let shown = self.shared.read(|s| {
            let song = s.current.as_ref().filter(|_| s.desktop_lyrics)?;
            let (first, second) = if s.lyric_now.is_empty() {
                (song.name.clone(), song.artists.clone())
            } else if s.show_translation && !s.lyric_now_translation.is_empty() {
                (s.lyric_now.clone(), s.lyric_now_translation.clone())
            } else {
                (s.lyric_now.clone(), s.lyric_next.clone())
            };
            let (lit, clock, since) = enji_kit::live::read(|live| (live.lit, live.clock, live.since));
            let route = (lit >= 0.0 && !s.lyric_now.is_empty())
                .then(|| bern::overlay::Route::new(&s.lyric_now_path, clock, since));
            let first_ruby = if s.show_furigana && !s.lyric_now.is_empty() { s.lyric_now_ruby.clone() } else { String::new() };
            let second_ruby = if s.show_furigana && !s.lyric_now.is_empty()
                && !(s.show_translation && !s.lyric_now_translation.is_empty()) {
                s.lyric_next_ruby.clone()
            } else { String::new() };
            let font_family = fonts::effective_lyric_font(&s.lyric_font, &s.ui_font);
            Some((first, second, first_ruby, second_ruby, route, s.desktop_lyrics_locked, s.playing, s.desktop_style.clone(), s.desktop_style_supported, font_family))
        });
        let Some((first, second, first_ruby, second_ruby, route, locked, playing, mut style, adjustable, font_family)) = shown else {
            return bern::overlay::hide(desktop_style::OVERLAY_ID);
        };
        if let Some(rgb) = self.plugin_desktop_color(true) {
            style.primary_rgb = rgb;
        }
        if let Some(rgb) = self.plugin_desktop_color(false) {
            style.secondary_rgb = rgb;
        }
        let button = |id: &str, symbol: &str| Button { id: id.into(), symbol: symbol.into(), while_locked: false };
        let mut buttons = vec![
            button("previous", "backward.fill"),
            button("toggle", if playing { "pause.fill" } else { "play.fill" }),
            button("next", "forward.fill"),
        ];
        if adjustable {
            buttons.push(button("style", "gearshape"));
        }
        buttons.push(Button { id: "lock".into(), symbol: if locked { "lock.open.fill" } else { "lock.fill" }.into(), while_locked: true });
        buttons.push(button("close", "xmark"));
        bern::overlay::show_styled(
            desktop_style::OVERLAY_ID,
            &Overlay {
                lines: vec![
                    Line { text: first, ruby: first_ruby, size: style.primary_size, bold: true, color: desktop_style::color(&style, true), lit: None, route },
                    Line { text: second, ruby: second_ruby, size: style.secondary_size, bold: false, color: desktop_style::color(&style, false), lit: None, route: None },
                ],
                place: bern::overlay::Place::Free,
                locked,
                buttons,
            },
            desktop_style::text(&style, font_family),
        );
    }

    fn flush_desktop_style(&mut self) {
        if self.desktop_save_after.take().is_some() {
            self.shared.read(save_settings);
        }
    }

    fn edit_desktop_style(&mut self, edit: DesktopEdit) {
        if !self.shared.read(|s| s.desktop_style_supported) {
            return;
        }
        self.shared.update(|s| edit.apply(&mut s.desktop_style));
        self.desktop_save_after = Some(Instant::now() + Duration::from_millis(400));
        self.show_desktop_lyrics();
    }

    fn enter_mini_window(&mut self) {
        if !self.shared.read(|s| s.mini_window_supported) {
            return;
        }
        self.mini_opening_until = Some(Instant::now() + MINI_OPEN_GRACE);
        self.shared.update(|s| {
            s.mini_window = true;
        });
        bern::window::open(MINI_WINDOW_ID);
        bern::window::close(MAIN_WINDOW_ID);
    }

    fn set_mini_window(&mut self, shown: bool) {
        if !self.shared.read(|s| s.mini_window_supported) {
            return;
        }
        if shown {
            self.mini_opening_until = Some(Instant::now() + MINI_OPEN_GRACE);
            self.shared.update(|s| {
                s.mini_window = true;
            });
            bern::window::open(MINI_WINDOW_ID);
        } else {
            self.mini_opening_until = None;
            bern::window::close(MINI_WINDOW_ID);
            self.shared.update(|s| {
                s.mini_window = false;
                s.mini_volume_open = false;
                s.mini_playlist_open = false;
            });
        }
    }

    fn toggle_mini_window(&mut self) {
        if !self.shared.read(|s| s.mini_window_supported) {
            return;
        }
        let open = bern::window::is_open(MINI_WINDOW_ID) || self.shared.read(|s| s.mini_window);
        if open {
            self.restore_from_mini();
        } else {
            self.enter_mini_window();
        }
    }

    fn restore_from_mini(&mut self) {
        self.mini_opening_until = None;
        bern::window::open(MAIN_WINDOW_ID);
        bern::window::close(MINI_WINDOW_ID);
        self.shared.update(|s| {
            s.mini_window = false;
            s.mini_volume_open = false;
            s.mini_playlist_open = false;
        });
    }

    fn close_mini_window(&mut self) {
        self.mini_opening_until = None;
        bern::window::close(MINI_WINDOW_ID);
        self.shared.update(|s| {
            s.mini_window = false;
            s.mini_volume_open = false;
            s.mini_playlist_open = false;
        });
    }

    fn sync_mini_window_open(&mut self) {
        if !self.shared.read(|s| s.mini_window_supported) {
            return;
        }
        let open_now = bern::window::is_open(MINI_WINDOW_ID);
        if open_now {
            self.mini_opening_until = None;
            if !self.shared.read(|s| s.mini_window) {
                self.shared.update(|s| {
                    s.mini_window = true;
                });
            }
            return;
        }
        if self.mini_opening_until.is_some_and(|until| Instant::now() < until) {
            return;
        }
        self.mini_opening_until = None;
        if self.shared.read(|s| s.mini_window) {
            self.shared.update(|s| {
                s.mini_window = false;
                s.mini_volume_open = false;
                s.mini_playlist_open = false;
            });
        }
    }

    /// The sung line, or the song's name before singing starts, on a
    /// connected speaker screen while speaker lyrics are on and the song
    /// plays.
    fn speaker_lyrics(&mut self) {
        let active = self.shared.read(|s| {
            let on = s.speaker_lyrics
                && (s.playing || s.buffering)
                && !self.paused
                && self.left_at.is_none();
            let song = s.current.as_ref().filter(|_| on)?;
            Some((song.name.clone(), s.has_lyrics, s.lyric_now.clone()))
        });
        let next = active.and_then(|(name, has_lyrics, lyric_now)| {
            let shown = if self.lines.is_empty() && has_lyrics && !lyric_now.trim().is_empty() {
                crate::k20::screen_line(
                    &name,
                    &[lyrics::Line {
                        time: 0.0,
                        text: lyric_now,
                        translation: None,
                        ruby: Vec::new(),
                        words: Vec::new(),
                    }],
                    self.position,
                )
            } else {
                crate::k20::screen_line(&name, &self.lines, self.position)
            };
            shown.map(|line| (self.token, line))
        });
        if self.speaker_shown == next {
            return;
        }
        self.speaker_shown = next.clone();
        crate::k20::show(self.token, next.as_ref().map(|(_, line)| line.as_str()));
    }

    /// Start the enabled plugins, show them, and tell them what plays.
    fn start_plugins(&mut self) {
        // Old releases did not grant playback or gain control. Neither an app upgrade nor
        // replacing an installed package while Enji was closed constitutes user consent.
        let saved = store::settings();
        let installed = plugins::installed();
        self.enabled_plugins.retain(|id| installed.iter().find(|(p, _)| &p.id == id).is_some_and(|(p, _)| {
            plugin_api::writes_granted(p, |permission| saved["plugin_writes"][id.as_str()][permission].as_bool() == Some(true))
        }));
        let (plugins, errors) = plugins::Plugins::start(&self.enabled_plugins);
        self.plugins = plugins;
        for message in errors {
            self.shared.fail(message);
        }
        self.publish_plugins();
        self.greet_plugins();
    }

    /// The installed plugins, and the market's with what is installed and
    /// newer.
    fn publish_plugins(&mut self) {
        let installed = plugins::installed();
        self.normalization.scopes.clear();
        let shown: Vec<Plugin> = installed.iter().map(|(pack, _)| {
            let enabled = self.plugins.is_running(&pack.id);
            let values = plugins::setting_values(pack);
            if enabled && pack.has("audio_gain") {
                // A changed setting or upgraded policy must not reuse a stale suggestion.
                let scope = normalization::digest(json!([pack.id, pack.version, values]).to_string().as_bytes());
                self.normalization.scopes.insert(pack.id.clone(), scope);
            }
            plugin_api::installed_row(pack, enabled, &values)
        }).collect();
        // The last meter subscriber may just have been disabled: the quick tick then stops.
        audio::follow_beat(self.plugins.wants_audio());
        let offers: Vec<Offer> = self
            .listings
            .iter()
            .map(|listing| {
                let have = installed.iter().find(|(pack, _)| pack.id == listing.pack.id);
                Offer {
                    id: listing.pack.id.clone(),
                    name: listing.pack.name.clone(),
                    version: listing.pack.version.clone(),
                    description: listing.pack.description.clone(),
                    author: listing.pack.author.clone(),
                    audio_gain: listing.pack.has("audio_gain"),
                    playback_control: listing.pack.has("playback_control"),
                    installed: have.is_some(),
                    newer: have.is_some_and(|(pack, _)| plugins::is_newer(&listing.pack.version, &pack.version)),
                    fits: listing.pack.fits_here(),
                    platforms: listing.pack.platforms_label(),
                }
            })
            .collect();
        self.shared.update(|s| {
            s.has_plugins = !shown.is_empty();
            s.has_gain_plugins = shown.iter().any(|p| p.enabled && p.audio_gain);
            s.has_player_actions = shown.iter().any(|p| p.enabled && !p.player_actions.is_empty());
            s.has_track_actions = shown.iter().any(|p| p.enabled && !p.track_actions.is_empty());
            if !shown.iter().any(|p| p.enabled && p.audio_gain && p.id == s.loudness_provider) {
                s.loudness_provider.clear();
            }
            if !(if s.plugin_action_player { s.has_player_actions } else { s.has_track_actions }) {
                s.plugin_action_song = None;
            }
            s.plugins = shown;
            s.has_offers = !offers.is_empty();
            s.offers = offers;
        });
    }

    /// What the plugins may read with each event.
    fn plugin_snapshot(&self) -> Value {
        self.shared.read(|s| {
            json!({
                "playing": s.playing, "position": self.position,
                "duration": s.current.as_ref().map_or(0.0, |song| song.seconds),
                "mode": plugin_api::mode_name(&s.mode),
                "desktopLyrics": s.desktop_lyrics && s.current.is_some(),
                "taskbarTheme": if self.taskbar_light { "light" } else { "dark" },
                "playbackToken": s.current.as_ref().map(|_| self.token.to_string()),
                "song": s.current.as_ref().map(plugin_api::public_song),
                "loudness": self.normalization.snapshot(self.token, s.loudness_enabled, &s.loudness_provider),
            })
        })
    }

    fn send_plugins(&mut self, event: &str, data: Value) {
        if self.plugins.is_empty() {
            return;
        }
        let snapshot = self.plugin_snapshot();
        self.plugins.send(event, &data, &snapshot);
    }

    /// The song that plays and its sung line, for plugins that just
    /// started or a song that just began.
    fn greet_plugins(&mut self) {
        if self.plugins.is_empty() {
            return;
        }
        let song = self.plugin_snapshot()["song"].clone();
        if !song.is_null() {
            self.send_plugins("song", song);
        }
        let line = self.shared.read(|s| {
            json!({ "text": s.lyric_now, "translation": s.lyric_now_translation, "next": s.lyric_next, "index": s.line })
        });
        self.send_plugins("lyric", line);
        self.tell_playback();
        self.tell_loudness();
    }

    fn plugin_desktop_color(&self, primary: bool) -> Option<i64> {
        self.desktop_lyric_colors.iter().rev().find_map(|(_, p, s)| if primary { *p } else { *s })
    }

    fn set_plugin_desktop_color(&mut self, plugin: &str, primary: Option<i64>, secondary: Option<i64>) {
        let before = (self.plugin_desktop_color(true), self.plugin_desktop_color(false));
        self.desktop_lyric_colors.retain(|(id, _, _)| id != plugin);
        if primary.is_some() || secondary.is_some() {
            self.desktop_lyric_colors.push((plugin.to_owned(), primary, secondary));
        }
        let after = (self.plugin_desktop_color(true), self.plugin_desktop_color(false));
        if before != after {
            self.show_desktop_lyrics();
        }
    }

    /// The music's loudness for the plugins that hear it, and what the
    /// plugins asked for.
    fn plugin_tick(&mut self) {
        if !self.plugins.is_empty() && self.taskbar_theme_checked.elapsed() >= Duration::from_millis(500) {
            self.taskbar_theme_checked = Instant::now();
            let light = bern::overlay::taskbar_light();
            if light != self.taskbar_light {
                self.taskbar_light = light;
                let theme = if light { "light" } else { "dark" };
                self.send_plugins("taskbarTheme", json!({ "theme": theme, "light": light }));
            }
        }
        let (playing, desktop_visible) = self.shared.read(|s| (s.playing, s.desktop_lyrics && s.current.is_some()));
        let hearing = self.plugins.wants_audio();
        audio::follow_beat(hearing);
        if playing && hearing {
            // Only a beat told since the last time; two would not be seen apart.
            let (told, beat) = audio::beat();
            let strength = if told != self.beats_told { beat.strength } else { 0.0 };
            self.beats_told = told;
            // A beat goes at once. Between beats the loudness goes less
            // often: each event crosses over to the plugin on the UI thread.
            if strength > 0.0 || self.plugins_heard.elapsed() >= HEARD_EVERY {
                self.plugins_heard = Instant::now();
                let (level, bass) = audio::levels();
                let position = self.position;
                self.send_plugins("audio", json!({ "level": level, "bass": bass, "beat": strength, "bpm": beat.bpm, "position": position }));
            }
        }
        if self.plugins.wants_frames() && (desktop_visible || !self.plugin_overlays.is_empty()) {
            let elapsed = self.plugins_framed.elapsed();
            if elapsed >= FRAME_EVERY {
                self.plugins_framed = Instant::now();
                let dt = elapsed.as_secs_f64().min(0.1);
                let time = self.plugins_started.elapsed().as_secs_f64();
                self.plugins.send_frame(&json!({
                    "time": time,
                    "dt": dt,
                    "playing": playing,
                    "desktopLyrics": desktop_visible,
                }));
            }
        }
        for (plugin, call) in self.plugins.calls() {
            match call {
                plugins::Call::OverlayShow(id, spec) => {
                    let id = plugins::overlay_id(&plugin, &id);
                    bern::overlay::show_styled(&id, &plugins::overlay(&spec), plugins::overlay_style(&spec));
                    self.plugin_overlays.insert(id);
                }
                plugins::Call::OverlayHide(id) => {
                    let id = plugins::overlay_id(&plugin, &id);
                    bern::overlay::hide(&id);
                    self.plugin_overlays.remove(&id);
                }
                plugins::Call::DesktopLyricColor { primary, secondary } => {
                    self.set_plugin_desktop_color(&plugin, primary, secondary);
                }
                plugins::Call::WantFrames(_) => {}
                plugins::Call::CoverPulse(strength) => self.shared.live(|live| {
                    if strength < 0.34 {
                        live.pulse_soft += 1;
                    } else if strength < 0.67 {
                        live.pulse += 1;
                    } else {
                        live.pulse_strong += 1;
                    }
                }),
                plugins::Call::Toast(message) => self.shared.tell(message),
                plugins::Call::Log(message) => eprintln!("plugin {plugin}: {message}"),
                plugins::Call::QueuePage { request_id, offset, limit } => self.plugin_queue_page(&plugin, &request_id, offset, limit),
                plugins::Call::LyricsTimeline { request_id, playback_token, offset, limit } => {
                    self.plugin_lyrics_page(&plugin, &request_id, &playback_token, offset, limit);
                }
                plugins::Call::PlaybackControl { operation, playback_token, seconds } => self.plugin_control(&operation, &playback_token, seconds),
                plugins::Call::SuggestTrackGain { source_key, gain_db } => {
                    if self.shared.read(|s| s.loudness_enabled && s.loudness_provider == plugin) {
                        self.normalization.suggest(&plugin, &source_key, gain_db);
                    }
                }
                plugins::Call::StorageSet(..) => {}
            }
        }
    }

    /// Take down the overlays and transient desktop lyric color overrides a plugin put up.
    fn hide_plugin_overlays(&mut self, plugin: &str) {
        let prefix = plugins::overlay_id(plugin, "");
        let mine: Vec<String> = self.plugin_overlays.iter().filter(|id| id.starts_with(&prefix)).cloned().collect();
        for id in mine {
            bern::overlay::hide(&id);
            self.plugin_overlays.remove(&id);
        }
        self.set_plugin_desktop_color(plugin, None, None);
    }

    /// Read or download `song`'s cover for the system's now playing.
    fn fetch_now_artwork(&mut self, song: &Song) {
        self.now_artwork = None;
        let (url, http, jobs, token) = (song.artwork.url.clone(), self.http.clone(), self.jobs.clone(), self.token);
        if url.starts_with("file:") {
            if let Some(path) = bern::files::file_path(&url) {
                tokio::task::spawn_blocking(move || {
                    if let Ok(bytes) = std::fs::read(path) {
                        let _ = jobs.send(Job::NowArtwork { token, bytes: Arc::new(bytes) });
                    }
                });
            }
        } else if url.starts_with("http") {
            tokio::spawn(async move {
                if let Ok(response) = http.get(&url).send().await.and_then(|r| r.error_for_status())
                    && let Ok(bytes) = response.bytes().await
                {
                    let _ = jobs.send(Job::NowArtwork { token, bytes: Arc::new(bytes.to_vec()) });
                }
            });
        }
    }

    /// The downloaded files of `tracks` known as their NetEase songs, without
    /// searching.
    fn downloaded_origins(&self, tracks: &mut [local::Track]) {
        for track in tracks.iter_mut().filter(|track| track.netease_id <= 0) {
            if let Some(origin) = self.downloaded.get(&track.url) {
                track.netease_id = origin.id;
                track.netease_album = origin.album;
                track.netease_artist = origin.artist;
                track.matched = "manual".into();
            }
        }
    }

    /// Download `song` from NetEase, unless it is not a NetEase song, a copy
    /// is here already, or it is downloading.
    fn download(&mut self, song: Song) {
        if song.id <= 0 {
            return self.shared.fail(format!("《{}》是本地歌曲，不用下载", song.name));
        }
        if !song.file.is_empty() {
            return self.shared.tell(format!("《{}》已在本地", song.name));
        }
        let (netease, quality, busy) =
            self.shared.read(|s| (s.netease, s.quality.clone(), s.downloads.iter().any(|download| download.id == song.id)));
        if !netease {
            return self.shared.fail("网易云音乐已在设置中关闭");
        }
        if busy {
            return self.shared.tell(format!("《{}》正在下载", song.name));
        }
        self.shared.update(|s| {
            s.downloads.push(Download { id: song.id, name: song.name.clone(), artists: song.artists.clone(), progress: 0.0 });
            downloads_changed(s);
        });
        self.shared.tell(format!("开始下载《{}》", song.name));
        let (client, http, jobs) = (enji_kit::client(), self.http.clone(), self.jobs.clone());
        tokio::spawn(async move {
            let id = song.id;
            // Reported each percent, not each chunk.
            let shown = std::sync::atomic::AtomicI64::new(-1);
            let progress = |part: f64| {
                let percent = (part * 100.0) as i64;
                if shown.swap(percent, std::sync::atomic::Ordering::Relaxed) != percent {
                    let _ = jobs.send(Job::DownloadProgress { id, progress: part.clamp(0.0, 1.0) });
                }
            };
            let job = match downloads::fetch(&client, &http, &song, audio_cache::quality_tag(&quality), progress).await {
                Ok(path) => Job::Downloaded { song, path },
                Err(message) => Job::DownloadFailed { id, message },
            };
            let _ = jobs.send(job);
        });
    }

    /// The library as the interface shows it: the newest songs first.
    fn publish_library(&mut self) {
        let songs = local::library_songs(&self.library.tracks);
        enji_kit::copies::set_copies(&songs);
        self.redress();
        let seconds: f64 = songs.iter().map(|song| song.seconds).sum();
        let minutes = (seconds / 60.0).round() as i64;
        let folders: Vec<Folder> = self
            .library
            .folders
            .iter()
            .enumerate()
            .map(|(i, folder)| Folder {
                key: i as i64,
                path: folder.place(),
                name: folder.name.clone(),
                count: self.library.tracks.iter().filter(|track| track.folder == folder.url).count() as i64,
            })
            .collect();
        self.shared.update(|s| {
            s.has_local = !songs.is_empty();
            s.local_count = songs.len() as i64;
            s.local_hours = minutes / 60;
            s.local_minutes = minutes % 60;
            let mut songs = songs;
            arrange(&mut songs, &s.order, s.order_reversed);
            s.local = songs;
            s.has_folders = !folders.is_empty();
            s.folders = folders;
        });
    }

    /// The songs from NetEase in the lists and the queue played from their
    /// local copies, where there are; stale files removed from the library
    /// are cleared everywhere.
    fn redress(&mut self) {
        enji_kit::dress_all(&mut self.queue);
        enji_kit::dress_all(&mut self.top_all);
        enji_kit::dress_all(&mut self.top_week);
        enji_kit::dress_all(&mut self.daily);
        enji_kit::dress_all(&mut self.results);
        if let Some((before, _)) = &mut self.before_heart {
            enji_kit::dress_all(before);
        }
        self.local_results.retain(|song| !song.file.is_empty() && enji_kit::copies::has_file(&song.file));
        let mut history_changed = false;
        for entry in &mut self.history {
            let before = (entry.song.file.clone(), entry.song.downloaded);
            enji_kit::copies::dress(&mut entry.song);
            if entry.song.file != before.0 || entry.song.downloaded != before.1 {
                history_changed = true;
            }
        }
        if history_changed {
            self.save_history();
        }
        self.shared.update(|s| {
            for list in [&mut s.opened_songs, &mut s.album_songs, &mut s.artist_songs, &mut s.queue, &mut s.top_songs] {
                enji_kit::dress_all(list);
            }
            for song in &mut s.user_top_songs {
                enji_kit::copies::dress(song);
            }
            // The playing song too: once it is downloaded, there is no more
            // to download; once its download is deleted, clear stale local state.
            if let Some(current) = &mut s.current {
                enji_kit::copies::dress(current);
            }
        });
    }

    /// Match the local files not tried yet with NetEase's songs, one search
    /// at a time, a little apart.
    fn match_library(&mut self) {
        let (netease, online) = self.shared.read(|s| (s.netease, s.online_info));
        if self.auto_matching || !netease || !online {
            return;
        }
        let todo: Vec<(String, String, String, f64)> = self
            .library
            .tracks
            .iter()
            .filter(|track| track.matched.is_empty())
            .map(|track| (track.url.clone(), track.title.clone(), track.artists.clone(), track.seconds))
            .collect();
        if todo.is_empty() {
            return;
        }
        self.auto_matching = true;
        let total = todo.len() as i64;
        self.shared.update(|s| {
            s.auto_matching = true;
            s.match_done = 0;
            s.match_total = total;
        });
        let (client, jobs, shared) = (enji_kit::client(), self.jobs.clone(), self.shared.clone());
        tokio::spawn(async move {
            for (url, title, artists, seconds) in todo {
                // Turning NetEase or online info off stops it before the
                // next search; turned on again, it goes on from there.
                if !shared.read(|s| s.netease && s.online_info) {
                    break;
                }
                let found = match search_songs(&client, &title, &artists, 10).await {
                    Some(found) => Some(best_match(&found, &title, &artists, seconds).map(found_of)),
                    None => None,
                };
                if jobs.send(Job::Matched { url, found }).is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(1200)).await;
            }
            let _ = jobs.send(Job::MatchingDone);
        });
    }

    /// Search NetEase for the local song at `index` of a list, to choose
    /// its NetEase song by hand.
    fn begin_matching(&mut self, source: Source, index: usize) {
        let Some(song) = self.song_at(&source, index).filter(|song| !song.file.is_empty()) else { return };
        let (title, artists) = self
            .library
            .tracks
            .iter()
            .find(|track| track.url == song.file)
            .map(|track| (track.title.clone(), track.artists.clone()))
            .unwrap_or((song.name.clone(), song.artists.clone()));
        self.shared.update(|s| s.matching = Some(song));
        self.find_candidates(title, artists);
    }

    /// NetEase's songs for the words, to choose the one being matched from.
    fn find_candidates(&mut self, title: String, artists: String) {
        self.shared.update(|s| {
            s.match_candidates.clear();
            s.has_match_candidates = false;
            s.match_loading = true;
        });
        let (client, shared) = (enji_kit::client(), self.shared.clone());
        tokio::spawn(async move {
            let found = search_songs(&client, &title, &artists, 20).await.unwrap_or_default();
            let candidates = convert::songs(&Value::Array(found), &Value::Null);
            shared.update(|s| {
                s.has_match_candidates = !candidates.is_empty();
                s.match_candidates = candidates;
                s.match_loading = false;
            });
        });
    }

    /// The song being matched by hand is `found`, or no NetEase song.
    fn set_match(&mut self, found: Option<Found>, how: &str) {
        let Some(song) = self.shared.read(|s| s.matching.clone()) else { return };
        if let Some(track) = self.library.tracks.iter_mut().find(|track| track.url == song.file) {
            apply_match(track, found, how);
        }
        self.library.save();
        self.shared.update(|s| s.matching = None);
        self.publish_library();
        // The queue had the song by its old id.
        let Some(now) = self.shared.read(|s| s.local.iter().find(|one| one.file == song.file).cloned()) else { return };
        for one in self.queue.iter_mut().filter(|one| one.file == song.file) {
            *one = Song { index: one.index, rank: one.rank, ..now.clone() };
        }
        self.publish_queue();
    }

    fn load_history(&mut self) {
        self.history = store::history()
            .iter()
            .map(|value| Entry {
                song: convert::song_from_json(&value["song"], 0),
                at: value["at"].as_i64().unwrap_or(0),
                plays: value["plays"].as_i64().unwrap_or(1),
            })
            .filter(|entry| entry.song.id != 0)
            .collect();
        self.publish_history();
    }

    fn save_history(&self) {
        let kept: Vec<Value> = self
            .history
            .iter()
            .map(|entry| serde_json::json!({ "song": convert::song_json(&entry.song), "at": entry.at, "plays": entry.plays }))
            .collect();
        store::save_history(&kept);
        self.publish_history();
    }

    /// The history as it shows: with NetEase off, only the local songs.
    fn publish_history(&self) {
        let netease = self.shared.read(|s| s.netease);
        let played: Vec<Played> = self
            .history
            .iter()
            .filter(|entry| netease || !entry.song.file.is_empty())
            .enumerate()
            .map(|(i, entry)| Played {
                key: i as i64,
                song: Song { index: i as i64, rank: i as i64 + 1, ..entry.song.clone() },
                when: when(entry.at),
                plays: entry.plays,
            })
            .collect();
        self.shared.update(|s| {
            s.has_history = !played.is_empty();
            s.history = played;
        });
    }

    /// `song` played now: first in the history, once more.
    fn record(&mut self, song: Song) {
        let plays = match self.history.iter().position(|entry| entry.song.id == song.id) {
            Some(place) => self.history.remove(place).plays + 1,
            None => 1,
        };
        self.history.insert(0, Entry { song, at: now_ms(), plays });
        self.history.truncate(HISTORY);
        self.save_history();
    }

    /// Every list shows the play counts as they are now.
    fn show_counts(&mut self) {
        crate::plays::dress(&mut self.queue);
        self.shared.update(|s| {
            for list in [
                &mut s.opened_songs,
                &mut s.album_songs,
                &mut s.artist_songs,
                &mut s.queue,
                &mut s.local,
            ] {
                crate::plays::dress(list);
            }
            for played in &mut s.history {
                crate::plays::dress(std::slice::from_mut(&mut played.song));
            }
        });
    }

    /// NetEase's all-time counts of the account's most played songs.
    fn load_plays(&self) {
        let (client, jobs, uid) = (enji_kit::client(), self.jobs.clone(), self.uid);
        if uid <= 0 {
            return;
        }
        tokio::spawn(async move {
            let Ok(r) = client.user_record(&Query::new().param("uid", &param(uid)).param("type", "0")).await else {
                return;
            };
            let found: std::collections::HashMap<i64, i64> = r.body["allData"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter_map(|one| Some((one["song"]["id"].as_i64()?, one["playCount"].as_i64()?)))
                        .collect()
                })
                .unwrap_or_default();
            crate::plays::set_netease(found);
            let _ = jobs.send(Job::Counted);
        });
    }

    // MARK: Albums and singers

    /// `kind` `id` opened over what is open; opened already on top, nothing
    /// more.
    fn push(&mut self, kind: Detail, id: i64) {
        self.details.push(kind.clone(), id);
        let base = self.details.base_detail();
        let overlay = self.details.overlay_detail();
        self.shared.update(|s| {
            match kind {
                Detail::Playlist if s.opened.as_ref().map(|list| list.id) != Some(id) => {
                    s.opened_scroll_key.clear();
                }
                Detail::Album if s.album.as_ref().map(|album| album.id) != Some(id) => {
                    s.album_scroll_key.clear();
                }
                Detail::Artist if s.artist.as_ref().map(|artist| artist.id) != Some(id) => {
                    s.artist_scroll_key.clear();
                }
                Detail::User if s.user.as_ref().map(|user| user.id) != Some(id) => {
                    s.user_scroll_key.clear();
                }
                Detail::Account => {
                    s.account_scroll_key = scroll_key("account", id);
                }
                _ => {}
            }
            s.detail = base;
            s.overlay_detail = overlay;
        });
    }

    /// Publish both detail layers and load the active top entry again when
    /// what it shows was replaced by another of its kind.
    fn sync_details(&mut self) {
        let base = self.details.base_detail();
        let overlay = self.details.overlay_detail();
        let overlay_active = self.details.overlay_active;
        let Some((kind, id)) = self.details.active_top() else {
            self.cancel_open();
            self.open_incomplete = None;
            self.clear_opened_locate_state();
            return self.shared.update(|s| {
                s.detail = Detail::Page;
                s.overlay_detail = Detail::Page;
                s.detail_overlay = overlay_active;
                s.opened = None;
                s.opened_scroll_key.clear();
                s.opened_loading = false;
                s.opened_more = false;
                s.opened_loaded = 0;
                s.opened_total = 0;
                s.opened_has_current = false;
                s.opened_locating = false;
                s.album = None;
                s.album_scroll_key.clear();
                s.artist = None;
                s.artist_scroll_key.clear();
                s.user = None;
                s.user_scroll_key.clear();
                s.user_loading = false;
                s.user_error.clear();
            });
        };
        if kind != Detail::Playlist {
            self.cancel_open_for_leave();
        }
        let shown = self.shared.read(|s| match kind {
            Detail::Playlist => s.opened.as_ref().map(|list| list.id),
            Detail::Album => s.album.as_ref().map(|album| album.id),
            Detail::Artist => s.artist.as_ref().map(|artist| artist.id),
            Detail::User => s.user.as_ref().map(|user| user.id),
            Detail::Account => Some(id),
            Detail::Page => None,
        });
        self.shared.update(|s| {
            if shown != Some(id) {
                match kind {
                    Detail::Playlist => s.opened_scroll_key.clear(),
                    Detail::Album => s.album_scroll_key.clear(),
                    Detail::Artist => s.artist_scroll_key.clear(),
                    Detail::User => s.user_scroll_key.clear(),
                    Detail::Account | Detail::Page => {}
                }
            }
            s.detail = base;
            s.overlay_detail = overlay;
            s.detail_overlay = overlay_active;
        });
        let reload_playlist = kind == Detail::Playlist && self.open_incomplete == Some(id);
        if shown != Some(id) || reload_playlist {
            match kind {
                Detail::Playlist => self.open(id, None),
                Detail::Album => self.load_album(id),
                Detail::Artist => self.load_artist(id),
                Detail::User => self.load_user(id),
                Detail::Account | Detail::Page => {}
            }
        }
    }

    /// The songs of the range chosen on the account page.
    fn show_top_songs(&self) {
        let (all, week) = (self.top_all.clone(), self.top_week.clone());
        self.shared.update(|s| {
            s.top_songs = if s.top_range == TopRange::Week { week } else { all };
            s.has_top_songs = !s.top_songs.is_empty();
        });
    }

    /// What NetEase says of the account, and which years have a report:
    /// asked each time, so a new report shows the day it is up.
    fn load_profile(&self) {
        let (client, http, jobs, id) = (enji_kit::client(), self.http.clone(), self.jobs.clone(), self.uid);
        tokio::spawn(async move {
            let uid = param(id);
            let by_uid = Query::new().param("uid", &uid);
            let nothing = Query::new();
            let all_time = Query::new().param("uid", &uid).param("type", "0");
            let this_week = Query::new().param("uid", &uid).param("type", "1");
            let (detail, total, level, counts, vip, years, all, week, medals, reports) = tokio::join!(
                client.user_detail(&by_uid),
                client.listen_data_total(&nothing),
                client.user_level(&nothing),
                client.user_subcount(&nothing),
                client.vip_info(&by_uid),
                client.listen_data_year_report(&nothing),
                client.user_record(&all_time),
                client.user_record(&this_week),
                client.user_medal(&by_uid),
                report_years(&http),
            );
            let body = |answer: Result<ncm_api_rs::ApiResponse, _>| answer.map(|answer| answer.body).unwrap_or(Value::Null);
            let (level, counts, vip) = (body(level), body(counts), body(vip));
            let medals = body(medals);
            let seconds = body(total)["data"]["totalDuration"].as_i64().unwrap_or(0);
            let read = AccountRead {
                profile: detail.ok().map(|detail| profile_of(id, &detail.body, seconds, &level, &counts, &vip)),
                years: listen_years(&body(years), &reports),
                top_all: top_songs(&body(all)["allData"]),
                top_week: top_songs(&body(week)["weekData"]),
                medal_count: medals["data"]["medalNum"].as_i64().unwrap_or(0),
                medals: medals_of(&medals),
            };
            let _ = jobs.send(Job::ProfileRead(Box::new(read)));
        });
    }

    fn load_album(&self, id: i64) {
        let (client, shared) = (enji_kit::client(), self.shared.clone());
        shared.update(|s| {
            s.album = Some(enji_protocol::enji::Album {
                id,
                name: String::new(),
                cover: MediaSource::new(""),
                detail: String::new(),
                artist_id: 0,
            });
            s.album_scroll_key = scroll_key("album", id);
            s.album_songs.clear();
            s.album_description.clear();
            s.album_artist.clear();
            s.album_meta.clear();
            s.album_loading = true;
        });
        tokio::spawn(async move {
            let found = client.album(&Query::new().param("id", &param(id))).await;
            let still_open = |s: &State| s.album.as_ref().is_some_and(|album| album.id == id);
            match found {
                Ok(r) => shared.update(|s| {
                    if !still_open(s) {
                        return;
                    }
                    let info = &r.body["album"];
                    s.album = Some(convert::album(info));
                    s.album_scroll_key = scroll_key("album", id);
                    s.album_artist = info["artist"]["name"].as_str().unwrap_or("").to_string();
                    s.album_meta = convert::album_meta(info);
                    s.album_description = info["description"].as_str().unwrap_or("").trim().to_string();
                    s.album_songs = convert::songs(&r.body["songs"], &Value::Null);
                    enji_kit::dress_all(&mut s.album_songs);
                    s.album_loading = false;
                }),
                Err(e) => {
                    shared.update(|s| s.album_loading = false);
                    shared.fail(format!("专辑加载失败：{e}"));
                }
            }
        });
    }

    fn load_artist(&self, id: i64) {
        let (client, shared) = (enji_kit::client(), self.shared.clone());
        shared.update(|s| {
            s.artist = Some(enji_protocol::enji::Artist {
                id,
                name: String::new(),
                picture: MediaSource::new(""),
                detail: String::new(),
            });
            s.artist_scroll_key = scroll_key("artist", id);
            s.artist_songs.clear();
            s.artist_albums.clear();
            s.artist_description.clear();
            s.artist_loading = true;
        });
        tokio::spawn(async move {
            let id_text = param(id);
            let (about, albums_query) = (Query::new().param("id", &id_text), Query::new().param("id", &id_text).param("limit", "60"));
            let (found, albums) = tokio::join!(client.artists(&about), client.artist_album(&albums_query));
            let still_open = |s: &State| s.artist.as_ref().is_some_and(|artist| artist.id == id);
            match found {
                Ok(r) => shared.update(|s| {
                    if !still_open(s) {
                        return;
                    }
                    let info = &r.body["artist"];
                    s.artist = Some(convert::artist(info));
                    s.artist_scroll_key = scroll_key("artist", id);
                    s.artist_description = info["briefDesc"].as_str().unwrap_or("").trim().to_string();
                    s.artist_songs = convert::songs(&r.body["hotSongs"], &Value::Null);
                    enji_kit::dress_all(&mut s.artist_songs);
                    if let Ok(r) = &albums {
                        s.artist_albums = list(&r.body["hotAlbums"], convert::album);
                    }
                    s.artist_loading = false;
                }),
                Err(e) => {
                    shared.update(|s| s.artist_loading = false);
                    shared.fail(format!("歌手加载失败：{e}"));
                }
            }
        });
    }

    fn load_user(&self, id: i64) {
        let (client, shared, self_uid) = (enji_kit::client(), self.shared.clone(), self.uid);
        shared.update(|s| {
            s.user = Some(User {
                id,
                nickname: String::new(),
                avatar: MediaSource::new(""),
                signature: String::new(),
            });
            s.user_scroll_key = scroll_key("user", id);
            s.user_level = 0;
            s.user_follows.clear();
            s.user_followeds.clear();
            s.user_listen_songs.clear();
            s.user_years.clear();
            s.user_created_playlists.clear();
            s.user_has_created_playlists = false;
            s.user_subscribed_playlists.clear();
            s.user_has_subscribed_playlists = false;
            s.user_top_songs.clear();
            s.user_has_top_songs = false;
            s.user_error.clear();
            s.user_loading = true;
        });
        tokio::spawn(async move {
            let uid = param(id);
            let by_uid = Query::new().param("uid", &uid);
            let playlist_query = Query::new().param("uid", &uid).param("limit", "100");
            let record_query = Query::new().param("uid", &uid).param("type", "0");
            let (detail, playlists, records) = tokio::join!(
                client.user_detail(&by_uid),
                client.user_playlist(&playlist_query),
                client.user_record(&record_query),
            );
            let still_open = |s: &State| s.user.as_ref().is_some_and(|user| user.id == id);

            let (created, subscribed) = match playlists {
                Ok(r) => {
                    let mut created = Vec::new();
                    let mut subscribed = Vec::new();
                    for one in r.body["playlist"].as_array().into_iter().flatten() {
                        let is_creator = one["creator"]["userId"].as_i64() == Some(id);
                        if cfg!(target_os = "watchos") && !is_creator { continue; }
                        let list = Playlist {
                            owned: is_creator && self_uid != 0 && self_uid == id,
                            liked: is_creator && one["specialType"].as_i64() == Some(5),
                            ..convert::playlist(one)
                        };
                        if is_creator {
                            created.push(list);
                        } else {
                            subscribed.push(list);
                        }
                    }
                    (created, subscribed)
                }
                Err(_) => (Vec::new(), Vec::new()),
            };

            let mut top = match records {
                Ok(r) if r.body["code"].as_i64() == Some(200) => top_songs(&r.body["allData"]),
                _ => Vec::new(),
            };
            for song in &mut top {
                enji_kit::copies::dress(song);
            }

            match detail {
                Ok(r) if r.body["profile"].is_object() => shared.update(|s| {
                    if !still_open(s) {
                        return;
                    }
                    let profile = &r.body["profile"];
                    let mut user = convert::user(profile);
                    if user.id <= 0 {
                        user.id = id;
                    }
                    let days = r.body["createDays"].as_i64().unwrap_or(0);
                    s.user = Some(user);
                    s.user_scroll_key = scroll_key("user", id);
                    s.user_level = r.body["level"].as_i64().unwrap_or(0);
                    s.user_follows = grouped(profile["follows"].as_i64().unwrap_or(0));
                    s.user_followeds = grouped(profile["followeds"].as_i64().unwrap_or(0));
                    s.user_listen_songs = grouped(r.body["listenSongs"].as_i64().unwrap_or(0));
                    s.user_years = if days > 0 {
                        format!("{:.1}", days as f64 / 365.25)
                    } else {
                        String::new()
                    };
                    s.user_has_created_playlists = !created.is_empty();
                    s.user_created_playlists = created;
                    s.user_has_subscribed_playlists = !subscribed.is_empty();
                    s.user_subscribed_playlists = subscribed;
                    s.user_has_top_songs = !top.is_empty();
                    s.user_top_songs = top;
                    s.user_error.clear();
                    s.user_loading = false;
                }),
                Ok(_) => {
                    let mut open = false;
                    shared.update(|s| {
                        if !still_open(s) {
                            return;
                        }
                        open = true;
                        s.user_loading = false;
                        s.user_error = "未能读取该用户信息".to_string();
                    });
                    if open {
                        shared.fail("未能读取该用户信息");
                    }
                }
                Err(e) => {
                    let message = format!("用户加载失败：{e}");
                    let mut open = false;
                    shared.update(|s| {
                        if !still_open(s) {
                            return;
                        }
                        open = true;
                        s.user_loading = false;
                        s.user_error = message.clone();
                    });
                    if open {
                        shared.fail(message);
                    }
                }
            }
        });
    }

    // MARK: Playlists of the account

    /// Add the song being chosen for to the playlist `id`.
    fn add_to_playlist(&mut self, id: i64) {
        let Some(song) = self.shared.read(|s| s.adding.clone()) else { return };
        self.mark_playlist_dirty(id);
        let name = self.shared.read(|s| s.mine.iter().find(|list| list.id == id).map(|list| list.name.clone()).unwrap_or_default());
        self.shared.update(|s| s.adding = None);
        let (client, shared, jobs) = (enji_kit::client(), self.shared.clone(), self.jobs.clone());
        tokio::spawn(async move {
            let query = Query::new().param("op", "add").param("pid", &param(id)).param("tracks", &param(song.id));
            match client.playlist_tracks(&query).await {
                Ok(r) if r.body["code"].as_i64().or(r.body["body"]["code"].as_i64()) == Some(200) => {
                    shared.tell(format!("已加入歌单「{name}」"));
                    let _ = jobs.send(Job::Refresh);
                }
                Ok(r) => shared.fail(refusal(&r.body, "没能加入歌单")),
                Err(e) => shared.fail(format!("没能加入歌单：{e}")),
            }
        });
    }

    /// Take the song at `index` out of the open playlist, the account's own.
    fn remove_from_playlist(&mut self, index: usize) {
        let found = self.shared.read(|s| {
            let list = s.opened.as_ref().filter(|_| s.opened_owned)?;
            Some((list.id, s.opened_songs.get(index)?.clone()))
        });
        let Some((id, song)) = found else { return };
        self.mark_playlist_dirty(id);
        let (client, shared, kept, uid) = (enji_kit::client(), self.shared.clone(), self.kept.clone(), self.uid);
        tokio::spawn(async move {
            let query = Query::new().param("op", "del").param("pid", &param(id)).param("tracks", &param(song.id));
            match client.playlist_tracks(&query).await {
                Ok(r) if r.body["code"].as_i64().or(r.body["body"]["code"].as_i64()) == Some(200) => {
                    if let Some(entry) = kept.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&(uid, id)) {
                        entry.songs.retain(|one| one.id != song.id);
                        entry.changed = 0;
                    }
                    shared.update(|s| {
                        if s.opened.as_ref().is_some_and(|list| list.id == id) {
                            let kept = s.opened_songs.iter().filter(|one| one.id != song.id).cloned();
                            s.opened_songs = renumbered(kept.collect::<Vec<_>>());
                            s.opened_loaded = s.opened_songs.len() as i64;
                            if !s.opened_more {
                                s.opened_total = s.opened_songs.len() as i64;
                            }
                            s.opened_has_current = s.current_id != 0
                                && s.opened_songs.iter().any(|one| one.id == s.current_id);
                        }
                    });
                }
                Ok(r) => shared.fail(refusal(&r.body, "没能从歌单中删除")),
                Err(e) => shared.fail(format!("没能从歌单中删除：{e}")),
            }
        });
    }

    fn create_playlist(&self, name: String) {
        self.shared.update(|s| s.naming = false);
        if self.uid == 0 {
            return self.shared.fail("登录后才能新建歌单");
        }
        let (client, shared, jobs) = (enji_kit::client(), self.shared.clone(), self.jobs.clone());
        tokio::spawn(async move {
            match client.playlist_create(&Query::new().param("name", &name)).await {
                Ok(r) if r.body["code"].as_i64() == Some(200) => {
                    shared.tell(format!("已新建歌单「{name}」"));
                    let _ = jobs.send(Job::Refresh);
                }
                Ok(r) => shared.fail(refusal(&r.body, "没能新建歌单")),
                Err(e) => shared.fail(format!("没能新建歌单：{e}")),
            }
        });
    }

    /// Delete the playlist that was asked about.
    fn delete_playlist(&mut self) {
        let Some(list) = self.shared.read(|s| s.deleting.clone()) else { return };
        self.shared.update(|s| s.deleting = None);
        if self.shared.read(|s| s.opened.as_ref().is_some_and(|one| one.id == list.id)) {
            self.cancel_open();
            self.open_incomplete = None;
        }
        let (client, shared, kept, uid) = (enji_kit::client(), self.shared.clone(), self.kept.clone(), self.uid);
        tokio::spawn(async move {
            match client.playlist_delete(&Query::new().param("id", &param(list.id))).await {
                Ok(r) if r.body["code"].as_i64() == Some(200) => {
                    kept.lock().unwrap_or_else(|e| e.into_inner()).remove(&(uid, list.id));
                    let list_id = list.id;
                    tokio::task::spawn_blocking(move || playlist::remove_cache(uid, list_id));
                    shared.update(|s| {
                        s.mine.retain(|one| one.id != list.id);
                        sort_playlists(s);
                        if s.opened.as_ref().is_some_and(|one| one.id == list.id) {
                            s.opened = None;
                            s.opened_scroll_key.clear();
                            s.opened_loading = false;
                            s.opened_more = false;
                            s.opened_loaded = 0;
                            s.opened_total = 0;
                            s.opened_has_current = false;
                            s.opened_locating = false;
                        }
                    });
                    shared.tell(format!("已删除歌单「{}」", list.name));
                }
                Ok(r) => shared.fail(refusal(&r.body, "没能删除歌单")),
                Err(e) => shared.fail(format!("没能删除歌单：{e}")),
            }
        });
    }

    // MARK: Lists

    /// The account's playlists again.
    fn refresh(&self) {
        let (shared, jobs, uid) = (self.shared.clone(), self.jobs.clone(), self.uid);
        if uid <= 0 || !shared.read(|s| s.netease) {
            return;
        }
        tokio::spawn(async move {
            let found = enji_kit::client()
                .user_playlist(&Query::new().param("uid", &param(uid)).param("limit", "100"))
                .await;
            match found {
                Ok(r) => {
                    shared.update(|s| {
                        s.mine = r.body["playlist"]
                            .as_array()
                            .map(|all| {
                                all.iter()
                                    .filter_map(|one| library_playlist(one, uid, cfg!(target_os = "watchos")))
                                    .collect()
                            })
                            .unwrap_or_default();
                        sort_playlists(s);
                    });
                    let _ = jobs.send(Job::PlaylistsRefreshed);
                }
                Err(_) => shared.fail("连不上网易云音乐，检查一下网络"),
            }
        });
    }

    fn cancel_open(&mut self) {
        self.open_generation = self.open_generation.wrapping_add(1);
        if let Some(task) = self.open_task.take() {
            task.abort();
        }
        self.opened_track_ids.clear();
        self.pending_playlist_locate = None;
    }

    fn clear_opened_locate_state(&mut self) {
        self.opened_track_ids.clear();
        self.pending_playlist_locate = None;
        self.last_playlist_locate = None;
    }

    fn sync_opened_current(&mut self) {
        let track_ids = &self.opened_track_ids;
        let (opened_id, current_id) = self.shared.read(|s| (s.opened.as_ref().map(|p| p.id), s.current_id));
        if self.pending_playlist_locate.is_some_and(|(pid, sid)| opened_id != Some(pid) || current_id != sid) {
            self.pending_playlist_locate = None;
        }
        if self.last_playlist_locate.is_some_and(|(pid, sid, _)| opened_id != Some(pid) || current_id != sid) {
            self.last_playlist_locate = None;
        }
        let locating = self.pending_playlist_locate.is_some();
        self.shared.update(|s| {
            s.opened_has_current = opened_has_current_in(s, track_ids);
            s.opened_locating = locating;
        });
    }

    fn locate_current_in_playlist(&mut self, advance: bool) {
        let track_ids = &self.opened_track_ids;
        let snapshot = self.shared.read(|s| {
            let pid = s.opened.as_ref().map(|p| p.id)?;
            if s.current_id == 0 {
                return None;
            }
            let matches = playlist_match_indices(&s.opened_songs, s.current_id);
            let loading_or_more = s.opened_loading || s.opened_more;
            let needs_final_sort = playlist_needs_final_sort(s);
            let in_outline = loading_or_more && track_ids.contains(&s.current_id);
            Some((pid, s.current_id, matches, needs_final_sort, in_outline))
        });
        let Some((pid, song_id, matches, needs_final_sort, in_outline)) = snapshot else {
            self.pending_playlist_locate = None;
            self.shared.update(|s| s.opened_locating = false);
            return;
        };
        if !needs_final_sort && !matches.is_empty() {
            let prev = if advance {
                self.last_playlist_locate
                    .filter(|&(last_pid, last_sid, _)| last_pid == pid && last_sid == song_id)
                    .map(|(_, _, idx)| idx)
            } else {
                None
            };
            let target = next_match_index(&matches, prev);
            self.last_playlist_locate = Some((pid, song_id, target));
            self.pending_playlist_locate = None;
            self.shared.update(|s| {
                s.opened_locate_index = target;
                s.opened_locate_tick = s.opened_locate_tick.wrapping_add(1);
                s.opened_locating = false;
            });
            return;
        }
        if in_outline {
            self.pending_playlist_locate = Some((pid, song_id));
            self.shared.update(|s| s.opened_locating = true);
        } else {
            self.pending_playlist_locate = None;
            self.shared.update(|s| s.opened_locating = false);
        }
    }

    fn fulfill_pending_playlist_locate(&mut self) {
        let Some((pid, song_id)) = self.pending_playlist_locate else {
            return;
        };
        let still_matches = self.shared.read(|s| {
            s.opened.as_ref().is_some_and(|p| p.id == pid) && s.current_id == song_id
        });
        if !still_matches {
            self.pending_playlist_locate = None;
            self.shared.update(|s| s.opened_locating = false);
            return;
        }
        self.locate_current_in_playlist(false);
    }

    fn cancel_open_for_leave(&mut self) {
        if self.open_task.is_some() {
            self.cancel_open();
            self.open_incomplete = self.shared.read(|s| s.opened.as_ref().map(|p| p.id));
            let track_ids = &self.opened_track_ids;
            self.shared.update(|s| {
                s.opened_loading = false;
                s.opened_more = false;
                s.opened_locating = false;
                s.opened_has_current = opened_has_current_in(s, track_ids);
            });
        }
    }

    /// Mark cached playlist `id` as stale so the next open runs an incremental
    /// `trackIds` diff instead of discarding all cached tracks.
    fn mark_playlist_dirty(&mut self, id: i64) {
        if let Some(entry) = self.kept.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&(self.uid, id)) {
            entry.changed = 0;
        }
        self.dirty_playlists.insert((self.uid, id));
    }

    #[cfg(target_os = "watchos")]
    fn open_cached(&mut self, generation: u64) {
        self.shared.update(|s| {
            s.opened = Some(Playlist {
                id: CACHED_LIST, name: "已缓存".into(), cover: MediaSource::new(""),
                detail: String::new(), owned: false, liked: false,
            });
            s.opened_scroll_key = scroll_key("playlist", CACHED_LIST);
            s.opened_songs.clear();
            s.opened_owned = false;
            s.opened_owner_id = 0;
            s.opened_description.clear();
            s.opened_meta.clear();
            s.opened_loading = true;
            s.opened_more = false;
            s.opened_loaded = 0;
            s.opened_total = 0;
            s.opened_has_current = false;
            s.opened_locating = false;
        });
        let jobs = self.jobs.clone();
        self.open_task = Some(tokio::spawn(async move {
            let songs = tokio::task::spawn_blocking(audio_cache::library::songs).await.unwrap_or_default();
            let _ = jobs.send(Job::CachedSongs { generation, songs });
        }));
    }

    /// Open the playlist `id`, restoring memory/disk cache immediately when
    /// available, otherwise showing metadata + the first screen first and
    /// streaming the remaining tracks concurrently in the background.
    fn open(&mut self, id: i64, known: Option<Playlist>) {
        self.cancel_open();
        self.last_playlist_locate = None;
        let generation = self.open_generation;
        self.open_incomplete = Some(id);
        if id == CACHED_LIST {
            #[cfg(target_os = "watchos")]
            self.open_cached(generation);
            return;
        }
        let client = enji_kit::client();
        let (jobs, uid) = (self.jobs.clone(), self.uid);
        let before_mem = self.kept.lock().unwrap_or_else(|e| e.into_inner()).get(&(uid, id)).cloned();
        let is_dirty = self.dirty_playlists.remove(&(uid, id));
        let (start_order, start_reversed) = self.shared.read(|s| (s.order.clone(), s.order_reversed));

        self.shared.update(|s| {
            let known = known.or_else(|| s.mine.iter().find(|p| p.id == id).cloned());
            s.opened = Some(known.unwrap_or(Playlist {
                id,
                name: String::new(),
                cover: MediaSource::new(""),
                detail: String::new(),
                owned: false,
                liked: false,
            }));
            s.opened_scroll_key = scroll_key("playlist", id);
            s.opened_owned = false;
            s.opened_songs.clear();
            s.opened_description.clear();
            s.opened_owner_id = 0;
            s.opened_owner.clear();
            s.opened_owner_avatar = MediaSource::new("");
            s.opened_meta.clear();
            s.opened_loading = true;
            s.opened_more = false;
            s.opened_loaded = 0;
            s.opened_total = 0;
            s.opened_has_current = false;
            s.opened_locating = false;
            if let Some(before) = &before_mem {
                show_opened(s, id, &before.info, before.songs.clone(), uid);
                s.opened_has_current = opened_has_current_in(s, &HashSet::new());
            }
        });
        if before_mem.is_some() {
            let _ = jobs.send(Job::Opened(id));
        }

        self.open_task = Some(tokio::spawn(async move {
            let (before, had_cached) = match before_mem {
                Some(entry) => (Some(entry), true),
                None => match tokio::task::spawn_blocking(move || playlist::load_cache(uid, id)).await.ok().flatten() {
                    Some(disk) => {
                        let _ = jobs.send(Job::PlaylistCached { id, generation, entry: Box::new(disk.clone()) });
                        (Some(disk), true)
                    }
                    None => (None, false),
                },
            };

            let info = match playlist::fetch_outline(&client, id).await {
                Ok(info) => info,
                Err(message) => {
                    if had_cached {
                        let _ = jobs.send(Job::PlaylistLoadEnded { id, generation });
                    } else {
                        let _ = jobs.send(Job::PlaylistFailed { id, generation, message });
                    }
                    return;
                }
            };

            let changed = info["trackUpdateTime"].as_i64().unwrap_or(0);
            let tracks = playlist::parse_track_ids(&info);
            let track_ids: HashSet<i64> = tracks.iter().map(|entry| entry.id).collect();
            let slim = playlist::slim_info(&info);
            let _ = jobs.send(Job::PlaylistOutline { id, generation, info: slim.clone(), total: tracks.len(), track_ids });

            // Cache hit with matching `trackUpdateTime`: zero extra song_detail requests.
            if let Some(cached) = &before
                && !is_dirty
                && changed != 0
                && cached.changed == changed
                && cached.songs.len() == tracks.len()
            {
                let _ = jobs.send(Job::PlaylistUnchanged { id, generation, info: slim, changed });
                return;
            }

            // Cache hit with track updates: reuse cached songs and fetch only the diff.
            if let Some(cached) = &before
                && !cached.songs.is_empty()
                && !tracks.is_empty()
            {
                let mut pool: HashMap<i64, Song> = cached.songs.iter().map(|song| (song.id, song.clone())).collect();
                let missing: Vec<playlist::TrackEntry> = tracks.iter().copied().filter(|entry| !pool.contains_key(&entry.id)).collect();
                let (fetched, all_ok) = playlist::fetch_missing_map(&client, &missing).await;
                pool.extend(fetched);
                let canonical = playlist::assemble_diff(&tracks, &pool);
                let _ = jobs.send(Job::PlaylistBatch(Box::new(PlaylistBatch {
                    id,
                    generation,
                    info: slim,
                    songs: canonical.clone(),
                    total: tracks.len(),
                    replace_all: true,
                    first_screen: false,
                    finished: true,
                    presorted: false,
                    start_order,
                    start_reversed,
                    canonical: all_ok.then_some(canonical),
                    changed,
                })));
                return;
            }

            if tracks.is_empty() {
                let _ = jobs.send(Job::PlaylistBatch(Box::new(PlaylistBatch {
                    id,
                    generation,
                    info: slim,
                    songs: Vec::new(),
                    total: 0,
                    replace_all: true,
                    first_screen: !had_cached,
                    finished: true,
                    presorted: true,
                    start_order,
                    start_reversed,
                    canonical: Some(Vec::new()),
                    changed,
                })));
                return;
            }

            // Cold load: pre-sort when possible, fetch the first screen immediately,
            // then stream the rest through a sliding-window concurrent pool.
            let (planned, presorted) = playlist::plan_tracks(&tracks, &start_order, start_reversed);
            let total = planned.len();
            let first_len = total.min(playlist::FIRST_SCREEN);
            let first_slice = &planned[..first_len];
            let rest_slice = &planned[first_len..];

            let first_songs = match playlist::fetch_batch(&client, first_slice).await {
                Ok(songs) => songs,
                Err(message) => {
                    if had_cached {
                        let _ = jobs.send(Job::PlaylistLoadEnded { id, generation });
                    } else {
                        let _ = jobs.send(Job::PlaylistFailed { id, generation, message });
                    }
                    return;
                }
            };

            if rest_slice.is_empty() {
                let mut canonical = first_songs.clone();
                canonical.sort_by_key(|song| song.place);
                let canonical = renumbered(canonical);
                let _ = jobs.send(Job::PlaylistBatch(Box::new(PlaylistBatch {
                    id,
                    generation,
                    info: slim,
                    songs: first_songs,
                    total,
                    replace_all: true,
                    first_screen: !had_cached,
                    finished: true,
                    presorted,
                    start_order,
                    start_reversed,
                    canonical: Some(canonical),
                    changed,
                })));
                return;
            }

            let mut all_loaded = first_songs.clone();
            let _ = jobs.send(Job::PlaylistBatch(Box::new(PlaylistBatch {
                id,
                generation,
                info: slim.clone(),
                songs: first_songs,
                total,
                replace_all: true,
                first_screen: !had_cached,
                finished: false,
                presorted,
                start_order: start_order.clone(),
                start_reversed,
                canonical: None,
                changed,
            })));

            let chunks: Vec<Vec<playlist::TrackEntry>> = rest_slice.chunks(playlist::PAGE).map(|chunk| chunk.to_vec()).collect();
            let num_chunks = chunks.len();
            let mut slots: Vec<Option<Vec<Song>>> = vec![None; num_chunks];
            let mut next_spawn = 0usize;
            let mut next_commit = 0usize;
            let mut pending_emit: Vec<Song> = Vec::new();
            let mut any_failed = false;
            let mut set: tokio::task::JoinSet<(usize, Option<Vec<Song>>)> = tokio::task::JoinSet::new();

            while next_spawn < num_chunks && set.len() < playlist::CONCURRENCY {
                let idx = next_spawn;
                let chunk = chunks[idx].clone();
                let client = client.clone();
                next_spawn += 1;
                set.spawn(async move { (idx, playlist::fetch_batch(&client, &chunk).await.ok()) });
            }

            while let Some(joined) = set.join_next().await {
                match joined {
                    Ok((idx, Some(batch))) => slots[idx] = Some(batch),
                    Ok((idx, None)) => {
                        any_failed = true;
                        slots[idx] = Some(Vec::new());
                    }
                    Err(_) => {
                        any_failed = true;
                    }
                }
                if next_spawn < num_chunks {
                    let idx = next_spawn;
                    let chunk = chunks[idx].clone();
                    let client = client.clone();
                    next_spawn += 1;
                    set.spawn(async move { (idx, playlist::fetch_batch(&client, &chunk).await.ok()) });
                }
                while next_commit < num_chunks && slots[next_commit].is_some() {
                    let mut ready = slots[next_commit].take().unwrap_or_default();
                    all_loaded.extend(ready.iter().cloned());
                    pending_emit.append(&mut ready);
                    next_commit += 1;
                }
                if next_commit < num_chunks && pending_emit.len() >= playlist::PAGE {
                    let _ = jobs.send(Job::PlaylistBatch(Box::new(PlaylistBatch {
                        id,
                        generation,
                        info: slim.clone(),
                        songs: std::mem::take(&mut pending_emit),
                        total,
                        replace_all: false,
                        first_screen: false,
                        finished: false,
                        presorted,
                        start_order: start_order.clone(),
                        start_reversed,
                        canonical: None,
                        changed,
                    })));
                }
            }

            while next_commit < num_chunks {
                if let Some(mut ready) = slots[next_commit].take() {
                    all_loaded.extend(ready.iter().cloned());
                    pending_emit.append(&mut ready);
                }
                next_commit += 1;
            }

            let canonical = (!any_failed).then(|| {
                all_loaded.sort_by_key(|song| song.place);
                renumbered(all_loaded)
            });
            let _ = jobs.send(Job::PlaylistBatch(Box::new(PlaylistBatch {
                id,
                generation,
                info: slim,
                songs: pending_emit,
                total,
                replace_all: false,
                first_screen: false,
                finished: true,
                presorted,
                start_order,
                start_reversed,
                canonical,
                changed,
            })));
        }));
    }

    fn handle_playlist_batch(&mut self, batch: PlaylistBatch) {
        if batch.generation != self.open_generation {
            return;
        }
        if batch.finished {
            self.open_task = None;
            self.open_incomplete = None;
            self.opened_track_ids.clear();
            if let Some(canonical) = batch.canonical {
                let entry = playlist::CachedPlaylist {
                    changed: batch.changed,
                    info: batch.info.clone(),
                    songs: canonical,
                };
                self.kept.lock().unwrap_or_else(|e| e.into_inner()).insert((self.uid, batch.id), entry.clone());
                self.dirty_playlists.remove(&(self.uid, batch.id));
                let (uid, id) = (self.uid, batch.id);
                tokio::task::spawn_blocking(move || playlist::save_cache(uid, id, &entry));
            }
        }
        let still_open = self.shared.read(|s| s.opened.as_ref().is_some_and(|p| p.id == batch.id));
        if !still_open {
            return;
        }
        let added_for_queue = (!batch.first_screen && self.queue_list == batch.id).then(|| batch.songs.clone());
        let uid = self.uid;
        self.shared.update(|s| {
            show_opened_meta(s, batch.id, &batch.info, uid);
            let same_order = s.order == batch.start_order && s.order_reversed == batch.start_reversed;
            if batch.replace_all {
                let mut songs = batch.songs;
                if batch.finished {
                    if !(batch.presorted && same_order) {
                        arrange(&mut songs, &s.order, s.order_reversed);
                    } else {
                        number_songs(&mut songs, 0);
                    }
                } else if !same_order && matches!(s.order, SongOrder::Default | SongOrder::Added | SongOrder::Plays) {
                    arrange(&mut songs, &s.order, s.order_reversed);
                } else {
                    number_songs(&mut songs, 0);
                }
                s.opened_songs = songs;
            } else {
                let start = s.opened_songs.len();
                s.opened_songs.extend(batch.songs);
                if batch.finished && !(batch.presorted && same_order) {
                    let order = s.order.clone();
                    let reversed = s.order_reversed;
                    arrange(&mut s.opened_songs, &order, reversed);
                } else {
                    number_songs(&mut s.opened_songs[start..], start);
                }
            }
            s.opened_loading = false;
            s.opened_loaded = s.opened_songs.len() as i64;
            s.opened_total = if batch.finished {
                s.opened_songs.len() as i64
            } else {
                batch.total.max(s.opened_songs.len()) as i64
            };
            s.opened_more = !batch.finished;
            s.opened_has_current = opened_has_current_in(s, &self.opened_track_ids);
        });
        self.fulfill_pending_playlist_locate();
        if batch.first_screen {
            let _ = self.jobs.send(Job::Opened(batch.id));
        }
        if let Some(more) = added_for_queue {
            self.sync_playlist_queue(batch.id, more, batch.finished);
        }
    }

    /// Append newly streamed songs from the open playlist to the active queue
    /// when playback was started from that playlist before all batches finished.
    fn sync_playlist_queue(&mut self, id: i64, songs: Vec<Song>, finished: bool) {
        if self.in_fm() || self.room.is_some() {
            return;
        }
        if self.in_heart_mode() {
            if let Some((saved_queue, saved_list)) = &mut self.before_heart
                && *saved_list == id
            {
                let existing: std::collections::HashSet<i64> = saved_queue.iter().map(|s| s.id).collect();
                saved_queue.extend(songs.into_iter().filter(|s| !existing.contains(&s.id)));
            }
            return;
        }
        if self.queue_list != id || self.queue.is_empty() {
            return;
        }
        let existing: std::collections::HashSet<i64> = self.queue.iter().map(|s| s.id).collect();
        let old_len = self.queue.len();
        self.queue.extend(songs.into_iter().filter(|s| !existing.contains(&s.id)));
        let new_len = self.queue.len();
        if new_len > old_len {
            if self.shuffling() {
                self.shuffle.extend_after(old_len, new_len, self.at, self.play_next_count);
            }
            self.publish_queue();
        }
        if finished {
            self.resume.update(&self.queue, self.at, self.position, self.play_next_count);
        }
    }

    // MARK: Account

    /// A new QR code to sign in with, scanned in the NetEase app, and the
    /// wait for it to be.
    fn show_code(&mut self) {
        if let Some(task) = self.signing_in.take() {
            task.abort();
        }
        let client = enji_kit::client();
        let shared = self.shared.clone();
        let jobs = self.jobs.clone();
        shared.update(|s| {
            s.login = Login::Loading;
            s.code_saved = false;
            s.save_error.clear();
            s.scanner.clear();
            s.scanner_avatar = MediaSource::new("");
        });
        self.signing_in = Some(tokio::spawn(async move {
            let key = match client.login_qr_key(&Query::new()).await {
                Ok(r) => r.body["unikey"].as_str().or(r.body["data"]["unikey"].as_str()).map(str::to_string),
                Err(_) => None,
            };
            let url = match &key {
                Some(key) => match client.login_qr_create(&Query::new().param("key", key)).await {
                    Ok(r) => r.body["data"]["qrurl"].as_str().map(str::to_string),
                    Err(_) => None,
                },
                None => None,
            };
            let serial = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            let (Some(key), Some(picture)) = (key, url.and_then(|url| store::qr_png(&url, serial).ok())) else {
                shared.update(|s| s.login = Login::Out);
                return shared.fail("拿不到登录二维码，检查一下网络");
            };
            shared.update(|s| {
                s.qr = MediaSource::file(&picture);
                s.login = Login::Waiting;
            });
            // NetEase lets a code live about two minutes.
            for _ in 0..90 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Ok(r) = client.login_qr_check(&Query::new().param("key", &key)).await else {
                    continue;
                };
                match r.body["code"].as_i64().unwrap_or(r.status) {
                    802 => shared.update(|s| {
                        s.login = Login::Scanned;
                        s.scanner = r.body["nickname"].as_str().unwrap_or("").to_string();
                        s.scanner_avatar = convert::cover(r.body["avatarUrl"].as_str().unwrap_or(""), 160);
                    }),
                    803 => {
                        let cookie = cookie_of(&r.cookie);
                        if cookie.contains("MUSIC_U=") {
                            let _ = jobs.send(Job::SignedIn(cookie));
                        } else {
                            shared.update(|s| s.login = Login::Expired);
                            shared.fail("没拿到登录凭据，刷新二维码再试一次");
                        }
                        return;
                    }
                    800 => return shared.update(|s| s.login = Login::Expired),
                    _ => {}
                }
            }
            shared.update(|s| s.login = Login::Expired);
        }));
    }

    /// Save the sign-in code to the phone's photos, for the NetEase app on
    /// it to scan from the album.
    fn save_code(&self) {
        let Some(code) = store::qr_file() else { return };
        let shared = self.shared.clone();
        // Said in the sheet: a notice would show under it.
        tokio::task::spawn_blocking(move || {
            let saved = bern::platform::save_image(&code);
            shared.update(|s| match saved {
                Ok(()) => {
                    s.code_saved = true;
                    s.save_error.clear();
                }
                Err(e) if e.code == "refused" => s.save_error = "没有相册权限：在系统设置里允许 Enji 添加照片".into(),
                Err(e) => s.save_error = format!("没能存到相册：{}", e.message),
            });
        });
    }

    /// The signed-in account; `welcome` it when it has just signed in.
    fn fetch_account(&self, welcome: bool) {
        let client = enji_kit::client();
        let shared = self.shared.clone();
        let jobs = self.jobs.clone();
        tokio::spawn(async move {
            let status = client.login_status(&Query::new()).await;
            // NetEase sends the profile at the top; the Node server's copy of this
            // call wraps it in `data`.
            let profile = status
                .as_ref()
                .map(|r| match &r.body["profile"] {
                    Value::Null => r.body["data"]["profile"].clone(),
                    profile => profile.clone(),
                })
                .unwrap_or(Value::Null);
            let uid = profile["userId"].as_i64().unwrap_or(0);
            if uid == 0 {
                if cfg!(target_os = "watchos") && status.is_err() && shared.read(|s| s.login == Login::In) {
                    return;
                }
                shared.update(|s| s.login = Login::Out);
                if status.is_ok() {
                    store::forget_cookie();
                    enji_kit::set_cookie(None);
                    shared.fail("登录已过期，重新登录");
                    let _ = jobs.send(Job::AccountExpired);
                }
                return;
            }
            shared.update(|s| {
                s.login = Login::In;
                s.nickname = profile["nickname"].as_str().unwrap_or("").to_string();
                s.avatar = convert::cover(profile["avatarUrl"].as_str().unwrap_or(""), 160);
            });
            if welcome {
                let name = shared.read(|s| s.nickname.clone());
                shared.tell(format!("欢迎回来，{name}"));
            }
            let _ = jobs.send(Job::Account(uid));
        });
    }

    // MARK: Playback

    /// The song left last time, paused where it was, with its queue.
    fn open_left(&mut self) {
        let Some(left) = resume::load() else { return };
        self.shared.update(|s| s.fm = false);
        self.fm_waiting = false;
        if left.cache_only {
            self.queue_list = CACHED_LIST;
            self.resume.cache_only = true;
        }
        self.queue = left.songs;
        self.play_next_count = left.play_next_count;
        self.shuffle.clear();
        self.at = left.at.min(self.queue.len().saturating_sub(1));
        if self.shuffling() && self.queue.len() > 1 {
            self.shuffle.generate(self.queue.len(), self.at);
        }
        if self.in_heart_mode() && self.queue.iter().any(|song| song.id > 0) {
            self.heart_filled = true;
        }
        let Some(song) = self.queue.get(self.at).cloned().map(crate::covers::localized) else { return };
        self.paused = true;
        self.resume.restore(&self.queue, self.play_next_count);
        self.shared.update(|s| {
            s.current = Some(song.clone());
            s.current_id = song.id;
            downloads_changed(s);
            s.queue_at = self.at as i64;
            s.total = song.duration.clone();
        });
        self.sync_opened_current();
        self.show_left(left.position, false);
        self.publish_queue();
        if self.queue_list != CACHED_LIST { self.load_panel(); }
        #[cfg(not(target_os = "watchos"))]
        self.left_lyrics(&song);
    }

    /// The song left last time stands at `position`, for when it plays.
    fn show_left(&mut self, position: f64, save: bool) {
        self.left_at = Some(position);
        self.position = position;
        if save {
            self.resume.place(self.at, position);
        }
        let length = self.shared.read(|s| s.current.as_ref().map_or(0.0, |song| song.seconds));
        self.shared.live(|live| {
            live.progress = progress_at(position, length);
            live.elapsed = convert::clock(position);
        });
    }

    /// The lyrics of the song left last time, before it plays.
    fn left_lyrics(&self, song: &Song) {
        if !song.file.is_empty() {
            let token = self.token;
            let name = bern::files::name(&song.file).unwrap_or_default();
            let lines = local::lyrics(&song.file, &name, None);
            let _ = self.jobs.send(Job::LocalInfo { token, lines, cover: String::new() });
        } else if self.shared.read(|s| s.netease) {
            self.lyrics_of(song.id);
        }
    }

    fn start(&mut self, index: usize) {
        if index >= self.queue.len() {
            return;
        }
        let index = if self.following {
            self.play_next_count = 0;
            index
        } else {
            up_next::select(&mut self.queue, &mut self.shuffle.order, self.at, index, &mut self.play_next_count)
        };
        // Its covers from this device when they were fetched ahead.
        let song = crate::covers::localized(self.queue[index].clone());
        self.finish_listening();
        self.begin_listening(&song);
        self.room_song_ended = None;
        self.at = index;
        self.position = 0.0;
        self.paused = false;
        self.left_at = None;
        self.resume.cache_only = self.queue_list == CACHED_LIST;
        self.resume.update(&self.queue, index, 0.0, self.play_next_count);
        // More to come before the heart mode runs out.
        if self.queue_list != CACHED_LIST && song.id > 0 && index + 3 >= self.queue.len() && self.in_heart_mode() {
            self.ask_heart(song.id);
        }
        if index + 2 >= self.queue.len() && self.in_fm() {
            self.ask_fm();
        }
        self.reset_source();
        #[cfg(target_os = "watchos")]
        self.watch.new_track();
        self.source_recorded = false;
        self.lines.clear();
        self.comments_for = 0;
        self.comments_page = 0;
        self.details_for = 0;
        self.comments_generation += 1;
        self.details_generation += 1;
        let liked = self.liked.contains(&song.id);
        self.shared.update(|s| {
            // Only songs on NetEase have comments and details.
            if song.id < 0 {
                s.panel = Panel::Lyrics;
            }
            s.current = Some(song.clone());
            s.current_id = song.id;
            downloads_changed(s);
            s.current_liked = liked;
            s.queue_at = index as i64;
            s.comments.clear();
            s.comments_total = 0;
            s.comments_more = false;
            s.comments_loading = false;
            s.details = None;
            s.details_loading = false;
            s.preview = false;
            s.playing = false;
            s.buffering = true;
            s.total = song.duration.clone();
            s.lyrics.clear();
            s.lyrics_near.clear();
            s.has_lyrics = false;
            s.line = 0;
            s.browsing = false;
            s.format.clear();
            sung(s);
        });
        self.sync_opened_current();
        self.shared.live(|live| {
            live.progress = 0.0;
            live.elapsed = "0:00".into();
            live.lit = -1.0;
        });
        // Publish both the new play token and its current queue position together.
        self.publish_queue();
        self.tell_lyrics();
        self.show_now_playing(Some(0.0));
        self.desktop_lyrics();
        self.speaker_lyrics();
        self.greet_plugins();
        // The watch UI only needs text. Don't open another cellular request for artwork.
        if !cfg!(target_os = "watchos") || song.artwork.url.starts_with("file:") {
            self.fetch_now_artwork(&song);
        } else {
            self.now_artwork = None;
        }
        if self.queue_list != CACHED_LIST { self.load_panel(); }
        self.load_source(song);
    }

    fn reset_source(&mut self) {
        #[cfg(target_os = "watchos")]
        {
            self.watch.held_since = None;
            self.watch.recovery.cancel();
            self.watch.cancel_active();
        }
        self.seeking = None;
        self.output_pending = None;
        self.start_at = None;
        self.token += 1;
        self.normalization.reset_track();
        self.audio.stop();
        if let Some(stream) = self.stream.take() {
            stream.cancel();
        }
        if let Some(reader) = self.local_reader.take() {
            reader.stream.cancel();
        }
    }

    fn set_quality(&mut self, quality: Quality) {
        if self.shared.read(|s| !s.watch_auto_quality && s.quality == quality) {
            return;
        }
        self.shared.update(|s| {
            s.watch_auto_quality = false;
            s.quality = quality;
            save_settings(s);
        });
        #[cfg(target_os = "watchos")]
        self.watch.cancel_next();
        if !cfg!(target_os = "watchos") || self.left_at.is_some() || self.queue_list == CACHED_LIST {
            return;
        }
        let Some(song) = self.queue.get(self.at).filter(|song| {
            song.id > 0 && song.file.is_empty() && self.shared.read(|s| s.current_id == song.id)
        }).cloned() else { return };

        self.reload_at(song, self.start_at.unwrap_or(self.position));
    }

    fn reload_at(&mut self, song: Song, from: f64) {
        // Invalidate old completions without changing the queue or restarting
        // listening statistics, artwork requests, and playlist look-ahead.
        let previous = self.token;
        self.reset_source();
        if self.counted == previous { self.counted = self.token; }
        if let Some((token, _)) = &mut self.now_artwork && *token == previous {
            *token = self.token;
        }
        self.shared.update(|s| {
            s.format.clear();
            s.playing = false;
            s.buffering = !self.paused;
        });
        if self.paused {
            self.show_left(from, true);
            return;
        }
        self.start_at = Some(from);
        self.show_now_playing(Some(from));
        self.load_source(song);
    }

    fn load_source(&mut self, song: Song) {
        if !song.file.is_empty() {
            return self.start_local(song);
        }
        #[cfg(target_os = "watchos")]
        self.load_watch(song);
        #[cfg(not(target_os = "watchos"))]
        self.load_online(song, self.shared.read(|s| s.quality.clone()));
    }

    #[cfg(not(target_os = "watchos"))]
    fn load_online(&self, song: Song, quality: Quality) {
        let (client, http, jobs, token) = (enji_kit::client(), self.http.clone(), self.jobs.clone(), self.token);
        if !self.shared.read(|s| s.netease) {
            let _ = jobs.send(Job::Failed { token, message: "网易云音乐已在设置中关闭".into() });
            return;
        }
        let by_word = self.shared.read(|s| s.word_lyrics);
        tokio::spawn(async move {
            let lyric_query = Query::new().param("id", &param(song.id));
            let (track, lyric) = tokio::join!(resolve_track(&client, &song, &quality), client.lyric_new(&lyric_query));
            let lines = lyric.map(|r| lyrics::of_answer(&r.body, by_word)).unwrap_or_default();
            let download = async {
                let track = track?;
                let response = http.get(&track.url).send().await.and_then(|r| r.error_for_status())
                    .map_err(|e| format!("下载《{}》失败：{e}", song.name))?;
                Ok::<_, String>((track, response))
            }.await;
            let (track, mut response) = match download {
                Ok(found) => found,
                Err(message) => {
                    let _ = jobs.send(Job::Failed { token, message });
                    return;
                }
            };
            let whole = !track.preview && response.status() == crate::http::StatusCode::OK
                && !response.headers().contains_key(crate::http::header::CONTENT_RANGE);
            let level = if !whole && !track.preview {
                SourceLevel::partial()
            } else {
                let key = track.key.or_else(|| normalization::etag_key(song.id, &response));
                SourceLevel::new(key, None, track.preview)
            };
            let _ = jobs.send(Job::SourcePrepared { token, level });
            let stream = Stream::new(response.content_length());
            let _ = jobs.send(Job::Ready {
                token, stream: stream.clone(), preview: track.preview, lines, format: track.format, cached: None,
            });
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) if !stream.cancelled() => stream.push(&chunk),
                    Ok(Some(_)) => return,
                    Ok(None) => {
                        stream.finish();
                        if whole && stream.is_complete() && !stream.cancelled() {
                            let _ = jobs.send(Job::SourceComplete { token, stream });
                        }
                        break;
                    }
                    Err(_) => {
                        stream.fail();
                        let _ = jobs.send(Job::SourceIncomplete { token });
                        break;
                    }
                }
            }
        });
    }

    /// A song from a local folder: read from its file, with the lyrics that
    /// come with it, or else those of the same song on NetEase.
    fn start_local(&mut self, song: Song) {
        let (jobs, token) = (self.jobs.clone(), self.token);
        let file = match local::open_audio(&song.file) {
            Ok(file) => file,
            Err(e) => {
                let _ = jobs.send(Job::Failed { token, message: format!("打不开《{}》：{e}", song.name) });
                return;
            }
        };
        // Its name says what kind of file it is; a file no longer in the
        // library is asked for its name.
        let track = self.library.tracks.iter().find(|track| track.url == song.file);
        let name = track.map(|track| track.name.clone()).or_else(|| bern::files::name(&song.file)).unwrap_or_default();
        let lines = local::lyrics(&song.file, &name, track.and_then(|track| track.lyrics.as_deref()));
        let scanned = track.cloned();
        let inspect_loudness = self.shared.read(|s| s.loudness_enabled);
        let source_url = song.file.clone();
        {
            let (jobs, url, name) = (jobs.clone(), song.file.clone(), name.clone());
            tokio::task::spawn_blocking(move || {
                let _ = jobs.send(Job::Format { token, format: local::format(&url, &name) });
            });
        }
        // The full picture, which lists show small, is taken from the file.
        if song.cover.url.starts_with("file:") {
            let (jobs, url, name) = (jobs.clone(), song.file.clone(), name.clone());
            tokio::task::spawn_blocking(move || {
                if let Some(path) = local::artwork(&url, &name) {
                    let _ = jobs.send(Job::Artwork { token, path });
                }
            });
        }
        // Some providers hand over a stream without a length.
        let stream = Stream::new(Some(file.len()).filter(|&len| len > 0));
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        self.stream = Some(stream.clone());
        self.local_reader = Some(LocalReader {
            url: song.file.clone(),
            stream: stream.clone(),
            done: done.clone(),
        });
        let (online, netease) = self.shared.read(|s| (s.online_info, s.netease));
        if online && netease && song.id > 0 && lines.is_empty() {
            self.lyrics_of(song.id);
        } else if online && netease && song.id < 0 && (lines.is_empty() || song.cover.url.is_empty()) {
            self.look_up(song.clone(), lines.is_empty());
        }
        std::thread::spawn(move || {
            // Declared before `file` so `file` drops (closing the OS handle)
            // before `DoneGuard` notifies any waiter deleting this file.
            let _done = DoneGuard(done);
            let mut file = file;
            let (key, tag) = if inspect_loudness {
                match local::opened_loudness(scanned.as_ref(), &source_url, &name, &mut file) {
                    Ok(level) => level,
                    Err(e) => {
                        let _ = jobs.send(Job::Failed { token, message: format!("读完音频标签后无法回到《{name}》开头：{e}") });
                        return;
                    }
                }
            } else { (None, None) };
            let _ = jobs.send(Job::SourcePrepared { token, level: SourceLevel::new(key.clone(), tag, false) });
            let _ = jobs.send(Job::Ready { token, stream: stream.clone(), preview: false, lines, format: String::new(), cached: None });
            let mut chunk = vec![0u8; 256 * 1024];
            loop {
                match file.read(&mut chunk) {
                    Ok(0) if file.revision_matches(&source_url, key.as_deref()) => {
                        stream.finish();
                        let _ = jobs.send(Job::SourceComplete { token, stream });
                        break;
                    }
                    Ok(0) | Err(_) => {
                        stream.fail();
                        let _ = jobs.send(Job::SourceIncomplete { token });
                        break;
                    }
                    Ok(n) if !stream.cancelled() => stream.push(&chunk[..n]),
                    Ok(_) => break,
                }
            }
        });
    }

    /// The lyrics of the NetEase song `id`, for its local copy.
    fn lyrics_of(&self, id: i64) {
        let (client, jobs, token) = (enji_kit::client(), self.jobs.clone(), self.token);
        let by_word = self.shared.read(|s| s.word_lyrics);
        tokio::spawn(async move {
            if let Ok(r) = client.lyric_new(&Query::new().param("id", &param(id))).await {
                let lines = lyrics::of_answer(&r.body, by_word);
                let _ = jobs.send(Job::LocalInfo { token, lines, cover: String::new() });
            }
        });
    }

    /// The same song on NetEase, found by name and length, for the lyrics
    /// and cover a local file lacks.
    fn look_up(&self, song: Song, want_lyrics: bool) {
        let (client, jobs, token) = (enji_kit::client(), self.jobs.clone(), self.token);
        let by_word = self.shared.read(|s| s.word_lyrics);
        tokio::spawn(async move {
            let words = format!("{} {}", song.name, song.artists);
            let query = Query::new().param("keywords", words.trim()).param("type", "1").param("limit", "8");
            let Ok(r) = client.cloudsearch(&query).await else { return };
            let found = r.body["result"]["songs"].as_array().cloned().unwrap_or_default();
            let near = |one: &&Value| {
                let seconds = one["dt"].as_f64().unwrap_or(0.0) / 1000.0;
                song.seconds <= 0.0 || (seconds - song.seconds).abs() < 3.0
            };
            let same_name = |one: &&Value| one["name"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(&song.name));
            let Some(best) = found.iter().find(|one| near(one) && same_name(one)).or_else(|| found.iter().find(near)) else {
                return;
            };
            let cover = if song.cover.url.is_empty() {
                best["al"]["picUrl"].as_str().unwrap_or("").to_string()
            } else {
                String::new()
            };
            let mut lines = Vec::new();
            if want_lyrics {
                if let Some(id) = best["id"].as_i64() {
                    if let Ok(r) = client.lyric_new(&Query::new().param("id", &param(id))).await {
                        lines = lyrics::of_answer(&r.body, by_word);
                    }
                }
            }
            let _ = jobs.send(Job::LocalInfo { token, lines, cover });
        });
    }

    /// The song after the playing one, or before it, as the play mode has
    /// it; a song put to play next comes first, and a song that ended
    /// (`by_itself`) under repeat one plays again. Shuffling is Misuzu
    /// Music's: along the shuffled order, shuffled anew once through.
    fn advance(&mut self, forward: bool, by_itself: bool) {
        let count = self.queue.len();
        if count == 0 {
            return;
        }
        let roaming = self.in_fm();
        if roaming && forward && self.at + 1 >= count {
            self.fm_waiting = true;
            return self.ask_fm();
        }
        // Roaming goes from song to song, whatever the mode was.
        let mode = if roaming { PlayMode::RepeatAll } else { self.shared.read(|s| s.mode.clone()) };
        if forward && self.play_next_count > 0 {
            let index = self.at + 1;
            if mode == PlayMode::Shuffle && count > 1 {
                self.shuffle.position = self.shuffle.place_next(count, self.at, index);
            }
            return self.start(index);
        }
        if by_itself && mode == PlayMode::RepeatOne {
            return self.start(self.at);
        }
        let next = match (mode, forward) {
            (PlayMode::Shuffle, true) => self.shuffle.next(count, self.at),
            (PlayMode::Shuffle, false) => self.shuffle.previous(count, self.at),
            (_, true) => (self.at + 1) % count,
            (_, false) => up_next::previous(count, self.at, self.play_next_count),
        };
        self.start(next);
    }

    // MARK: Word by word

    /// How much of line `line` is lit at `at`, as the state tells it.
    /// Zero while the line `line` lights up word by word, else below zero.
    fn lit_of(&self, line: i64) -> f64 {
        let on = self.shared.read(|s| s.word_lyrics);
        let timed = self.lines.get(line as usize).is_some_and(|line| !line.words.is_empty());
        if on && timed { 0.0 } else { -1.0 }
    }

    /// What shows the words moves them by itself along their route, on a
    /// clock of its own: this only tells it when the song's place leaves
    /// that clock, as when it stops, starts or jumps.
    fn word_tick(&mut self) {
        let (line, desktop) = self.shared.read(|s| (s.line, s.desktop_lyrics));
        let (position, playing) = (self.audio.position(), self.audio.playing());
        let now = unix_seconds();
        let lit = self.lit_of(line);
        let (was, clock, since) = enji_kit::live::read(|live| (live.lit, live.clock, live.since));
        let shows = if since > 0.0 { clock + now - since } else { clock };
        let left = playing != (since > 0.0) || (shows - position).abs() > CLOCK_SLACK;
        if lit == was && !left {
            return;
        }
        self.shared.live(|live| {
            live.lit = lit;
            if left {
                live.clock = position;
                live.since = if playing { now } else { 0.0 };
            }
        });
        if desktop {
            self.show_desktop_lyrics();
        }
    }

    // MARK: Roaming

    fn in_fm(&self) -> bool {
        self.shared.read(|s| s.fm)
    }

    /// Songs NetEase picks for the account in place of the queue.
    fn start_fm(&mut self) {
        if self.uid == 0 {
            return self.shared.fail("登录后才能使用私人漫游");
        }
        self.fm_starting = true;
        self.ask_fm();
    }

    /// NetEase sends a few at a time, and only their ids are read: these
    /// songs come in the older shape, with less about them than a song's
    /// details have.
    fn ask_fm(&mut self) {
        if self.fm_asking {
            return;
        }
        self.fm_asking = true;
        let (client, jobs) = (enji_kit::client(), self.jobs.clone());
        tokio::spawn(async move {
            let picked = client.personal_fm(&Query::new()).await.map(|r| r.body).unwrap_or_default();
            let ids: Vec<i64> = picked["data"].as_array().into_iter().flatten().filter_map(|song| song["id"].as_i64()).collect();
            let _ = jobs.send(Job::FmSongs(songs_of(&client, &ids).await));
        });
    }

    fn fm_songs(&mut self, songs: Vec<Song>) {
        self.fm_asking = false;
        let songs = songs.into_iter().filter(|song| !song.unavailable);
        if std::mem::take(&mut self.fm_starting) {
            let songs: Vec<Song> = songs.collect();
            if songs.is_empty() {
                return self.shared.fail("私人漫游暂时没有可播放的歌曲");
            }
            if self.in_heart_mode() {
                self.set_mode(PlayMode::RepeatAll);
            }
            self.queue_list = 0;
            self.set_queue(songs, 0);
            self.shared.update(|s| s.fm = true);
            return self.start(0);
        }
        if !self.in_fm() {
            return;
        }
        let played: std::collections::HashSet<i64> = self.queue.iter().map(|song| song.id).collect();
        self.queue.extend(songs.filter(|song| !played.contains(&song.id)));
        self.publish_queue();
        if std::mem::take(&mut self.fm_waiting) && self.at + 1 < self.queue.len() {
            self.start(self.at + 1);
        }
    }

    /// NetEase hears that the playing song is not wanted, and the next plays.
    fn fm_dislike(&mut self) {
        let Some(song) = self.queue.get(self.at).filter(|_| self.in_fm()) else { return };
        let query = Query::new().param("id", &param(song.id)).param("time", &param(self.position as i64));
        let client = enji_kit::client();
        tokio::spawn(async move {
            let _ = client.fm_trash(&query).await;
        });
        self.advance(true, false);
    }

    // MARK: The heart mode

    fn in_heart_mode(&self) -> bool {
        self.shared.read(|s| s.mode == PlayMode::Heart)
    }

    /// It needs the switch in the settings and an account to pick for.
    fn can_heart(&self) -> bool {
        self.uid > 0 && self.shared.read(|s| s.netease && s.heart_mode)
    }

    /// The playlist NetEase picks heart-mode recommendations from: the
    /// account's liked songs, or the first of its playlists.
    fn heart_pid(&self) -> i64 {
        self.shared.read(|s| {
            s.liked_list
                .as_ref()
                .or_else(|| s.mine.first())
                .map_or(0, |list| list.id)
        })
    }

    /// Play on as `mode` has it from the playing song.
    fn set_mode(&mut self, mode: PlayMode) {
        #[cfg(target_os = "watchos")]
        self.watch.queue_changed();
        let was_heart = self.in_heart_mode();
        let (shuffling, heart) = (mode == PlayMode::Shuffle, mode == PlayMode::Heart);
        self.shared.update(|s| {
            s.mode = mode;
            save_settings(s);
        });
        if !heart {
            self.heart_pending = None;
        }
        if was_heart && !heart {
            self.heart_filled = false;
            self.leave_heart();
        }
        if shuffling && self.queue.len() > 1 {
            self.shuffle.generate(self.queue.len(), self.at);
        }
        self.publish_queue();
        self.tell_playback();
        if heart {
            self.enter_heart();
        }
    }

    /// Go on from the playing song with what NetEase picks after it, or
    /// from the first song of the queue that is on NetEase.
    fn enter_heart(&mut self) {
        let seed = self.queue.get(self.at).into_iter().chain(&self.queue).find(|song| song.id > 0).map(|song| song.id);
        let Some(seed) = seed else {
            self.shared.fail("先播放一首网易云音乐的歌");
            return self.set_mode(PlayMode::RepeatAll);
        };
        if self.before_heart.is_none() {
            self.before_heart = Some((self.queue.clone(), self.queue_list));
        }
        self.heart_filled = false;
        self.ask_heart(seed);
    }

    /// Ask NetEase what goes well after `seed`: it picks from around the
    /// account's liked songs, the first of its playlists, and no other list.
    fn ask_heart(&mut self, seed: i64) {
        let list = self.heart_pid();
        if list == 0 {
            self.heart_pending = Some(seed);
            return;
        }
        if self.heart_asking {
            return;
        }
        self.heart_pending = None;
        self.heart_asking = true;
        let (client, jobs) = (enji_kit::client(), self.jobs.clone());
        tokio::spawn(async move {
            let query = Query::new().param("id", &param(seed)).param("pid", &param(list)).param("sid", &param(seed)).param("count", "1");
            let picked = client.playmode_intelligence_list(&query).await.map(|r| r.body).unwrap_or_default();
            let songs: Vec<Song> = picked["data"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, one)| convert::song(&one["songInfo"], i, Some(&one["songInfo"]["privilege"])))
                .filter(|song| song.id > 0 && !song.unavailable)
                .collect();
            let _ = jobs.send(Job::HeartSongs(songs));
        });
    }

    /// What NetEase picked follows the playing song.
    fn heart_songs(&mut self, songs: Vec<Song>) {
        self.heart_asking = false;
        if !self.in_heart_mode() {
            return;
        }
        if songs.is_empty() {
            // Once under way it goes on with the songs it has.
            if !self.heart_filled {
                self.shared.fail("心动模式暂时没有可播放的歌曲");
                self.set_mode(PlayMode::RepeatAll);
            }
            return;
        }
        self.heart_filled = true;
        self.queue.truncate(self.at + 1 + self.play_next_count);
        let played: std::collections::HashSet<i64> = self.queue.iter().map(|song| song.id).collect();
        self.queue.extend(songs.into_iter().filter(|song| !played.contains(&song.id)));
        self.queue_edited();
    }

    /// Back to the list played before the heart mode, at the playing song.
    fn leave_heart(&mut self) {
        let Some((mut queue, list)) = self.before_heart.take() else { return };
        let playing = self.queue.get(self.at).cloned();
        let at = match playing {
            Some(song) => queue.iter().position(|one| one.id == song.id).unwrap_or_else(|| {
                queue.insert(0, song);
                0
            }),
            None => 0,
        };
        self.queue = queue;
        self.at = at;
        self.queue_list = list;
        self.play_next_count = 0;
        self.resume.update(&self.queue, self.at, self.position, self.play_next_count);
    }

    /// The song was moved to `position`, which it reaches soon.
    fn moved_to(&mut self, position: f64) {
        #[cfg(target_os = "watchos")]
        self.watch.cancel_next();
        self.position = position;
        self.seeking = Some((position, Instant::now()));
        self.tell_playback();
        self.speaker_lyrics();
    }

    // MARK: Listening together

    /// What plays here as the room is told it, if it is on NetEase.
    fn room_playback(&self) -> Option<together::Playback> {
        let song = self.queue.get(self.at).filter(|song| song.id > 0)?;
        Some(together::Playback { song: song.id, playing: !self.paused, progress: (self.position * 1000.0) as i64 })
    }

    /// The account may be in a room already, from here or elsewhere.
    fn find_room(&mut self) {
        if self.uid <= 0 || self.room.is_some() || !self.shared.read(|s| s.together && s.netease) {
            return;
        }
        let jobs = self.jobs.clone();
        tokio::spawn(async move {
            let job = match room_call(together::STATUS, json!({})).await {
                Ok(data) if data["inRoom"].as_bool() == Some(true) => {
                    let inviter = data["roomInfo"]["creatorId"].as_i64().unwrap_or(0);
                    Job::TogetherEntered { info: data["roomInfo"].clone(), inviter, fresh: false }
                }
                _ => Job::TogetherNotEntered(None),
            };
            let _ = jobs.send(job);
        });
    }

    /// Join the room of `invitation`, or start one.
    fn enter_room(&mut self, invitation: Option<(String, i64)>) {
        if self.uid <= 0 {
            return self.shared.fail("登录后才能一起听");
        }
        if self.room.is_some() {
            return;
        }
        self.shared.update(|s| s.together_busy = true);
        let (jobs, me) = (self.jobs.clone(), self.uid);
        tokio::spawn(async move {
            let job = async {
                let status = room_call(together::STATUS, json!({})).await.map_err(|(_, message)| message)?;
                if status["inRoom"].as_bool() == Some(true) {
                    let inviter = status["roomInfo"]["creatorId"].as_i64().unwrap_or(me);
                    return Ok(Job::TogetherEntered { info: status["roomInfo"].clone(), inviter, fresh: false });
                }
                match invitation {
                    Some((room, inviter)) => {
                        room_call(together::ACCEPT, json!({ "refer": "inbox_invite", "roomId": room, "inviterId": param(inviter) })).await.map_err(|(_, message)| message)?;
                        let status = room_call(together::STATUS, json!({})).await.map_err(|(_, message)| message)?;
                        Ok(Job::TogetherEntered { info: status["roomInfo"].clone(), inviter, fresh: false })
                    }
                    None => {
                        let created = room_call(together::CREATE, json!({ "refer": "songplay_more" })).await.map_err(|(_, message)| message)?;
                        Ok(Job::TogetherEntered { info: created["roomInfo"].clone(), inviter: me, fresh: true })
                    }
                }
            }
            .await
            .unwrap_or_else(|message: String| Job::TogetherNotEntered(Some(message)));
            let _ = jobs.send(job);
        });
    }

    fn room_entered(&mut self, info: &Value, inviter: i64, fresh: bool) {
        let id = info["roomId"].as_str().map(str::to_string).or_else(|| info["roomId"].as_i64().map(|id| id.to_string())).unwrap_or_default();
        if id.is_empty() {
            self.shared.update(|s| s.together_busy = false);
            return self.shared.fail("没有拿到房间信息");
        }
        let creator = info["creatorId"].as_i64().unwrap_or(inviter);
        let (reports, mut outgoing) = mpsc::unbounded_channel::<together::Report>();
        let jobs = self.jobs.clone();
        tokio::spawn(async move {
            while let Some((path, body)) = outgoing.recv().await {
                if let Ok(data) = room_call(path, body).await
                    && path == together::HEARTBEAT
                {
                    let _ = jobs.send(Job::TogetherHeartbeat(data));
                }
            }
        });
        self.room_reports = Some(reports);
        self.room = Some(together::Room::new(id.clone(), creator, self.uid));
        let song = self.queue.get(self.at).map_or(0, |song| song.id);
        let link = together::share_link(&id, inviter, song);
        self.shared.update(|s| {
            s.together_busy = false;
            s.together_room = id;
            s.together_link = link;
        });
        self.show_members(info);
        if fresh {
            self.report_to_room(false);
        }
    }

    fn show_members(&mut self, info: &Value) {
        let me = self.uid;
        let users: Vec<TogetherUser> = info["roomUsers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|user| TogetherUser {
                id: user["userId"].as_i64().unwrap_or(0),
                name: user["nickname"].as_str().unwrap_or("").to_string(),
                avatar: convert::cover(user["avatarUrl"].as_str().unwrap_or(""), 120),
            })
            .collect();
        self.shared.update(|s| {
            s.together_alone = !users.iter().any(|user| user.id != me);
            s.together_users = users;
        });
    }

    /// Say goodbye to the room, which ends it for both sides.
    fn leave_room(&mut self) {
        let Some(room) = self.room.take() else { return };
        self.room_reports = None;
        self.room_pending = None;
        self.room_song_ended = None;
        self.room_reading = false;
        tokio::spawn(async move {
            let _ = room_call(together::END, json!({ "roomId": room.id })).await;
        });
        self.clear_room();
    }

    fn clear_room(&mut self) {
        self.shared.update(|s| {
            s.together_room.clear();
            s.together_link.clear();
            s.together_users.clear();
            s.together_alone = false;
            s.together_struggling = false;
        });
    }

    /// Something changed here: tell the room what it needs to know.
    fn report_to_room(&mut self, seek: bool) {
        if self.following || self.room.is_none() {
            return;
        }
        let Some(now) = self.room_playback() else { return };
        let list: Vec<i64> = self.queue.iter().map(|song| song.id).filter(|id| *id > 0).collect();
        let mode = self.shared.read(|s| together::mode_name(&s.mode));
        let Some(room) = &mut self.room else { return };
        for report in room.report(now, seek, &list, mode) {
            if let Some(reports) = &self.room_reports {
                let _ = reports.send(report);
            }
        }
    }

    /// Read the room when it is time, and do what waits on the song.
    fn room_tick(&mut self) {
        if let Some((token, command, received)) = self.room_pending.clone()
            && token == self.token
            && !self.shared.read(|s| s.buffering)
        {
            self.room_pending = None;
            self.follow_room(command, received);
        }
        if self.room_song_ended.is_some_and(|at| at.elapsed() >= ROOM_MOVES_ON) {
            self.room_song_ended = None;
            self.advance(true, true);
        }
        let now = self.room_playback();
        let Some(room) = &mut self.room else { return };
        if room.read_due() && !self.room_reading {
            self.room_reading = true;
            room.reading();
            let (jobs, id) = (self.jobs.clone(), room.id.clone());
            tokio::spawn(async move {
                let answer = room_call(together::READ, json!({ "roomId": id })).await.map_err(|(code, _)| code);
                let _ = jobs.send(Job::TogetherRead(answer));
            });
        }
        if room.members_due() {
            room.reading_members();
            let jobs = self.jobs.clone();
            tokio::spawn(async move {
                if let Ok(data) = room_call(together::STATUS, json!({})).await {
                    let info = (data["inRoom"].as_bool() == Some(true)).then(|| data["roomInfo"].clone());
                    let _ = jobs.send(Job::TogetherMembers(info));
                }
            });
        }
        if let Some(now) = now
            && let Some(report) = room.heartbeat(&now)
            && let Some(reports) = &self.room_reports
        {
            let _ = reports.send(report);
        }
    }

    fn room_members(&mut self, info: Option<Value>) {
        let id = self.room.as_ref().map(|room| room.id.clone());
        match info {
            Some(info) if id.as_deref() == info["roomId"].as_str() => self.show_members(&info),
            _ if id.is_some() => self.room_over(),
            _ => {}
        }
    }

    /// The room ended without us leaving it.
    fn room_over(&mut self) {
        self.room = None;
        self.room_reports = None;
        self.room_pending = None;
        self.room_reading = false;
        self.clear_room();
        self.shared.tell("一起听已结束");
    }

    fn room_read(&mut self, answer: Result<Value, i64>) {
        self.room_reading = false;
        let Some(room) = &mut self.room else { return };
        let data = match answer {
            Ok(data) => data,
            // The room or the sign-in is gone.
            Err(301 | 488) => return self.room_over(),
            Err(_) => {
                room.failed();
                let struggling = room.struggling();
                return self.shared.update(|s| s.together_struggling = struggling);
            }
        };
        let news = room.read(&data);
        self.shared.update(|s| s.together_struggling = false);
        let received = now_ms();
        if let Some(mode) = news.mode.as_deref() {
            let mode = match mode {
                "SINGLE_LOOP" => PlayMode::RepeatOne,
                "RANDOM" => PlayMode::Shuffle,
                _ => PlayMode::RepeatAll,
            };
            if self.shared.read(|s| s.mode != mode && s.mode != PlayMode::Heart) {
                self.following = true;
                self.set_mode(mode);
                self.following = false;
            }
        }
        let here: Vec<i64> = self.queue.iter().map(|song| song.id).collect();
        match news.list.filter(|list| !list.is_empty() && *list != here) {
            Some(list) => {
                let (client, jobs, command) = (enji_kit::client(), self.jobs.clone(), news.command);
                tokio::spawn(async move {
                    let songs = songs_of(&client, &list).await;
                    let _ = jobs.send(Job::TogetherList { songs, command, received });
                });
            }
            None => {
                if let Some(command) = news.command {
                    self.follow_room(command, received);
                }
            }
        }
    }

    /// Do what the room's last command says.
    fn follow_room(&mut self, command: together::Command, received: i64) {
        self.room_song_ended = None;
        let target = command.playback.song;
        // What really plays: the queue may have just moved to it.
        if self.shared.read(|s| s.current_id) != target {
            match self.queue.iter().position(|song| song.id == target) {
                Some(index) => {
                    self.following = true;
                    self.start(index);
                    self.following = false;
                    self.room_pending = Some((self.token, command, received));
                }
                None => {
                    let (client, jobs) = (enji_kit::client(), self.jobs.clone());
                    tokio::spawn(async move {
                        let song = songs_of(&client, &[target]).await.into_iter().next();
                        let _ = jobs.send(Job::TogetherSong { song, command, received });
                    });
                }
            }
            return;
        }
        if self.shared.read(|s| s.buffering) {
            self.room_pending = Some((self.token, command, received));
            return;
        }
        self.following = true;
        let position = command.position(now_ms(), received);
        if (position - self.position).abs() > together::CLOSE_ENOUGH {
            self.audio.seek(position);
            self.show_now_playing(Some(position));
            self.moved_to(position);
        }
        if command.playback.playing == self.paused {
            self.toggle();
        }
        self.following = false;
    }

    // MARK: The listening record

    fn begin_listening(&mut self, song: &Song) {
        // Local songs, below 0, are not on NetEase.
        if self.queue_list != CACHED_LIST && song.id > 0 && self.uid > 0 && self.shared.read(|s| s.netease && s.report_listening) {
            self.listens.begin(song.id);
            self.report_listens();
        }
    }

    fn finish_listening(&mut self) {
        if self.listens.finish() {
            self.report_listens();
        }
    }

    /// Send NetEase what waits, one request at a time.
    fn report_listens(&mut self) {
        self.reported_at = Instant::now();
        if self.uid <= 0 || !self.shared.read(|s| s.netease && s.report_listening) {
            return;
        }
        let Some(cookie) = store::cookie() else { return };
        let Some(logs) = self.listens.next_batch() else { return };
        let (http, jobs) = (self.http.clone(), self.jobs.clone());
        tokio::spawn(async move {
            let taken = send_listens(&http, &cookie, logs).await;
            let _ = jobs.send(Job::Reported(taken));
        });
    }

    // MARK: Likes

    fn load_likes(&self) {
        let (client, jobs, uid) = (enji_kit::client(), self.jobs.clone(), self.uid);
        tokio::spawn(async move {
            if let Ok(r) = client.likelist(&Query::new().param("uid", &param(uid))).await
                && let Some(all) = r.body["ids"].as_array()
            {
                let ids = all.iter().filter_map(Value::as_i64).collect();
                let _ = jobs.send(Job::Liked { uid, ids });
            }
        });
    }

    /// Like the playing song, or no longer: shown at once, undone if
    /// NetEase refuses.
    fn toggle_like(&mut self) {
        self.set_like(None);
    }

    fn set_like(&mut self, want: Option<bool>) {
        let (song, signed_in) = self.shared.read(|s| (s.current_id, s.login == Login::In));
        // Local songs, below 0, are not on NetEase.
        if song <= 0 {
            return;
        }
        if !signed_in {
            self.show_now_playing(None);
            return self.shared.fail("登录后才能收藏歌曲");
        }
        if self.pending_likes.contains(&song) { return; }
        let currently = self.liked.contains(&song);
        let like = want.unwrap_or(!currently);
        if like == currently {
            self.show_now_playing(None);
            return;
        }
        if like {
            self.liked.insert(song);
        } else {
            self.liked.remove(&song);
        }
        self.shared.update(|s| s.current_liked = like);
        self.show_now_playing(None);
        self.pending_likes.insert(song);
        let (client, jobs, uid) = (enji_kit::client(), self.jobs.clone(), self.uid);
        tokio::spawn(async move {
            let query = Query::new().param("id", &param(song)).param("like", if like { "true" } else { "false" });
            let ok = client.like(&query).await.is_ok_and(|r| r.body["code"].as_i64() == Some(200));
            let _ = jobs.send(Job::LikeFinished { uid, song, like, ok });
        });
    }

    // MARK: Comments and details

    fn set_panel_feature(&mut self, panel: Panel, on: bool) {
        self.shared.update(|s| {
            match panel {
                Panel::Comments => s.comments_enabled = on,
                Panel::Details => s.details_enabled = on,
                Panel::Lyrics => return,
            }
            save_settings(s);
        });
        if !on {
            self.invalidate_panel(panel);
        }
    }

    fn invalidate_panel(&mut self, panel: Panel) {
        match panel {
            Panel::Comments => {
                self.comments_generation += 1;
                self.comments_for = 0;
                self.comments_page = 0;
            }
            Panel::Details => {
                self.details_generation += 1;
                self.details_for = 0;
            }
            Panel::Lyrics => return,
        }
        self.shared.update(|s| clear_panel(s, &panel));
    }

    /// What the panel beside the cover shows, loaded for the playing song.
    fn load_panel(&mut self) {
        let (panel, song) = self.shared.read(|s| (s.panel.clone(), s.current.clone()));
        if !self.shared.read(|s| panel_allowed(s, &panel)) {
            return;
        }
        let Some(song) = song.filter(|song| song.id > 0) else { return };
        match panel {
            Panel::Comments if self.comments_for != song.id => {
                self.comments_for = song.id;
                self.comments_page = 0;
                self.load_comments(song.id, 1);
            }
            Panel::Details if self.details_for != song.id => {
                self.details_for = song.id;
                self.load_details(&song);
            }
            _ => {}
        }
    }

    fn load_comments(&mut self, song: i64, page: u32) {
        if !self.shared.read(|s| panel_result_current(s, &Panel::Comments, song)) {
            return;
        }
        self.comments_generation += 1;
        let generation = self.comments_generation;
        let (client, jobs) = (enji_kit::client(), self.jobs.clone());
        self.shared.update(|s| s.comments_loading = true);
        tokio::spawn(async move {
            let query = Query::new()
                .param("type", "0")
                .param("id", &param(song))
                .param("sortType", "2")
                .param("pageNo", &param(page))
                .param("pageSize", "30");
            let result = client.comment_new(&query).await
                .map(|r| r.body["data"].clone()).map_err(|e| e.to_string());
            let _ = jobs.send(Job::CommentsLoaded { song, generation, page, result });
        });
    }

    fn load_details(&mut self, song: &Song) {
        if !self.shared.read(|s| panel_result_current(s, &Panel::Details, song.id)) {
            return;
        }
        self.details_generation += 1;
        let generation = self.details_generation;
        let (client, jobs) = (enji_kit::client(), self.jobs.clone());
        let (id, album, artist) = (song.id, param(song.album_id), param(song.artist_id));
        self.shared.update(|s| s.details_loading = true);
        tokio::spawn(async move {
            let album_query = Query::new().param("id", &album);
            let artist_query = Query::new().param("id", &artist);
            let (album, artist) = tokio::join!(client.album(&album_query), client.artists(&artist_query));
            let album = album.map(|r| r.body["album"].clone()).unwrap_or(Value::Null);
            let artist = artist.map(|r| r.body["artist"].clone()).unwrap_or(Value::Null);
            let _ = jobs.send(Job::DetailsLoaded { song: id, generation, album, artist });
        });
    }

    fn toggle(&mut self) {
        #[cfg(target_os = "watchos")]
        {
            self.watch.held_since = None;
            self.watch.recovery.cancel();
        }
        let (has_song, buffering) = self.shared.read(|s| (s.current.is_some(), s.buffering));
        if !has_song { return; }
        if buffering {
            #[cfg(target_os = "watchos")]
            self.stop_loading();
            return;
        }
        // The song left last time has yet to load.
        if let Some(position) = self.left_at {
            self.start(self.at);
            self.start_at = Some(position);
            self.resume.place(self.at, position);
            return;
        }
        #[cfg(target_os = "watchos")]
        if !self.paused && self.stream.as_ref().is_some_and(|stream| !stream.is_complete()) {
            return self.stop_loading();
        }
        self.paused = !self.paused;
        if self.paused {
            #[cfg(target_os = "watchos")]
            self.watch.cancel_next();
            self.resume.place(self.at, self.position);
            self.audio.pause();
        } else {
            self.audio.resume();
        }
        let playing = !self.paused;
        if playing && cfg!(target_os = "watchos") {
            self.output_pending = Some((self.token, Instant::now()));
            self.shared.update(|s| {
                s.buffering = true;
                s.playing = false;
            });
        } else {
            self.shared.update(|s| s.playing = playing);
        }
        self.report_to_room(false);
        self.show_now_playing(None);
        self.show_desktop_lyrics();
        self.speaker_lyrics();
        self.tell_playback();
        // Playing on ends browsing the lyrics.
        if playing && !self.scrolling {
            self.settle(None);
        }
    }

    /// Back from browsing: the lines blurred again and the lyrics at the
    /// sung line, or at `line` when one was chosen.
    fn settle(&mut self, line: Option<i64>) {
        self.shared.update(|s| {
            if let Some(line) = line {
                s.line = line;
            }
            s.browsing = false;
            dress(&mut s.lyrics, s.line, false);
            sung(s);
            s.scroll_to = s.line;
            s.scroll_tick += 1;
        });
        self.desktop_lyrics();
    }

    #[cfg(not(target_os = "watchos"))]
    fn poll_desktop_settings(&mut self) {
        self.sync_mini_window_open();

        let ui_lang_now = bern::platform::ui_language();
        if ui_lang_now != self.ui_lang_observed {
            self.ui_lang_observed = ui_lang_now;
            let system_fonts = self.system_fonts.clone();
            self.shared.update(|s| {
                if s.fonts_available {
                    s.font_options = fonts::build_options(
                        &s.custom_fonts,
                        &system_fonts,
                        &[&s.ui_font, &s.lyric_font, &s.track_font],
                    );
                }
            });
        }
        let web_ui_now = (bern::web_ui::available(), bern::web_ui::status());
        if web_ui_now != self.web_ui_observed {
            let became_available = !self.web_ui_observed.0 && web_ui_now.0;
            self.web_ui_observed = web_ui_now;
            if became_available
                && self.shared.read(|s| s.web_ui_enabled)
                && matches!(self.web_ui_observed.1, bern::web_ui::Status::Stopped)
            {
                let status = apply_web_ui(&self.shared);
                self.web_ui_observed = (bern::web_ui::available(), status);
            } else {
                sync_web_ui_state(&self.shared, self.web_ui_observed.0, &self.web_ui_observed.1);
            }
        }
        if self.desktop_save_after.is_some_and(|at| Instant::now() >= at) {
            self.flush_desktop_style();
        }
    }

    fn media_command(&mut self, command: bern::now_playing::Command) {
        use bern::now_playing::Command;
        #[cfg(target_os = "watchos")]
        {
            // A remote Pause is also an explicit veto during a system pause.
            // A single-ear removal commonly leaves the output route unchanged.
            if command == Command::Pause {
                self.watch.recovery.remote_pause(self.token);
                if self.paused { return; }
                if self.stream.is_some() && !self.shared.read(|s| s.buffering) {
                    self.audio.hold();
                    self.hold_current(self.audio.position());
                    return;
                }
            }
            if command == Command::Play && self.watch.recovery.defer_play(self.token) {
                return;
            }
        }
        match command {
            Command::Play if self.paused => self.toggle(),
            Command::Pause if !self.paused => self.toggle(),
            Command::Play | Command::Pause => {}
            Command::Toggle => self.toggle(),
            Command::Next => self.handle(Job::Next),
            Command::Previous => self.handle(Job::Previous),
            Command::Seek(seconds) => {
                let length = self.shared.read(|s| s.current.as_ref().map_or(0.0, |song| song.seconds));
                if length > 0.0 {
                    self.handle(Job::Seek(seconds / length));
                }
            }
            Command::Like(liked) => self.set_like(Some(liked)),
        }
    }

    /// Where the song is, its lyric line, and the next song when it ends.
    fn tick(&mut self) {
        #[cfg(not(target_os = "watchos"))]
        self.poll_desktop_settings();

        // Media keys, headphones, Control Center and the like.
        #[cfg(not(target_os = "watchos"))]
        for command in bern::now_playing::take_commands() { self.media_command(command); }
        #[cfg(not(target_os = "watchos"))]
        for (overlay, button) in bern::overlay::take_presses() {
            if overlay != "lyrics" {
                continue;
            }
            match button.as_str() {
                "previous" => self.handle(Job::Previous),
                "toggle" => self.toggle(),
                "next" => self.handle(Job::Next),
                "lock" => {
                    let locked = self.shared.read(|s| s.desktop_lyrics_locked);
                    self.handle(Job::SetDesktopLyricsLocked(!locked));
                }
                "style" if bern::window::is_open(desktop_style::SETTINGS_WINDOW_ID) => {
                    self.flush_desktop_style();
                    bern::window::close(desktop_style::SETTINGS_WINDOW_ID);
                }
                "style" => bern::window::open(desktop_style::SETTINGS_WINDOW_ID),
                "close" => self.handle(Job::SetDesktopLyrics(false)),
                _ => {}
            }
        }
        // Three seconds after the last scrolling by hand, while playing,
        // the lyrics go back to the sung line.
        let browsing = self.shared.read(|s| s.browsing);
        if browsing && !self.scrolling && !self.paused && self.scrolled_at.elapsed() >= Duration::from_secs(3) {
            self.settle(None);
        }
        self.normalization.flush_hints();
        let status = self.audio.status();
        if status.gain_token == Some(self.token)
            && self.normalization.acknowledged(status.effective_gain_db, status.bit_perfect_bypass)
        { self.tell_loudness(); }
        #[cfg(target_os = "watchos")]
        if self.watch_session_changed(&status) || self.watch_interrupted(&status) { return; }
        #[cfg(target_os = "watchos")]
        if self.watch.opening_expired(self.token, Instant::now()) {
            crate::watch_health::HEALTH.source_failed();
            self.watch.link.observe(0);
            self.stop_loading();
            self.shared.fail("取歌超时，点播放重试或打开「已缓存」");
            return;
        }
        if let Some(message) = status.error && status.error_token.is_none_or(|token| token == self.token) {
            self.shared.fail(message);
        }
        if let Some((token, since)) = self.output_pending {
            if token != self.token || status.external_pause == Some(token) {
                self.output_pending = None;
            } else if status.error_token == Some(token)
                || (since.elapsed() >= Duration::from_secs(18) && !(status.token == Some(token) && status.playing))
            {
                #[cfg(target_os = "watchos")]
                crate::watch_health::HEALTH.output_failed();
                self.output_pending = None;
                #[cfg(target_os = "watchos")]
                self.watch.cancel_active();
                self.paused = true;
                if let Some(stream) = self.stream.take() { stream.cancel(); }
                self.audio.stop();
                self.show_left(self.position, true);
                self.shared.update(|s| { s.buffering = false; s.playing = false; });
                if status.error_token != Some(token) {
                    self.shared.fail("连接超时，请检查耳机或网络后点播放重试");
                }
                self.show_now_playing(None);
                self.tell_playback();
                return;
            } else if status.token == Some(token) && status.playing {
                #[cfg(target_os = "watchos")]
                crate::watch_health::HEALTH.output_ready(since.elapsed());
                self.output_pending = None;
                self.shared.update(|s| { s.buffering = false; s.playing = true; });
                self.show_now_playing(Some(status.position));
                self.tell_playback();
            }
        }
        // The system, AirPods or the phone took the audio away: the player
        // says paused, exactly as it now is, until the user plays again.
        #[cfg(not(target_os = "watchos"))]
        if status.external_pause == Some(self.token) && !self.paused {
            self.paused = true;
            self.position = status.position;
            self.resume.place(self.at, status.position);
            self.shared.update(|s| {
                s.buffering = false;
                s.playing = false;
            });
            self.show_now_playing(None);
            self.tell_playback();
        }
        #[cfg(not(target_os = "watchos"))]
        if self.shared.read(|s| (s.usb_plugged, s.usb_refused, &s.usb_format) != (status.usb_plugged, status.usb_refused, &status.usb_format)) {
            self.shared.update(|s| {
                s.usb_plugged = status.usb_plugged;
                s.usb_refused = status.usb_refused;
                s.usb_format = status.usb_format.clone();
            });
        }
        if status.ended == Some(self.token) {
            self.finish_listening();
            // In a room one side moves it on, and the other follows.
            if self.room.as_ref().is_some_and(|room| !room.leads()) {
                self.room_song_ended = Some(Instant::now());
            } else {
                #[cfg(target_os = "watchos")]
                {
                    self.watch.after_end = if !self.in_fm() && self.room.is_none() && self.play_next_count == 0 {
                        self.queue.get(self.at).map(|song| song.id)
                    } else { None };
                    if let Some(id) = self.watch.deferred.take()
                        && self.play_next_count == 0
                        && let Some(index) = self.queue.iter().position(|song| song.id == id)
                    {
                        return self.start(index);
                    }
                }
                return self.advance(true, true);
            }
        }
        self.room_tick();
        // What could not be sent is tried again now and then.
        if self.reported_at.elapsed() >= REPORT_AGAIN {
            self.report_listens();
        }
        // The song left last time has not loaded: the player has no place.
        if self.left_at.is_some() || (cfg!(target_os = "watchos") && status.token != Some(self.token)) {
            return;
        }
        // A seek takes a while where the song has not downloaded yet: until
        // then the player still says where it was.
        if let Some((target, at)) = self.seeking {
            if (status.position - target).abs() > SEEK_ARRIVED && at.elapsed() < SEEK_WAIT {
                return;
            }
            self.seeking = None;
        }
        if (status.position - self.position).abs() < 0.05 {
            return;
        }
        let next_second = self.position.floor() != status.position.floor();
        self.position = status.position;
        if next_second { self.tell_playback(); }
        self.listens.heard(status.position);
        self.resume.heard(self.at, status.position);
        let line = self
            .lines
            .iter()
            .rposition(|line| line.time <= status.position + 0.25)
            .unwrap_or(0) as i64;
        let (id, length) = self.shared.read(|s| s.current.as_ref().map_or((0, 0.0), |song| (song.id, song.seconds)));
        let position = status.position;
        #[cfg(target_os = "watchos")]
        if next_second && status.playing && length > 0.0 {
            self.prepare_next(length - position);
        }
        // Played long enough to count once.
        if self.counted != self.token && id != 0 && length > 0.0 && position >= crate::plays::threshold(length) {
            self.counted = self.token;
            crate::plays::played(id);
            // Watch rows never render counts. Dress the list when the user sorts it.
            #[cfg(not(target_os = "watchos"))]
            self.show_counts();
        }
        // Progress is for the visible watch player only. Resume checkpoints,
        // media keys and look-ahead continue independently of screen state.
        #[cfg(target_os = "watchos")]
        if !self.watch_clock || (!next_second && status.playing) {
            return;
        }
        let (length, line_changed) =
            self.shared.read(|s| (s.current.as_ref().map_or(0.0, |song| song.seconds), s.line != line));
        let lit = self.lit_of(line);
        let (playing, now) = (status.playing, unix_seconds());
        self.shared.live(|live| {
            live.progress = progress_at(position, length);
            live.elapsed = convert::clock(position);
            if line_changed {
                live.lit = lit;
                live.clock = position;
                live.since = if playing { now } else { 0.0 };
            }
        });
        if line_changed {
            self.shared.update(|s| {
                s.line = line;
                dress(&mut s.lyrics, line, s.browsing);
                sung(s);
                // Browsed lyrics stay where the person put them.
                if !s.browsing {
                    s.scroll_to = line;
                    s.scroll_tick += 1;
                }
            });
            self.desktop_lyrics();
        }
        self.speaker_lyrics();
    }
}

/// The lines a TV shows above the sung one, and from it on.
const NEAR_SHOWN_BEFORE: usize = 1;
const NEAR_SHOWN_AFTER: usize = 5;

/// Lines above and below the sung one that are near it: about half of
/// those a lyrics page shows over it, with the sung line a third of the way
/// down, and under it.
const NEAR_ABOVE: i64 = 2;
const NEAR_BELOW: i64 = 3;

/// The sung line, and how blurred each line is: beside the sung one the
/// half of the lines above and below that is next to it a little, the half
/// towards the edges more; while browsing, none.
fn dress(lines: &mut [LyricLine], sung: i64, browsing: bool) {
    for line in lines {
        line.current = line.key == sung;
        let near = if line.key < sung { NEAR_ABOVE } else { NEAR_BELOW };
        line.blur = match (line.key - sung).abs() {
            _ if browsing => 0.0,
            0 => 0.0,
            d if d <= near => 1.2,
            _ => 3.5,
        };
    }
}

/// NetEase's songs for a local song's name and singers; `None` when the
/// search failed.
async fn search_songs(client: &ApiClient, title: &str, artists: &str, limit: usize) -> Option<Vec<Value>> {
    let words = format!("{title} {artists}");
    let query = Query::new().param("keywords", words.trim()).param("type", "1").param("limit", &limit.to_string());
    let r = client.cloudsearch(&query).await.ok()?;
    Some(r.body["result"]["songs"].as_array().cloned().unwrap_or_default())
}

/// The one of `found` that is the local song: the same name and first
/// singer, about as long.
fn best_match<'a>(found: &'a [Value], title: &str, artists: &str, seconds: f64) -> Option<&'a Value> {
    let wanted = enji_kit::copies::name_key(title, artists);
    found.iter().find(|one| {
        let singers: Vec<&str> = one["ar"].as_array().map(|all| all.iter().filter_map(|a| a["name"].as_str()).collect()).unwrap_or_default();
        let name = one["name"].as_str().unwrap_or("");
        let length = one["dt"].as_f64().unwrap_or(0.0) / 1000.0;
        let near = seconds <= 0.0 || length <= 0.0 || (length - seconds).abs() < 3.0;
        // Without singers in its tags, the name and length must do.
        let same = if artists.trim().is_empty() {
            enji_kit::copies::name_key(name, "") == enji_kit::copies::name_key(title, "")
        } else {
            singers.iter().any(|singer| enji_kit::copies::name_key(name, singer) == wanted)
        };
        same && near
    })
}

fn found_of(one: &Value) -> Found {
    Found {
        id: one["id"].as_i64().unwrap_or(0),
        album: one["al"]["id"].as_i64().unwrap_or(0),
        artist: one["ar"][0]["id"].as_i64().unwrap_or(0),
        cover: one["al"]["picUrl"].as_str().unwrap_or("").to_string(),
    }
}

/// A track known to be `found` on NetEase, or no NetEase song.
fn apply_match(track: &mut local::Track, found: Option<Found>, how: &str) {
    match found {
        Some(found) if found.id > 0 => {
            track.netease_id = found.id;
            track.netease_album = found.album;
            track.netease_artist = found.artist;
            if !found.cover.is_empty() {
                track.online_cover = found.cover;
            }
            track.matched = how.to_string();
        }
        _ => {
            track.netease_id = 0;
            track.netease_album = 0;
            track.netease_artist = 0;
            if how != "auto" {
                // The cover came with the song it was wrongly matched to.
                track.online_cover.clear();
            }
            track.matched = "none".into();
        }
    }
}

/// The cookies NetEase set, as one header.
fn cookie_of(cookies: &[String]) -> String {
    cookies
        .iter()
        .filter_map(|c| c.split(';').next())
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// What NetEase said when it refused, or `fallback`.
fn refusal(body: &Value, fallback: &str) -> String {
    body["message"]
        .as_str()
        .or(body["msg"].as_str())
        .or(body["body"]["message"].as_str())
        .filter(|text| !text.is_empty())
        .map_or_else(|| fallback.to_string(), |text| format!("{fallback}：{text}"))
}

/// The sung line, its translation and the next line with words, which a
/// phone shows under the cover.
fn sung(s: &mut State) {
    let at = s.lyrics.iter().position(|line| line.key == s.line);
    let now = at.map(|i| &s.lyrics[i]).filter(|line| !line.text.trim().is_empty());
    let next = at.and_then(|i| s.lyrics[i + 1..].iter().find(|line| !line.text.trim().is_empty()));
    let (text, translation) = now.map_or_else(Default::default, |line| (line.text.clone(), line.translation.clone()));
    s.lyric_now_ruby = now.map_or_else(String::new, |line| line.ruby.clone());
    s.lyric_next_ruby = next.map_or_else(String::new, |line| line.ruby.clone());
    s.lyric_now_path = now.map_or_else(String::new, |line| line.word_path.clone());
    s.lyric_now = text;
    s.lyric_now_translation = translation;
    s.lyric_next = next.map_or_else(String::new, |line| line.text.clone());
    let sung_at = at.unwrap_or(0);
    let words = |line: &&LyricLine| !line.text.trim().is_empty();
    let before: Vec<LyricLine> = s.lyrics[..sung_at].iter().rev().filter(words).take(NEAR_SHOWN_BEFORE).cloned().collect();
    let after = s.lyrics[sung_at..].iter().filter(words).take(NEAR_SHOWN_AFTER).cloned();
    s.lyrics_near = before.into_iter().rev().chain(after).collect();
}

/// How NetEase streams a song, such as `FLAC · 900 kbps`, from the address
/// it handed over.
fn streamed(data: &serde_json::Value) -> String {
    let kind = data["type"].as_str().unwrap_or("").to_uppercase();
    let kbps = data["br"].as_i64().unwrap_or(0) / 1000;
    let mut parts = Vec::new();
    if !kind.is_empty() {
        parts.push(kind);
    }
    if kbps > 0 {
        parts.push(format!("{kbps} kbps"));
    }
    parts.join(" · ")
}

/// Lines of lyrics as the lyrics page shows them.
fn shown_lines(lines: &[lyrics::Line]) -> Vec<LyricLine> {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| LyricLine {
            key: i as i64,
            time: line.time,
            text: line.text.clone(),
            translation: line.translation.clone().unwrap_or_default(),
            translated: line.translation.is_some(),
            word_path: line.path(),
            ruby: line.ruby(),
            current: false,
            blur: 0.0,
        })
        .collect()
}

/// The first year NetEase keeps a report of at this address.
const FIRST_REPORT: i32 = 2023;

/// The annual report of `year`.
fn report_address(year: i64) -> String {
    format!("https://y.music.163.com/st/year{year}/?full_screen=true")
}

/// The years with a report, the latest first. The page of a year NetEase
/// has yet to report on, until around the end of December, has no title.
async fn report_years(http: &crate::http::Client) -> Vec<i64> {
    let this_year = chrono::Datelike::year(&chrono::Local::now());
    let mut years = Vec::new();
    for year in (FIRST_REPORT..=this_year).rev().map(i64::from) {
        let page = http.get(report_address(year)).send().await;
        let up = match page {
            Ok(page) => page.text().await.is_ok_and(|text| text.contains("<title>")),
            Err(_) => false,
        };
        if up {
            years.push(year);
        }
    }
    years
}

/// How many songs the account page ranks, and medals it shows.
const TOP_SONGS: usize = 8;
const MEDALS: usize = 16;

/// What the account page shows, read together.
pub struct AccountRead {
    profile: Option<Profile>,
    years: Vec<ListenYear>,
    top_all: Vec<Song>,
    top_week: Vec<Song>,
    medals: Vec<Medal>,
    medal_count: i64,
}

/// `1234567` as it reads: `1,234,567`.
fn grouped(number: i64) -> String {
    let digits = number.abs().to_string();
    let mut text = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    if number < 0 { format!("-{text}") } else { text }
}

/// What NetEase says of the account `id`, which has listened for `seconds`:
/// `user_detail`, `user_level`, `user_subcount` and `vip_info`.
fn profile_of(id: i64, detail: &Value, seconds: i64, level: &Value, counts: &Value, vip: &Value) -> Profile {
    let profile = &detail["profile"];
    let number = |value: &Value| grouped(value.as_i64().unwrap_or(0));
    let days = detail["createDays"].as_i64().unwrap_or(0);
    let member = vip["data"]["redVipLevel"].as_i64().unwrap_or(0) > 0;
    let until = vip["data"]["associator"]["expireTime"].as_i64().unwrap_or(0);
    let date = chrono::DateTime::from_timestamp_millis(until)
        .filter(|_| member)
        .map(|date| date.with_timezone(&chrono::Local).format("%Y.%m.%d").to_string());
    let badge = vip["data"]["redVipLevelIcon"].as_str().filter(|_| member).unwrap_or("");
    Profile {
        id,
        signature: profile["signature"].as_str().unwrap_or("").trim().to_string(),
        level: detail["level"].as_i64().unwrap_or(0),
        songs: number(&detail["listenSongs"]),
        hours: grouped(seconds / 3600),
        years: format!("{:.1}", days as f64 / 365.25),
        follows: number(&profile["follows"]),
        fans: number(&profile["followeds"]),
        events: number(&profile["eventCount"]),
        own_playlists: number(&counts["createdPlaylistCount"]),
        saved_playlists: number(&counts["subPlaylistCount"]),
        artists: number(&counts["artistCount"]),
        level_songs: number(&level["data"]["nowPlayCount"]),
        level_goal: number(&level["data"]["nextPlayCount"]),
        level_progress: level["data"]["progress"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0),
        vip_badge: MediaSource::new(secure(badge)),
        vip_until: date.unwrap_or_default(),
    }
}

/// Pictures come by `https`, as iOS asks of them.
fn secure(url: &str) -> String {
    url.strip_prefix("http://").map_or_else(|| url.to_string(), |rest| format!("https://{rest}"))
}

/// The years of `listen_data_year_report`, and any with only a report.
fn listen_years(report: &Value, reports: &[i64]) -> Vec<ListenYear> {
    let items = report["data"]["yearItems"].as_array().cloned().unwrap_or_default();
    let seconds = |year: i64| {
        items.iter().find(|item| item["year"].as_i64() == Some(year)).and_then(|item| item["playDuration"].as_i64()).unwrap_or(0)
    };
    let mut years: Vec<i64> = items.iter().filter_map(|item| item["year"].as_i64()).chain(reports.iter().copied()).collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    years.dedup();
    let longest = years.iter().map(|&year| seconds(year)).max().unwrap_or(0).max(1);
    years
        .into_iter()
        .map(|year| ListenYear {
            year,
            name: year.to_string(),
            hours: grouped(seconds(year) / 3600),
            share: seconds(year) as f64 / longest as f64,
            has_report: reports.contains(&year),
        })
        .collect()
}

/// The songs of `user_record`, each with how often it played.
fn top_songs(records: &Value) -> Vec<Song> {
    let records = records.as_array().map_or(&[][..], Vec::as_slice);
    records
        .iter()
        .take(TOP_SONGS)
        .enumerate()
        .map(|(index, record)| {
            let mut song = convert::song(&record["song"], index, None);
            song.plays = record["playCount"].as_i64().unwrap_or(0);
            song
        })
        .collect()
}

/// The first of the medals of `user_medal`.
fn medals_of(medals: &Value) -> Vec<Medal> {
    let list = medals["data"]["obtainMedals"].as_array().map_or(&[][..], Vec::as_slice);
    list.iter()
        .take(MEDALS)
        .enumerate()
        .filter_map(|(index, medal)| {
            let picture = medal["medalPicUrl"].as_str().filter(|url| !url.is_empty())?;
            Some(Medal {
                id: index as i64,
                name: medal["medalName"].as_str().unwrap_or("").to_string(),
                picture: MediaSource::new(secure(picture)),
            })
        })
        .collect()
}

/// Send `logs` as the web player does: whether NetEase took them.
async fn send_listens(http: &crate::http::Client, cookie: &str, logs: Vec<Value>) -> bool {
    let csrf = cookie.split(';').find_map(|part| part.trim().strip_prefix("__csrf=")).unwrap_or("");
    let form = ncm_api_rs::crypto::weapi(&json!({ "logs": Value::Array(logs).to_string(), "csrf_token": csrf }));
    let answer = http
        .post(format!("{LOG_URL}?csrf_token={csrf}"))
        .header("Cookie", cookie)
        .header("Referer", format!("{LOG_PAGE}/"))
        .header("Origin", LOG_PAGE)
        .header("User-Agent", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36")
        .form(&form)
        .send()
        .await;
    let Ok(answer) = answer else { return false };
    let text = answer.text().await.unwrap_or_default();
    serde_json::from_str::<Value>(&text).is_ok_and(|said| said["code"].as_i64() == Some(200))
}

/// A call to the room's service: what it answered in `data`, or its code
/// and what to tell the person.
async fn room_call(path: &'static str, body: Value) -> Result<Value, (i64, String)> {
    let crypto = if path == together::STATUS { CryptoType::Weapi } else { CryptoType::Eapi };
    let option = RequestOption { crypto, ..Default::default() };
    match enji_kit::client().request(path, body, option).await {
        Ok(r) if r.body["code"].as_i64() == Some(200) && r.body["data"]["success"].as_bool() != Some(false) => Ok(r.body["data"].clone()),
        Ok(r) => {
            let said = r.body["message"].as_str().or(r.body["data"]["failedMessage"].as_str()).unwrap_or("一起听请求失败");
            Err((r.body["code"].as_i64().unwrap_or(0), said.to_string()))
        }
        Err(NcmError::Api { code, msg }) => Err((code, if msg == "Unknown error" { "一起听请求失败".to_string() } else { msg })),
        Err(NcmError::AuthRequired(_)) => Err((301, "需要重新登录".to_string())),
        Err(_) => Err((0, "网络连接失败".to_string())),
    }
}

/// The songs `ids`, in that order.
async fn songs_of(client: &ApiClient, ids: &[i64]) -> Vec<Song> {
    const PAGE: usize = 250;
    let mut found = HashMap::new();
    for page in ids.chunks(PAGE) {
        let asked = page.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        if let Ok(r) = client.song_detail(&Query::new().param("ids", &asked)).await {
            for song in convert::songs(&r.body["songs"], &r.body["privileges"]) {
                found.insert(song.id, song);
            }
        }
    }
    renumbered(ids.iter().filter_map(|id| found.remove(id)))
}

/// Namespaced scroll restore key for a detail view (`"{prefix}:{id}"`), or
/// empty when no valid id is open (which disables persistence in Bern).
fn scroll_key(prefix: &str, id: i64) -> String {
    if id > 0 {
        format!("{prefix}:{id}")
    } else {
        String::new()
    }
}

/// The header metadata of the open playlist `id`.
fn show_opened_meta(s: &mut State, id: i64, info: &Value, uid: i64) {
    s.opened = Some(convert::playlist(info));
    s.opened_scroll_key = scroll_key("playlist", id);
    s.opened_description = info["description"].as_str().unwrap_or("").trim().to_string();
    s.opened_owner_id = info["creator"]["userId"].as_i64().unwrap_or(0);
    s.opened_owner = info["creator"]["nickname"].as_str().unwrap_or("").to_string();
    s.opened_owner_avatar = convert::cover(info["creator"]["avatarUrl"].as_str().unwrap_or(""), 64);
    s.opened_meta = convert::playlist_meta(info);
    s.opened_owned = uid != 0 && info["creator"]["userId"].as_i64() == Some(uid);
    s.opened_is_default = s.default_playlist == id;
}

/// Number `songs` sequentially starting at `start` (`index` from `start`, `rank` from `start + 1`).
fn number_songs(songs: &mut [Song], start: usize) {
    for (offset, song) in songs.iter_mut().enumerate() {
        let index = (start + offset) as i64;
        song.index = index;
        song.rank = index + 1;
    }
}

/// The open playlist `id` showing `info` and its `songs`.
fn show_opened(s: &mut State, id: i64, info: &Value, mut songs: Vec<Song>, uid: i64) {
    show_opened_meta(s, id, info, uid);
    enji_kit::dress_all(&mut songs);
    arrange(&mut songs, &s.order, s.order_reversed);
    let len = songs.len() as i64;
    s.opened_songs = songs;
    s.opened_loading = false;
    s.opened_more = false;
    s.opened_loaded = len;
    s.opened_total = len;
}

/// Whether the currently playing song belongs to the open playlist (already
/// loaded into `opened_songs`, or present in its outline while streaming).
fn opened_has_current_in(s: &State, track_ids: &HashSet<i64>) -> bool {
    if s.current_id == 0 || s.opened.is_none() {
        return false;
    }
    s.opened_songs.iter().any(|song| song.id == s.current_id)
        || ((s.opened_loading || s.opened_more) && track_ids.contains(&s.current_id))
}

/// While streaming tracks in `Name` or `Artist` order, rows are re-sorted once
/// all batches arrive; defer jumping until that final arrangement finishes.
fn playlist_needs_final_sort(s: &State) -> bool {
    s.opened_more && matches!(s.order, SongOrder::Name | SongOrder::Artist)
}

/// Current row indices of every occurrence of `song_id` in `songs`.
fn playlist_match_indices(songs: &[Song], song_id: i64) -> Vec<i64> {
    songs.iter().filter(|song| song.id == song_id).map(|song| song.index).collect()
}

/// Pick the next matching row index after `previous`, wrapping to the first.
fn next_match_index(matches: &[i64], previous: Option<i64>) -> i64 {
    if let Some(prev) = previous
        && let Some(&next) = matches.iter().find(|&&idx| idx > prev)
    {
        return next;
    }
    matches[0]
}

/// Publish the successful file before a library scan can finish.
fn downloaded_copy(song: &mut Song, id: i64, url: &str) {
    if song.id == id && song.file.is_empty() {
        song.file = url.to_string();
        song.downloaded = true;
    }
}

fn panel_allowed(s: &State, panel: &Panel) -> bool {
    match panel {
        Panel::Lyrics => true,
        Panel::Comments => s.netease && s.comments_enabled,
        Panel::Details => s.netease && s.details_enabled,
    }
}

fn panel_result_current(s: &State, panel: &Panel, song: i64) -> bool {
    panel_allowed(s, panel) && song > 0 && s.current_id == song
}

fn panel_response_current(s: &State, panel: &Panel, song: i64, generation: u64, expected: u64) -> bool {
    generation == expected && panel_result_current(s, panel, song)
}

fn clear_panel(s: &mut State, panel: &Panel) {
    if &s.panel == panel {
        s.panel = Panel::Lyrics;
        s.panel_open = false;
    }
    match panel {
        Panel::Comments => {
            s.comments.clear();
            s.comments_total = 0;
            s.comments_more = false;
            s.comments_loading = false;
        }
        Panel::Details => {
            s.details = None;
            s.details_loading = false;
        }
        Panel::Lyrics => {}
    }
}

/// What is downloading as the lists show it, and how far the playing song is.
fn downloads_changed(s: &mut State) {
    s.has_downloads = !s.downloads.is_empty();
    let current = s.downloads.iter().find(|download| download.id == s.current_id);
    s.current_downloading = current.is_some();
    s.current_download = current.map_or(0.0, |download| download.progress);
}

fn library_playlist(one: &Value, uid: i64, watch: bool) -> Option<Playlist> {
    let owned = one["creator"]["userId"].as_i64().or_else(|| one["userId"].as_i64()) == Some(uid);
    if watch && !owned { return None; }
    let mut list = convert::playlist(one);
    list.owned = owned;
    list.liked = one["specialType"].as_i64() == Some(5);
    if watch {
        list.detail = one["trackCount"].as_i64().map(|n| format!("{n} 首")).unwrap_or_default();
    }
    Some(list)
}

#[test]
fn watch_keeps_only_personal_lists() {
    let mut list = json!({"userId": 42, "specialType": 5, "trackCount": 59});
    let liked = library_playlist(&list, 42, true).unwrap();
    assert!(liked.owned && liked.liked);
    assert_eq!(liked.detail, "59 首");
    list["creator"] = json!({"userId": 8});
    assert!(library_playlist(&list, 42, true).is_none());
    assert!(!library_playlist(&list, 42, false).unwrap().owned);
    list["specialType"] = json!(0);
    assert!(!library_playlist(&list, 8, true).unwrap().liked);
}

fn sort_playlists(s: &mut State) {
    s.liked_list = s.mine.iter().find(|list| list.liked && list.owned).cloned();
    s.created = s.mine.iter().filter(|list| list.owned && !list.liked).cloned().collect();
    s.collected = s.mine.iter().filter(|list| !list.owned).cloned().collect();
    s.has_created = !s.created.is_empty();
    s.has_collected = !s.collected.is_empty();
}

/// `songs` in `order` (or the reverse of it when `reversed`), numbered
/// again: as the list itself has them, the most played first, by title,
/// by singer, or the latest added first. Ties keep the list's own order.
fn arrange(songs: &mut [Song], order: &SongOrder, reversed: bool) {
    let key = |text: &str| text.to_lowercase();
    match order {
        SongOrder::Default => songs.sort_by_key(|song| song.place),
        SongOrder::Plays => songs.sort_by(|a, b| b.plays.cmp(&a.plays).then(a.place.cmp(&b.place))),
        SongOrder::Name => songs.sort_by_cached_key(|song| (key(&song.name), song.place)),
        SongOrder::Artist => songs.sort_by_cached_key(|song| (key(&song.artists), key(&song.name), song.place)),
        SongOrder::Added => songs.sort_by(|a, b| b.added.cmp(&a.added).then(a.place.cmp(&b.place))),
    }
    if reversed {
        songs.reverse();
    }
    for (i, song) in songs.iter_mut().enumerate() {
        song.index = i as i64;
        song.rank = i as i64 + 1;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn watch_remote_toggle_uses_the_pause_published_by_an_interruption() {
        use bern::now_playing::Command::*;
        use crate::watch_session::{Event, Recovery};
        let mut recovery = Recovery::default();
        let command = super::watch_remote_command(Toggle, || {
            assert!(!recovery.observe(7, true, &[Event::Began], true, super::Instant::now()));
            true
        });
        assert!(command == Play);
        assert!(recovery.defer_play(7));
        assert!(super::watch_remote_command(Toggle, || false) == Pause);
        for command in [Play, Pause] {
            let mut synced = false;
            let resolved = super::watch_remote_command(command, || {
                synced = true;
                true
            });
            assert!(resolved == command);
            assert!(synced);
        }
        assert!(super::watch_remote_command(Next, || panic!()) == Next);
    }

    #[test]
    fn watch_quality_survives_restart_and_uses_a_distinct_source() {
        use super::{Quality::*, audio_cache, initial_state, settings_value, state_from_settings};
        let mut state = initial_state();
        state.watch_auto_quality = true;
        assert!(state_from_settings(&settings_value(&state)).watch_auto_quality);
        state.watch_auto_quality = false;
        for (quality, level) in [
            (Standard, "standard"), (Higher, "higher"), (Exhigh, "exhigh"),
            (Lossless, "lossless"), (Hires, "hires"),
        ] {
            state.quality = quality;
            let restored = state_from_settings(&settings_value(&state));
            assert_eq!(restored.quality, state.quality);
            assert!(!restored.watch_auto_quality);
            assert_eq!(audio_cache::quality_tag(&restored.quality), level);
            assert_eq!(audio_cache::cache_key(100, &restored.quality), format!("s100_{level}"));
        }
    }

    #[test]
    fn current_and_next_lyrics_keep_their_own_readings_and_clear_at_the_end() {
        let row = |key, text: &str, ruby: &str| super::LyricLine {
            key, time: key as f64, text: text.into(), translation: "translation".into(),
            translated: true, current: false, word_path: "0 0 1 2".into(),
            ruby: ruby.into(), blur: 0.0,
        };
        let mut state = super::initial_state();
        state.lyrics = vec![
            row(1, "今日", r#"[[0,2,"きょう"]]"#),
            row(2, " ", ""),
            row(3, "東京", r#"[[0,2,"とうきょう"]]"#),
        ];
        state.line = 1;
        super::sung(&mut state);
        assert_eq!(state.lyric_now, "今日");
        assert_eq!(state.lyric_now_translation, "translation");
        assert_eq!(state.lyric_now_path, "0 0 1 2");
        assert_eq!(state.lyric_now_ruby, r#"[[0,2,"きょう"]]"#);
        assert_eq!(state.lyric_next, "東京");
        assert_eq!(state.lyric_next_ruby, r#"[[0,2,"とうきょう"]]"#);
        state.line = 3;
        super::sung(&mut state);
        assert_eq!(state.lyric_now_ruby, r#"[[0,2,"とうきょう"]]"#);
        assert!(state.lyric_next.is_empty());
        assert!(state.lyric_next_ruby.is_empty());
        state.lyrics.clear();
        super::sung(&mut state);
        assert!(state.lyric_now.is_empty());
        assert!(state.lyric_now_ruby.is_empty());
        assert!(state.lyric_now_path.is_empty());
    }

    use super::{grouped, listen_years, medals_of, profile_of, report_address, secure, top_songs};
    use serde_json::{json, Value};
    #[test]
    fn the_profile_reads_what_netease_says_of_the_account() {
        let detail = json!({
            "level": 9,
            "listenSongs": 1991,
            "createDays": 2600,
            "profile": { "signature": " 你好 ", "follows": 12, "followeds": 34 },
        });
        let level = json!({ "data": { "nowPlayCount": 991, "nextPlayCount": 2000, "progress": 0.4955 } });
        let counts = json!({ "createdPlaylistCount": 7, "subPlaylistCount": 10, "artistCount": 45 });
        let vip = json!({ "data": { "redVipLevel": 7, "redVipLevelIcon": "http://p.net/v.png", "associator": { "expireTime": 1_794_412_799_000_i64 } } });
        let profile = profile_of(7, &detail, 11_372_490, &level, &counts, &vip);
        assert_eq!(profile.signature, "你好");
        assert_eq!((profile.level, profile.songs.as_str(), profile.years.as_str()), (9, "1,991", "7.1"));
        assert_eq!((profile.follows.as_str(), profile.fans.as_str()), ("12", "34"));
        assert_eq!(profile.hours, "3,159");
        assert_eq!((profile.level_songs.as_str(), profile.level_goal.as_str()), ("991", "2,000"));
        assert_eq!(profile.vip_badge.url, "https://p.net/v.png");
        assert!(profile.vip_until.starts_with("2026."));
        // Without a membership there is no badge and no date.
        let none = profile_of(7, &detail, 0, &Value::Null, &Value::Null, &Value::Null);
        assert_eq!((none.vip_badge.url.as_str(), none.vip_until.as_str()), ("", ""));
    }

    #[test]
    fn numbers_read_in_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn years_come_from_the_listening_and_the_reports() {
        let report = json!({ "data": { "yearItems": [
            { "year": 2024, "playDuration": 7200 },
            { "year": 2025, "playDuration": 3600 },
        ] } });
        let years = listen_years(&report, &[2026, 2025]);
        let names: Vec<&str> = years.iter().map(|year| year.name.as_str()).collect();
        assert_eq!(names, ["2026", "2025", "2024"]);
        assert_eq!(years[1].hours, "1");
        assert_eq!(years[1].share, 0.5);
        assert_eq!(years[2].share, 1.0);
        assert_eq!(years.iter().map(|year| year.has_report).collect::<Vec<_>>(), [true, true, false]);
        // Nothing read at all is no years, not a fault.
        assert!(listen_years(&Value::Null, &[]).is_empty());
    }

    #[test]
    fn the_ranking_keeps_how_often_each_song_played() {
        let records: Vec<Value> = (0..20).map(|n| json!({ "playCount": 100 - n, "song": { "id": n + 1, "name": "a" } })).collect();
        let songs = top_songs(&Value::Array(records));
        assert_eq!(songs.len(), super::TOP_SONGS);
        assert_eq!((songs[0].id, songs[0].plays), (1, 100));
        assert!(top_songs(&Value::Null).is_empty());
    }

    #[test]
    fn medals_without_a_picture_are_left_out() {
        let medals = json!({ "data": { "obtainMedals": [
            { "medalName": "a", "medalPicUrl": "http://p.net/a.png" },
            { "medalName": "b" },
        ] } });
        let found = medals_of(&medals);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].picture.url, "https://p.net/a.png");
        assert_eq!(secure("https://p.net/a.png"), "https://p.net/a.png");
    }

    #[test]
    fn a_report_has_its_year_in_the_address() {
        assert_eq!(report_address(2026), "https://y.music.163.com/st/year2026/?full_screen=true");
    }

    use super::{SongOrder, arrange};
    use bern::media::MediaSource;
    use enji_protocol::enji::Song;

    pub(super) fn song(place: i64, name: &str, artists: &str, plays: i64, added: i64) -> Song {
        Song {
            id: place + 1,
            index: place,
            rank: place + 1,
            name: name.into(),
            artists: artists.into(),
            album: String::new(),
            cover: MediaSource::new(""),
            artwork: MediaSource::new(""),
            seconds: 0.0,
            duration: String::new(),
            unavailable: false,
            album_id: 0,
            artist_id: 0,
            file: String::new(),
            downloaded: false,
            plays,
            added,
            place,
        }
    }

    #[test]
    fn panel_features_default_on_and_keep_independent_preferences() {
        let defaults = super::state_from_settings(&json!({}));
        assert!(defaults.comments_enabled && defaults.details_enabled && defaults.bern_credit);
        let kept = super::state_from_settings(&json!({"comments_enabled": false, "details_enabled": true, "bern_credit": false}));
        assert!(!kept.comments_enabled && kept.details_enabled && !kept.bern_credit);
        let kept = super::state_from_settings(&json!({"comments_enabled": true, "details_enabled": false}));
        assert!(kept.comments_enabled && !kept.details_enabled);
        for comments in [false, true] {
            for details in [false, true] {
                let mut state = super::state_from_settings(&json!({}));
                state.comments_enabled = comments;
                state.details_enabled = details;
                let restored = super::state_from_settings(&super::settings_value(&state));
                assert_eq!((restored.comments_enabled, restored.details_enabled), (comments, details));
            }
        }
    }

    #[test]
    fn disabling_a_panel_closes_it_and_invalidates_its_results() {
        use super::{Panel, clear_panel, panel_allowed, panel_response_current};
        let mut state = super::state_from_settings(&json!({}));
        state.current_id = 42;
        state.panel = Panel::Comments;
        state.panel_open = true;
        state.comments_loading = true;
        state.comments_more = true;
        state.comments_total = 30;
        assert!(panel_response_current(&state, &Panel::Comments, 42, 1, 1));
        state.comments_enabled = false;
        clear_panel(&mut state, &Panel::Comments);
        assert_eq!(state.panel, Panel::Lyrics);
        assert!(!state.panel_open && !state.comments_loading && !state.comments_more);
        assert_eq!(state.comments_total, 0);
        assert!(!panel_allowed(&state, &Panel::Comments));
        assert!(panel_allowed(&state, &Panel::Details));
        assert!(!panel_response_current(&state, &Panel::Comments, 42, 1, 1));
        state.comments_enabled = true;
        assert!(!panel_response_current(&state, &Panel::Comments, 42, 1, 2));
        assert!(!panel_response_current(&state, &Panel::Comments, 41, 2, 2));
        assert!(panel_response_current(&state, &Panel::Comments, 42, 2, 2));
        state.panel = Panel::Details;
        state.details_loading = true;
        state.details_enabled = false;
        clear_panel(&mut state, &Panel::Details);
        assert_eq!(state.panel, Panel::Lyrics);
        assert!(!state.details_loading);
        assert!(!panel_allowed(&state, &Panel::Details));
    }

    #[test]
    fn only_successful_downloads_mark_the_matching_remote_song() {
        let mut track = song(0, "a", "artist", 0, 0);
        super::downloaded_copy(&mut track, 2, "file:///downloads/other.flac");
        assert!(!track.downloaded && track.file.is_empty());
        super::downloaded_copy(&mut track, 1, "file:///downloads/a.flac");
        assert!(track.downloaded);
        assert_eq!(track.file, "file:///downloads/a.flac");
        let mut imported = song(0, "a", "artist", 0, 0);
        imported.file = "file:///music/a.flac".into();
        super::downloaded_copy(&mut imported, 1, "file:///downloads/a.flac");
        assert!(!imported.downloaded);
        assert_eq!(imported.file, "file:///music/a.flac");
        let mut state = super::state_from_settings(&json!({}));
        state.current_id = 1;
        state.current = Some(song(0, "a", "artist", 0, 0));
        state.downloads.push(super::Download { id: 1, name: "a".into(), artists: "artist".into(), progress: 1.0 });
        super::downloads_changed(&mut state);
        assert!(state.current_downloading);
        assert!(!state.current.as_ref().unwrap().downloaded, "100 percent is not successful completion");
        state.downloads.clear();
        super::downloads_changed(&mut state);
        assert!(!state.current_downloading && state.current_download == 0.0);
    }

    #[test]
    fn songs_order_by_plays_title_singer_and_date_then_back() {
        let mut songs = vec![
            song(0, "b", "Zed", 1, 300),
            song(1, "A", "amy", 7, 100),
            song(2, "c", "Amy", 7, 200),
        ];
        let names = |songs: &[Song]| songs.iter().map(|song| song.name.clone()).collect::<Vec<_>>();
        arrange(&mut songs, &SongOrder::Plays, false);
        assert_eq!(names(&songs), ["A", "c", "b"], "ties keep the list's order");
        assert_eq!(songs.iter().map(|song| song.index).collect::<Vec<_>>(), [0, 1, 2]);
        arrange(&mut songs, &SongOrder::Plays, true);
        assert_eq!(names(&songs), ["b", "c", "A"]);
        assert_eq!(songs.iter().map(|song| (song.index, song.rank)).collect::<Vec<_>>(), [(0, 1), (1, 2), (2, 3)]);
        arrange(&mut songs, &SongOrder::Name, false);
        assert_eq!(names(&songs), ["A", "b", "c"], "case does not count");
        arrange(&mut songs, &SongOrder::Name, true);
        assert_eq!(names(&songs), ["c", "b", "A"]);
        arrange(&mut songs, &SongOrder::Artist, false);
        assert_eq!(names(&songs), ["A", "c", "b"]);
        arrange(&mut songs, &SongOrder::Artist, true);
        assert_eq!(names(&songs), ["b", "c", "A"]);
        arrange(&mut songs, &SongOrder::Added, false);
        assert_eq!(names(&songs), ["b", "c", "A"], "the latest first");
        arrange(&mut songs, &SongOrder::Added, true);
        assert_eq!(names(&songs), ["A", "c", "b"], "the earliest first");
        arrange(&mut songs, &SongOrder::Default, true);
        assert_eq!(names(&songs), ["c", "A", "b"]);
        arrange(&mut songs, &SongOrder::Default, false);
        assert_eq!(names(&songs), ["b", "A", "c"]);
        assert_eq!(songs[2].rank, 3);

        let defaults = super::state_from_settings(&json!({}));
        assert!(!defaults.order_reversed);
        let mut state = defaults;
        state.order = SongOrder::Added;
        state.order_reversed = true;
        let restored = super::state_from_settings(&super::settings_value(&state));
        assert_eq!(restored.order, SongOrder::Added);
        assert!(restored.order_reversed);
    }

    #[test]
    fn web_ui_port_parses_valid_and_rejects_invalid_values() {
        assert_eq!(super::parse_web_ui_port(""), Ok((0, String::new())));
        assert_eq!(super::parse_web_ui_port("   "), Ok((0, String::new())));
        assert_eq!(super::parse_web_ui_port("0"), Ok((0, "0".into())));
        assert_eq!(super::parse_web_ui_port(" 000 "), Ok((0, "0".into())));
        assert_eq!(super::parse_web_ui_port("8787"), Ok((8787, "8787".into())));
        assert_eq!(super::parse_web_ui_port(" 08787 "), Ok((8787, "8787".into())));
        assert_eq!(super::parse_web_ui_port("65535"), Ok((65535, "65535".into())));
        assert!(super::parse_web_ui_port("65536").is_err());
        assert!(super::parse_web_ui_port("-1").is_err());
        assert!(super::parse_web_ui_port("+8787").is_err());
        assert!(super::parse_web_ui_port("abc").is_err());
    }

    #[test]
    fn web_ui_settings_default_and_roundtrip() {
        let defaults = super::state_from_settings(&json!({}));
        assert!(!defaults.web_ui_available);
        assert!(!defaults.web_ui_enabled);
        assert_eq!(defaults.web_ui_port, "8787");
        assert!(!defaults.web_ui_running);
        assert!(defaults.web_ui_local_url.is_empty());
        assert!(defaults.web_ui_lan_url.is_empty());
        assert!(!defaults.web_ui_can_open);
        assert!(defaults.web_ui_error.is_empty());

        let mut state = defaults;
        state.web_ui_enabled = true;
        state.web_ui_port = "9090".into();
        let restored = super::state_from_settings(&super::settings_value(&state));
        assert!(restored.web_ui_enabled);
        assert_eq!(restored.web_ui_port, "9090");

        state.web_ui_port = String::new();
        let restored_auto = super::state_from_settings(&super::settings_value(&state));
        assert_eq!(restored_auto.web_ui_port, "");
    }
}

#[cfg(test)]
mod song_url_tests {
    use super::retried;
    use ncm_api_rs::NcmError;
    use std::{cell::Cell, time::Duration};

    const WAITS: [Duration; 3] = [Duration::ZERO; 3];

    fn refused() -> NcmError {
        NcmError::InvalidParam("Unknown error".into())
    }

    #[tokio::test]
    async fn a_refusal_is_tried_again_until_it_passes() {
        let calls = Cell::new(0);
        let answer = retried(&WAITS, || {
            calls.set(calls.get() + 1);
            let call = calls.get();
            async move { if call < 3 { Err(refused()) } else { Ok(call) } }
        })
        .await;
        assert_eq!(answer.unwrap(), 3);
    }

    #[tokio::test]
    async fn a_refusal_that_lasts_comes_back_after_every_try() {
        let calls = Cell::new(0);
        let answer: Result<(), _> = retried(&WAITS, || {
            calls.set(calls.get() + 1);
            async { Err(refused()) }
        })
        .await;
        assert!(matches!(answer, Err(NcmError::InvalidParam(_))));
        assert_eq!(calls.get(), WAITS.len() + 1);
    }

    #[tokio::test]
    async fn other_failures_are_not_tried_again() {
        let calls = Cell::new(0);
        let answer: Result<(), _> = retried(&WAITS, || {
            calls.set(calls.get() + 1);
            async { Err(NcmError::Timeout("slow".into())) }
        })
        .await;
        assert!(matches!(answer, Err(NcmError::Timeout(_))));
        assert_eq!(calls.get(), 1);
    }
}

#[cfg(test)]
mod detail_stack_tests {
    use super::DetailStacks;
    use enji_protocol::enji::Detail;

    #[test]
    fn opening_overlay_from_subpage_starts_clean_and_keeps_base() {
        let mut stacks = DetailStacks::default();
        stacks.push(Detail::Playlist, 10);
        assert_eq!(stacks.base_detail(), Detail::Playlist);
        assert_eq!(stacks.overlay_detail(), Detail::Page);

        assert!(stacks.set_overlay(true));
        assert_eq!(stacks.base_detail(), Detail::Playlist);
        assert_eq!(stacks.overlay_detail(), Detail::Page);
        assert_eq!(stacks.active_top(), Some((Detail::Playlist, 10)));

        // Extra back while overlay has no detail does not pop the base subpage.
        assert!(!stacks.pop());
        assert_eq!(stacks.base_detail(), Detail::Playlist);
        assert_eq!(stacks.active_top(), Some((Detail::Playlist, 10)));

        assert!(stacks.set_overlay(false));
        assert_eq!(stacks.base_detail(), Detail::Playlist);
        assert_eq!(stacks.overlay_detail(), Detail::Page);
    }

    #[test]
    fn overlay_can_open_even_the_same_detail_and_pop_back_to_search() {
        let mut stacks = DetailStacks::default();
        stacks.push(Detail::Playlist, 10);
        assert!(stacks.set_overlay(true));

        stacks.push(Detail::Playlist, 10);
        assert_eq!(stacks.overlay_detail(), Detail::Playlist);
        assert_eq!(stacks.active_top(), Some((Detail::Playlist, 10)));

        stacks.push(Detail::Artist, 20);
        assert_eq!(stacks.overlay_detail(), Detail::Artist);
        assert_eq!(stacks.active_top(), Some((Detail::Artist, 20)));

        assert!(stacks.pop());
        assert_eq!(stacks.overlay_detail(), Detail::Playlist);
        assert_eq!(stacks.active_top(), Some((Detail::Playlist, 10)));

        assert!(stacks.pop());
        assert_eq!(stacks.overlay_detail(), Detail::Page);
        assert_eq!(stacks.base_detail(), Detail::Playlist);
        assert_eq!(stacks.active_top(), Some((Detail::Playlist, 10)));
    }

    #[test]
    fn closing_overlay_clears_overlay_details_and_keeps_base() {
        let mut stacks = DetailStacks::default();
        stacks.push(Detail::Album, 1);
        assert!(stacks.set_overlay(true));
        stacks.push(Detail::Playlist, 2);
        assert_eq!(stacks.active_top(), Some((Detail::Playlist, 2)));

        assert!(stacks.set_overlay(false));
        assert_eq!(stacks.overlay_detail(), Detail::Page);
        assert_eq!(stacks.base_detail(), Detail::Album);
        assert_eq!(stacks.active_top(), Some((Detail::Album, 1)));
    }

    #[test]
    fn remove_kind_strips_from_both_stacks() {
        let mut stacks = DetailStacks::default();
        stacks.push(Detail::Account, 7);
        assert!(stacks.set_overlay(true));
        stacks.push(Detail::Account, 7);

        stacks.remove_kind(&Detail::Account);
        assert_eq!(stacks.base_detail(), Detail::Page);
        assert_eq!(stacks.overlay_detail(), Detail::Page);
        assert_eq!(stacks.active_top(), None);
    }
}

#[cfg(test)]
mod heart_mode_settings_tests {
    use super::{settings_value, state_from_settings};
    use enji_protocol::enji::PlayMode;
    use serde_json::json;

    #[test]
    fn heart_mode_survives_settings_roundtrip() {
        let state = state_from_settings(&json!({
            "netease": true,
            "heart_mode": true,
            "mode": "Heart",
        }));
        assert_eq!(state.mode, PlayMode::Heart);

        let saved = settings_value(&state);
        assert_eq!(saved["mode"], "Heart");

        let restored = state_from_settings(&saved);
        assert_eq!(restored.mode, PlayMode::Heart);
    }

    #[test]
    fn heart_mode_falls_back_when_feature_or_netease_is_off() {
        let feature_off = state_from_settings(&json!({
            "netease": true,
            "heart_mode": false,
            "mode": "Heart",
        }));
        assert_eq!(feature_off.mode, PlayMode::RepeatAll);

        let netease_off = state_from_settings(&json!({
            "netease": false,
            "heart_mode": true,
            "mode": "Heart",
        }));
        assert_eq!(netease_off.mode, PlayMode::RepeatAll);
    }
}

#[cfg(test)]
mod mini_window_tests {
    use super::{settings_value, state_from_settings, sync_mini_derived};
    use enji_protocol::enji::{Appearance, DesktopLyricEffect, MiniWindowTheme, Song};
    use serde_json::json;

    #[test]
    fn mini_window_settings_defaults_and_roundtrip() {
        let defaults = state_from_settings(&json!({}));
        assert!(!defaults.mini_window);
        assert!(defaults.mini_window_blur);
        assert_eq!(defaults.mini_window_theme, MiniWindowTheme::Follow);
        assert_eq!(defaults.mini_window_lyric_effect, DesktopLyricEffect::Shadow);
        assert_eq!(defaults.mini_height, 48.0);
        assert_eq!(defaults.mini_backdrop, "acrylic");
        assert_eq!(defaults.mini_appearance, "system");
        assert_eq!(defaults.mini_lyric_effect_name, "shadow");
        assert_eq!(defaults.mini_lyric_text, "Enji Music");

        let mut custom = state_from_settings(&json!({
            "appearance": "Dark",
            "mini_window_blur": false,
            "mini_window_theme": "Light",
            "mini_window_lyric_effect": "Outline",
        }));
        custom.mini_window = true;
        assert_eq!(custom.mini_backdrop, "solid");
        assert_eq!(custom.mini_appearance, "light");
        assert_eq!(custom.mini_lyric_effect_name, "outline");

        let saved = settings_value(&custom);
        let restored = state_from_settings(&saved);
        // Window open state is intentionally not persisted across launches.
        assert!(!restored.mini_window);
        assert!(!restored.mini_window_blur);
        assert_eq!(restored.mini_window_theme, MiniWindowTheme::Light);
        assert_eq!(restored.mini_window_lyric_effect, DesktopLyricEffect::Outline);
    }

    #[test]
    fn mini_window_derived_height_appearance_lyrics_and_queue() {
        let mut s = state_from_settings(&json!({}));
        s.appearance = Appearance::Dark;
        s.mini_window_theme = MiniWindowTheme::Follow;
        s.mini_volume_open = true;
        sync_mini_derived(&mut s);
        assert_eq!(s.mini_height, 82.0);
        assert_eq!(s.mini_appearance, "dark");

        s.mini_playlist_open = true;
        sync_mini_derived(&mut s);
        assert_eq!(s.mini_height, 382.0);

        s.mini_volume_open = false;
        sync_mini_derived(&mut s);
        assert_eq!(s.mini_height, 348.0);

        // Lyric size & opacity mapping from desktop_style.
        s.desktop_style.primary_size = 10.0;
        s.desktop_style.opacity = 10.0;
        sync_mini_derived(&mut s);
        assert!((s.mini_lyric_size - 11.5).abs() < 1e-6);
        assert!((s.mini_lyric_opacity - 0.35).abs() < 1e-6);

        s.desktop_style.primary_size = 72.0;
        s.desktop_style.opacity = 100.0;
        sync_mini_derived(&mut s);
        assert!((s.mini_lyric_size - 15.5).abs() < 1e-6);
        assert!((s.mini_lyric_opacity - 1.0).abs() < 1e-6);

        // Fallback chain: lyric_now -> title -> "Enji Music".
        let make_song = |index: i64, name: &str| Song {
            id: index + 1,
            index,
            rank: index + 1,
            name: name.into(),
            artists: "Artist".into(),
            album: String::new(),
            cover: bern::media::MediaSource::new(""),
            artwork: bern::media::MediaSource::new(""),
            seconds: 180.0,
            duration: "3:00".into(),
            unavailable: false,
            album_id: 0,
            artist_id: 0,
            file: String::new(),
            plays: 0,
            added: 0,
            place: index,
            downloaded: false,
        };
        s.queue = vec![make_song(0, "First"), make_song(1, "Second")];
        s.queue_at = 1;
        s.current = Some(s.queue[1].clone());
        sync_mini_derived(&mut s);
        assert_eq!(s.mini_lyric_text, "Second");
        assert!(s.mini_has_queue);
        assert_eq!(s.mini_queue.len(), 2);
        assert!(!s.mini_queue[0].alt);
        assert!(!s.mini_queue[0].current);
        assert!(s.mini_queue[1].alt);
        assert!(s.mini_queue[1].current);

        s.lyric_now = "  Active lyric line  ".into();
        sync_mini_derived(&mut s);
        assert_eq!(s.mini_lyric_text, "Active lyric line");
    }
}

#[cfg(test)]
mod font_settings_tests {
    use super::{settings_value, state_from_settings};
    use serde_json::json;

    #[test]
    fn font_settings_persist_and_restore() {
        let defaults = state_from_settings(&json!({}));
        assert!(defaults.ui_font.is_empty());
        assert!(defaults.lyric_font.is_empty());
        assert!(defaults.track_font.is_empty());
        assert!(!defaults.has_custom_fonts);
        assert!(defaults.custom_fonts.is_empty());

        let custom = state_from_settings(&json!({
            "ui_font": "Inter",
            "lyric_font": "LXGW WenKai",
            "track_font": "Noto Serif SC",
            "custom_fonts": [
                { "file": "wenkai.ttf", "families": ["LXGW WenKai"] }
            ]
        }));
        assert_eq!(custom.ui_font, "Inter");
        assert_eq!(custom.lyric_font, "LXGW WenKai");
        assert_eq!(custom.track_font, "Noto Serif SC");
        assert!(custom.has_custom_fonts);
        assert_eq!(custom.custom_fonts.len(), 1);
        assert_eq!(custom.custom_fonts[0].file, "wenkai.ttf");
        assert_eq!(custom.custom_fonts[0].family, "LXGW WenKai");

        let saved = settings_value(&custom);
        let restored = state_from_settings(&saved);
        assert_eq!(restored.ui_font, "Inter");
        assert_eq!(restored.lyric_font, "LXGW WenKai");
        assert_eq!(restored.track_font, "Noto Serif SC");
        assert_eq!(restored.custom_fonts, custom.custom_fonts);
    }

    #[test]
    fn playlist_locate_helpers_cover_streaming_duplicates_and_sorting() {
        use super::{
            HashSet, MediaSource, Playlist, SongOrder, next_match_index, opened_has_current_in,
            playlist_match_indices, playlist_needs_final_sort, tests::song,
        };
        let mut state = super::state_from_settings(&json!({}));
        let empty = HashSet::new();
        assert!(!opened_has_current_in(&state, &empty));

        state.opened = Some(Playlist {
            id: 100,
            name: "Liked".into(),
            cover: MediaSource::new(""),
            detail: String::new(),
            owned: true,
            liked: true,
        });
        state.current_id = 42;
        state.opened_loading = true;
        let outline: HashSet<i64> = [10, 42, 99].into_iter().collect();
        assert!(opened_has_current_in(&state, &outline), "outline hits before first screen arrives");

        state.opened_loading = false;
        state.opened_more = true;
        assert!(opened_has_current_in(&state, &outline), "outline hits while remaining batches stream");
        state.order = SongOrder::Default;
        assert!(!playlist_needs_final_sort(&state));
        state.order = SongOrder::Name;
        assert!(playlist_needs_final_sort(&state), "name order waits until final arrange");
        state.order = SongOrder::Artist;
        assert!(playlist_needs_final_sort(&state), "artist order waits until final arrange");

        state.opened_more = false;
        assert!(!opened_has_current_in(&state, &outline), "finished load relies on opened_songs");

        let mut dup_a = song(0, "a", "x", 0, 0);
        dup_a.id = 42;
        dup_a.index = 2;
        let mut other = song(1, "b", "y", 0, 0);
        other.id = 99;
        other.index = 5;
        let mut dup_b = song(2, "a", "x", 0, 0);
        dup_b.id = 42;
        dup_b.index = 9;
        state.opened_songs = vec![dup_a, other, dup_b];
        assert!(opened_has_current_in(&state, &empty));

        let matches = playlist_match_indices(&state.opened_songs, 42);
        assert_eq!(matches, vec![2, 9]);
        assert_eq!(next_match_index(&matches, None), 2);
        assert_eq!(next_match_index(&matches, Some(2)), 9);
        assert_eq!(next_match_index(&matches, Some(9)), 2, "wraps back to the first match");
    }

    #[test]
    fn lyric_display_settings_round_trip_and_step_within_bounds() {
        use super::{
            lyric_metrics, settings_value, state_from_settings, step_lyric_size, LyricAlign,
            LyricSize,
        };
        let defaults = state_from_settings(&json!({}));
        assert_eq!(defaults.lyric_size, LyricSize::Standard);
        assert_eq!(defaults.lyric_align, LyricAlign::Leading);
        assert_eq!(defaults.lyric_metrics.desktop_current, 32);
        assert_eq!(defaults.lyric_metrics.compact_current, 26);

        assert_eq!(step_lyric_size(&LyricSize::ExtraSmall, false), LyricSize::ExtraSmall);
        assert_eq!(step_lyric_size(&LyricSize::ExtraSmall, true), LyricSize::Small);
        assert_eq!(step_lyric_size(&LyricSize::Standard, true), LyricSize::Large);
        assert_eq!(step_lyric_size(&LyricSize::ExtraLarge, true), LyricSize::ExtraLarge);
        assert_eq!(step_lyric_size(&LyricSize::ExtraLarge, false), LyricSize::Large);

        let mut custom = defaults;
        custom.lyric_size = LyricSize::Large;
        custom.lyric_align = LyricAlign::Center;
        custom.lyric_metrics = lyric_metrics(&custom.lyric_size);
        let saved = settings_value(&custom);
        let restored = state_from_settings(&saved);
        assert_eq!(restored.lyric_size, LyricSize::Large);
        assert_eq!(restored.lyric_align, LyricAlign::Center);
        assert_eq!(restored.lyric_metrics.desktop_current, 37);
        assert_eq!(restored.lyric_metrics.padding_y, 11);
    }
}
