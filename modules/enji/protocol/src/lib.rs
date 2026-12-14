//! The protocol of Enji Music: what the interface shows, and the commands
//! that change it. The interface and the command line use the same commands.

#[bern::protocol(namespace = "enji", version = 1)]
pub mod enji {
    use bern::prelude::*;

    /// A song in a list, and its place there, to play the list from it.
    #[value]
    pub struct Song {
        pub id: i64,
        pub index: i64,
        /// Its number in the list, from 1.
        pub rank: i64,
        #[content]
        pub name: String,
        #[content]
        pub artists: String,
        #[content]
        pub album: String,
        pub cover: MediaSource,
        /// The cover large and sharp, for the playing song.
        pub artwork: MediaSource,
        /// Length in seconds.
        pub seconds: f64,
        #[content]
        pub duration: String,
        /// Grey on NetEase: there is no right to play it.
        pub unavailable: bool,
        pub album_id: i64,
        pub artist_id: i64,
        /// The URL of the file on this device for a song from a local
        /// folder; empty for a song only on NetEase.
        pub file: String,
        /// How many times it was played: here, or on NetEase where its own
        /// count is higher.
        pub plays: i64,
        /// When it went into the list it is in (a playlist, the local
        /// folders), in milliseconds since 1970; 0 when not known.
        pub added: i64,
        /// Its place in its list as the list itself orders it, from 0.
        pub place: i64,
        /// Enji downloaded it: its file is in the downloads folder.
        pub downloaded: bool,
    }

    /// An album: its cover, and its singer and year.
    #[value]
    pub struct Album {
        pub id: i64,
        #[content]
        pub name: String,
        pub cover: MediaSource,
        #[content]
        pub detail: String,
        pub artist_id: i64,
    }

    /// A singer, with how many songs and albums.
    #[value]
    pub struct Artist {
        pub id: i64,
        #[content]
        pub name: String,
        pub picture: MediaSource,
        #[content]
        pub detail: String,
    }

    /// A NetEase user, with their picture and signature.
    #[value]
    pub struct User {
        pub id: i64,
        #[content]
        pub nickname: String,
        pub avatar: MediaSource,
        #[content]
        pub signature: String,
    }

    /// What shows over the page: a playlist, an album, a singer or a user
    /// opened from it, the last opened on top.
    #[value]
    pub enum Detail {
        #[label(tr! { "zh-Hans" => "页面", "en" => "Page" })]
        Page,
        #[label(tr! { "zh-Hans" => "歌单", "en" => "Playlist" })]
        Playlist,
        #[label(tr! { "zh-Hans" => "专辑", "en" => "Album" })]
        Album,
        #[label(tr! { "zh-Hans" => "歌手", "en" => "Artist" })]
        Artist,
        #[label(tr! { "zh-Hans" => "账号", "en" => "Account" })]
        Account,
        #[label(tr! { "zh-Hans" => "用户", "en" => "User" })]
        User,
    }

    /// A folder whose music is in the local library.
    #[value]
    pub struct Folder {
        pub key: i64,
        /// Where it is on this device; empty for a folder the system holds,
        /// such as one from Android's picker.
        #[content]
        pub path: String,
        #[content]
        pub name: String,
        pub count: i64,
    }

    /// A song played, when it was last, and how many times.
    #[value]
    pub struct Played {
        pub key: i64,
        pub song: Song,
        #[content]
        pub when: String,
        pub plays: i64,
    }

    /// A comment on the playing song.
    #[value]
    pub struct Comment {
        pub id: i64,
        #[content]
        pub user: String,
        pub avatar: MediaSource,
        #[content]
        pub content: String,
        /// How many liked it, short, as `1.2万`.
        #[content]
        pub likes: String,
        #[content]
        pub time: String,
    }

    /// About the playing song: its album and its singer.
    #[value]
    pub struct Details {
        #[content]
        pub album: String,
        pub album_cover: MediaSource,
        #[content]
        pub released: String,
        #[content]
        pub company: String,
        #[content]
        pub album_description: String,
        #[content]
        pub artist: String,
        pub artist_picture: MediaSource,
        #[content]
        pub artist_description: String,
    }

    /// What follows a song: the list again, the same song, or the list in
    /// a shuffled order.
    #[value]
    pub enum PlayMode {
        #[label(tr! { "zh-Hans" => "列表循环", "en" => "Repeat All" })]
        RepeatAll,
        #[label(tr! { "zh-Hans" => "单曲循环", "en" => "Repeat One" })]
        RepeatOne,
        #[label(tr! { "zh-Hans" => "随机播放", "en" => "Shuffle" })]
        Shuffle,
        /// NetEase's heart mode: after the playing song, songs it picks for
        /// the account.
        #[label(tr! { "zh-Hans" => "心动模式", "en" => "Heart Mode" })]
        Heart,
    }

    /// What the playing page shows beside the cover.
    #[value]
    pub enum Panel {
        #[label(tr! { "zh-Hans" => "歌词", "en" => "Lyrics" })]
        Lyrics,
        #[label(tr! { "zh-Hans" => "评论", "en" => "Comments" })]
        Comments,
        #[label(tr! { "zh-Hans" => "详情", "en" => "Details" })]
        Details,
    }

    /// How the songs of a list are ordered.
    #[value]
    pub enum SongOrder {
        #[label(tr! { "zh-Hans" => "默认顺序", "en" => "Default" })]
        Default,
        #[label(tr! { "zh-Hans" => "播放次数", "en" => "Most Played" })]
        Plays,
        #[label(tr! { "zh-Hans" => "歌曲名", "en" => "Title" })]
        Name,
        #[label(tr! { "zh-Hans" => "歌手", "en" => "Artist" })]
        Artist,
        #[label(tr! { "zh-Hans" => "收藏时间", "en" => "Date Added" })]
        Added,
    }

    /// The quality songs are fetched in; above 320k only for members.
    #[value]
    pub enum Quality {
        #[label(tr! { "zh-Hans" => "标准", "en" => "Standard" })]
        Standard,
        #[label(tr! { "zh-Hans" => "较高", "en" => "Higher" })]
        Higher,
        #[label(tr! { "zh-Hans" => "极高", "en" => "Very High" })]
        Exhigh,
        #[label(tr! { "zh-Hans" => "无损", "en" => "Lossless" })]
        Lossless,
        #[label(tr! { "zh-Hans" => "Hi-Res", "en" => "Hi-Res" })]
        Hires,
    }

    /// Maximum disk cache budget for offline/repeat playback and covers.
    #[value]
    pub enum CacheLimit {
        #[label(tr! { "zh-Hans" => "5 GB", "en" => "5 GB" })]
        Gb5,
        #[label(tr! { "zh-Hans" => "8 GB", "en" => "8 GB" })]
        Gb8,
        #[label(tr! { "zh-Hans" => "10 GB", "en" => "10 GB" })]
        Gb10,
    }

    /// What closing the window does, where the system has a place to stay.
    #[value]
    pub enum CloseAction {
        #[label(tr! { "zh-Hans" => "退出", "en" => "Quit" })]
        Quit,
        #[label(tr! { "zh-Hans" => "留在后台", "en" => "Stay in the Background" })]
        Background,
    }

    #[value]
    pub enum DesktopLyricEffect {
        #[label(tr! { "zh-Hans" => "无", "en" => "None" })]
        None,
        #[label(tr! { "zh-Hans" => "阴影", "en" => "Shadow" })]
        Shadow,
        #[label(tr! { "zh-Hans" => "描边", "en" => "Outline" })]
        Outline,
    }

    #[value]
    pub enum DesktopLyricValue {
        PrimarySize,
        SecondarySize,
        Opacity,
    }

    #[value]
    pub struct DesktopLyricStyle {
        pub primary_size: f64,
        pub secondary_size: f64,
        pub primary_rgb: i64,
        pub secondary_rgb: i64,
        /// Percent (0–100), independent of the overlay button bar.
        pub opacity: f64,
        pub effect: DesktopLyricEffect,
    }

    #[value]
    pub enum Appearance {
        #[label(tr! { "zh-Hans" => "自动", "en" => "Auto" })]
        System,
        #[label(tr! { "zh-Hans" => "浅色", "en" => "Light" })]
        Light,
        #[label(tr! { "zh-Hans" => "深色", "en" => "Dark" })]
        Dark,
    }

    /// Appearance override for the floating Mini window.
    #[value]
    pub enum MiniWindowTheme {
        #[label(tr! { "zh-Hans" => "跟随外观", "en" => "Follow App" })]
        Follow,
        #[label(tr! { "zh-Hans" => "浅色", "en" => "Light" })]
        Light,
        #[label(tr! { "zh-Hans" => "深色", "en" => "Dark" })]
        Dark,
    }

    /// A selectable font family option for the font pickers.
    #[value]
    pub struct FontOption {
        pub family: String,
        #[content]
        pub label: String,
    }

    /// A user-imported custom font file stored in the app's fonts directory.
    #[value]
    pub struct CustomFont {
        pub file: String,
        #[content]
        pub family: String,
        #[content]
        pub families: Vec<String>,
    }

    /// Compact queue row rendered in the Mini window's 10-row drawer.
    #[value]
    pub struct MiniQueueRow {
        pub index: i64,
        #[content]
        pub name: String,
        #[content]
        pub artists: String,
        #[content]
        pub duration: String,
        /// Odd row flag for zebra striping.
        pub alt: bool,
        /// Whether this row is the currently playing track.
        pub current: bool,
    }

    /// Whether visual effects and lyric animations run in low performance mode:
    /// `Auto` follows `window.low_ram`, while `Off` and `On` override it.
    #[value]
    pub enum LowPowerMode {
        Auto,
        Off,
        On,
    }

    /// Five discrete lyric text sizes for the full-screen player.
    #[value]
    pub enum LyricSize {
        #[label(tr! { "zh-Hans" => "极小", "en" => "XS" })]
        ExtraSmall,
        #[label(tr! { "zh-Hans" => "小", "en" => "S" })]
        Small,
        #[label(tr! { "zh-Hans" => "标准", "en" => "M" })]
        Standard,
        #[label(tr! { "zh-Hans" => "大", "en" => "L" })]
        Large,
        #[label(tr! { "zh-Hans" => "特大", "en" => "XL" })]
        ExtraLarge,
    }

    /// Horizontal alignment of lyrics in the player.
    #[value]
    pub enum LyricAlign {
        #[label(tr! { "zh-Hans" => "左对齐", "en" => "Left" })]
        Leading,
        #[label(tr! { "zh-Hans" => "居中", "en" => "Center" })]
        Center,
        #[label(tr! { "zh-Hans" => "右对齐", "en" => "Right" })]
        Trailing,
    }

    /// Derived typography sizes and vertical padding for the active `LyricSize`.
    #[value]
    pub struct LyricMetrics {
        pub desktop_current: i64,
        pub desktop_other: i64,
        pub desktop_tr_current: i64,
        pub desktop_tr_other: i64,
        pub compact_current: i64,
        pub compact_other: i64,
        pub compact_tr: i64,
        pub padding_y: i64,
    }

    #[value]
    pub struct Playlist {
        pub id: i64,
        #[content]
        pub name: String,
        pub cover: MediaSource,
        /// Songs and owner, or how often a chart is updated.
        #[content]
        pub detail: String,
        /// The account made it, so it can add songs to it and delete it.
        pub owned: bool,
        /// The account's 我喜欢的音乐: the songs it likes.
        pub liked: bool,
    }

    /// A line of the lyrics: when it is sung, and its translation if any.
    #[value]
    pub struct LyricLine {
        pub key: i64,
        pub time: f64,
        #[content]
        pub text: String,
        #[content]
        pub translation: String,
        pub translated: bool,
        /// It is the line being sung.
        pub current: bool,
        /// How its words light up, as `Text(lit_path:)` takes it; empty when
        /// they are not timed.
        #[content]
        pub word_path: String,
        /// JSON character ranges and their readings, as Text(ruby:) takes it.
        #[content]
        pub ruby: String,
        /// How blurred it is: none for the sung line, a little for those
        /// beside it, more towards the edges, none while the lyrics are
        /// browsed.
        pub blur: f64,
    }

    /// Settings and actions use ids local to their declaring plugin. Labels
    /// and enum options are content supplied by that plugin, not UI strings.
    #[value]
    pub struct PluginSwitch {
        pub id: String,
        #[content]
        pub label: String,
        pub value: bool,
    }

    #[value]
    pub struct PluginNumber {
        pub id: String,
        #[content]
        pub label: String,
        /// The setting in the plugin's own units.
        pub value: f64,
        /// The same value in the native slider's fixed range, 0 to 1.
        pub position: f64,
    }

    #[value]
    pub struct PluginOption {
        #[content]
        pub value: String,
    }

    #[value]
    pub struct PluginChoice {
        pub id: String,
        #[content]
        pub label: String,
        #[content]
        pub value: String,
        pub options: Vec<PluginOption>,
    }

    #[value]
    pub struct PluginAction {
        pub id: String,
        #[content]
        pub label: String,
    }

    /// An installed plugin.
    #[value]
    pub struct Plugin {
        #[content]
        pub id: String,
        #[content]
        pub name: String,
        #[content]
        pub version: String,
        #[content]
        pub description: String,
        #[content]
        pub author: String,
        pub enabled: bool,
        /// It works on this system.
        pub fits: bool,
        /// The systems it works on, when not all, such as `Windows`.
        #[content]
        pub platforms: String,
        /// Write capabilities requested by the installed manifest, including
        /// when the plugin is disabled. Only enabled gain providers are selectable.
        pub playback_control: bool,
        pub audio_gain: bool,
        pub switches: Vec<PluginSwitch>,
        pub numbers: Vec<PluginNumber>,
        pub choices: Vec<PluginChoice>,
        pub track_actions: Vec<PluginAction>,
        pub player_actions: Vec<PluginAction>,
    }

    /// What NetEase says of the signed-in account, its numbers as they
    /// read.
    #[value]
    pub struct Profile {
        pub id: i64,
        #[content]
        pub signature: String,
        pub level: i64,
        /// How many songs it has listened to.
        #[content]
        pub songs: String,
        /// How long it has listened, in whole hours.
        #[content]
        pub hours: String,
        /// How long it has been on NetEase.
        #[content]
        pub years: String,
        #[content]
        pub follows: String,
        #[content]
        pub fans: String,
        #[content]
        pub events: String,
        #[content]
        pub own_playlists: String,
        #[content]
        pub saved_playlists: String,
        #[content]
        pub artists: String,
        /// How far it is to the next level, in songs.
        #[content]
        pub level_songs: String,
        #[content]
        pub level_goal: String,
        pub level_progress: f64,
        /// Its membership: the badge, and until when; empty without one.
        pub vip_badge: MediaSource,
        #[content]
        pub vip_until: String,
    }

    /// A year of listening, and whether NetEase has its annual report.
    #[value]
    pub struct ListenYear {
        pub year: i64,
        #[content]
        pub name: String,
        #[content]
        pub hours: String,
        /// How much of the longest year it was.
        pub share: f64,
        pub has_report: bool,
    }

    /// A medal the account has.
    #[value]
    pub struct Medal {
        pub id: i64,
        #[content]
        pub name: String,
        pub picture: MediaSource,
    }

    /// Which listening the account page ranks.
    #[value]
    pub enum TopRange {
        #[label(tr! { "zh-Hans" => "全部", "en" => "All Time" })]
        All,
        #[label(tr! { "zh-Hans" => "本周", "en" => "This Week" })]
        Week,
    }

    /// Someone in the room listened together in.
    #[value]
    pub struct TogetherUser {
        pub id: i64,
        #[content]
        pub name: String,
        pub avatar: MediaSource,
    }

    /// One track in the Apple Watch's cache, listed on the phone so it can
    /// be cleaned there instead of on the small screen.
    #[value]
    pub struct WatchCacheRow {
        /// The `(song, quality)` key the watch knows it by.
        #[content]
        pub key: String,
        #[content]
        pub label: String,
        #[content]
        pub size: String,
    }

    /// A plugin the plugin market lists.
    #[value]
    pub struct Offer {
        #[content]
        pub id: String,
        #[content]
        pub name: String,
        #[content]
        pub version: String,
        #[content]
        pub description: String,
        #[content]
        pub author: String,
        pub installed: bool,
        /// A newer version than the installed one.
        pub newer: bool,
        pub fits: bool,
        #[content]
        pub platforms: String,
        /// What this version in the market declares, before installation or update.
        pub playback_control: bool,
        pub audio_gain: bool,
    }

    /// A song being downloaded, and how far along.
    #[value]
    pub struct Download {
        pub id: i64,
        #[content]
        pub name: String,
        #[content]
        pub artists: String,
        /// From 0 to 1.
        pub progress: f64,
    }

    /// The list a song is played from.
    #[value]
    pub enum Source {
        #[label(tr! { "zh-Hans" => "每日推荐", "en" => "Daily" })]
        Daily,
        #[label(tr! { "zh-Hans" => "歌单", "en" => "Playlist" })]
        Playlist,
        #[label(tr! { "zh-Hans" => "搜索结果", "en" => "Search" })]
        Search,
        #[label(tr! { "zh-Hans" => "本地音乐", "en" => "Local Music" })]
        Local,
        #[label(tr! { "zh-Hans" => "本地搜索结果", "en" => "Local Results" })]
        LocalResults,
        #[label(tr! { "zh-Hans" => "播放记录", "en" => "History" })]
        History,
        #[label(tr! { "zh-Hans" => "专辑", "en" => "Album" })]
        Album,
        #[label(tr! { "zh-Hans" => "最常听", "en" => "Most Played" })]
        Top,
        #[label(tr! { "zh-Hans" => "歌手的热门歌曲", "en" => "Artist's Top Songs" })]
        Artist,
        #[label(tr! { "zh-Hans" => "用户听歌排行", "en" => "User's Most Played" })]
        UserTop,
    }

    #[value]
    pub enum Login {
        #[label(tr! { "zh-Hans" => "未登录", "en" => "Signed out" })]
        Out,
        #[label(tr! { "zh-Hans" => "正在获取二维码", "en" => "Getting the code" })]
        Loading,
        #[label(tr! { "zh-Hans" => "等待扫码", "en" => "Waiting for the scan" })]
        Waiting,
        #[label(tr! { "zh-Hans" => "已扫码", "en" => "Scanned" })]
        Scanned,
        #[label(tr! { "zh-Hans" => "二维码已失效", "en" => "Code expired" })]
        Expired,
        #[label(tr! { "zh-Hans" => "已登录", "en" => "Signed in" })]
        In,
    }

    #[state]
    pub struct State {
        pub login: Login,
        #[content]
        pub nickname: String,
        pub avatar: MediaSource,
        /// The QR code to scan with the NetEase app while signing in, and who
        /// scanned it.
        pub qr: MediaSource,
        #[content]
        pub scanner: String,
        pub scanner_avatar: MediaSource,
        /// The code can be saved to this phone's photos, for the NetEase
        /// app on it to scan from the album; whether this one was, and why
        /// it was not.
        pub saves_code: bool,
        pub code_saved: bool,
        #[content]
        pub save_error: String,

        /// The account's own and saved playlists.
        #[keyed(id)]
        pub mine: Vec<Playlist>,
        /// Of them: the songs the account likes, those it made, and those it
        /// saved from others.
        pub liked_list: Option<Playlist>,
        #[keyed(id)]
        pub created: Vec<Playlist>,
        pub has_created: bool,
        #[keyed(id)]
        pub collected: Vec<Playlist>,
        pub has_collected: bool,
        /// The playlist the account's page opens straight into; 0 for none.
        pub default_playlist: i64,

        /// What shows over the page.
        pub detail: Detail,
        /// What shows over a full-screen overlay (such as phone search),
        /// kept apart from the page beneath it.
        pub overlay_detail: Detail,
        /// A full-screen overlay currently owns detail navigation over the pages.
        pub detail_overlay: bool,
        /// An open album: its songs, what it says about itself, who sang it.
        pub album: Option<Album>,
        /// Scroll restore key (`"album:{id}"`), empty when no album is open.
        pub album_scroll_key: String,
        #[keyed(index)]
        pub album_songs: Vec<Song>,
        #[content]
        pub album_description: String,
        #[content]
        pub album_artist: String,
        /// When it came out, how many songs, which company.
        #[content]
        pub album_meta: String,
        pub album_loading: bool,
        /// An open singer: about them, their top songs and their albums.
        pub artist: Option<Artist>,
        /// Scroll restore key (`"artist:{id}"`), empty when no artist is open.
        pub artist_scroll_key: String,
        #[keyed(index)]
        pub artist_songs: Vec<Song>,
        #[keyed(id)]
        pub artist_albums: Vec<Album>,
        #[content]
        pub artist_description: String,
        pub artist_loading: bool,
        /// An open user: their profile, playlists and public listening rank.
        pub user: Option<User>,
        /// Scroll restore key (`"user:{id}"`), empty when no user is open.
        pub user_scroll_key: String,
        pub user_level: i64,
        #[content]
        pub user_follows: String,
        #[content]
        pub user_followeds: String,
        #[content]
        pub user_listen_songs: String,
        #[content]
        pub user_years: String,
        #[keyed(id)]
        pub user_created_playlists: Vec<Playlist>,
        pub user_has_created_playlists: bool,
        #[keyed(id)]
        pub user_subscribed_playlists: Vec<Playlist>,
        pub user_has_subscribed_playlists: bool,
        #[keyed(index)]
        pub user_top_songs: Vec<Song>,
        pub user_has_top_songs: bool,
        pub user_loading: bool,
        #[content]
        pub user_error: String,

        /// The playlist open in the main area, its songs and its description.
        pub opened: Option<Playlist>,
        /// Scroll restore key (`"playlist:{id}"`), empty when no playlist is open.
        pub opened_scroll_key: String,
        #[keyed(index)]
        pub opened_songs: Vec<Song>,
        #[content]
        pub opened_description: String,
        pub opened_loading: bool,
        /// More songs of the open playlist are still loading in the background.
        pub opened_more: bool,
        pub opened_loaded: i64,
        pub opened_total: i64,
        /// Who made the open playlist, and how many songs and plays it has.
        pub opened_owner_id: i64,
        #[content]
        pub opened_owner: String,
        pub opened_owner_avatar: MediaSource,
        #[content]
        pub opened_meta: String,
        pub opened_owned: bool,
        /// The open playlist is the one the account's page opens into.
        pub opened_is_default: bool,
        /// The playing song appears in the open playlist (already loaded or in its track list).
        pub opened_has_current: bool,
        /// Row index of the playing song to scroll to in the open playlist.
        pub opened_locate_index: i64,
        /// Incremented on each locate request to drive `ScrollView(scroll_key:)`.
        pub opened_locate_tick: i64,
        /// A locate request is waiting for background playlist batches or final sorting.
        pub opened_locating: bool,
        /// How the songs of a playlist and of the local folders are ordered.
        pub order: SongOrder,
        /// The chosen song order is reversed.
        pub order_reversed: bool,
        /// Rows show how many times each song was played.
        pub show_plays: bool,

        /// The local library: its songs, the newest first, how long they
        /// play together, and the folders they are found in.
        #[keyed(id)]
        pub local: Vec<Song>,
        pub has_local: bool,
        pub local_count: i64,
        pub local_hours: i64,
        pub local_minutes: i64,
        #[keyed(key)]
        pub folders: Vec<Folder>,
        pub has_folders: bool,
        /// The folders are being read; how many of how many files to read
        /// have been read.
        pub scanning: bool,
        pub scan_done: i64,
        pub scan_total: i64,
        /// Local songs being matched with NetEase's, how many of how many.
        pub auto_matching: bool,
        pub match_done: i64,
        pub match_total: i64,
        /// A local song whose NetEase song is being chosen by hand, and the
        /// songs NetEase found for it.
        pub matching: Option<Song>,
        #[keyed(id)]
        pub match_candidates: Vec<Song>,
        pub match_loading: bool,
        pub has_match_candidates: bool,
        /// Where a phone looks for music: the app's folder in Files.
        #[content]
        pub phone_folder: String,

        /// What was played, the latest first.
        #[keyed(key)]
        pub history: Vec<Played>,
        pub has_history: bool,

        /// A song being added to one of the account's playlists, while the
        /// list of them shows; a playlist to delete, while that is asked.
        pub adding: Option<Song>,
        pub deleting: Option<Playlist>,
        /// A downloaded local audio file to delete, while confirmation is asked.
        pub delete_download_url: String,
        #[content]
        pub delete_download_title: String,
        pub delete_download_open: bool,
        /// A new playlist is being named.
        pub naming: bool,

        pub current: Option<Song>,
        /// The playing song's id, 0 without one, to mark its row in a list.
        pub current_id: i64,
        /// The account likes the playing song.
        pub current_liked: bool,
        /// What is played, in order, and the place of the playing song in it.
        #[keyed(index)]
        pub queue: Vec<Song>,
        pub queue_at: i64,
        pub mode: PlayMode,
        pub playing: bool,
        /// The song is being fetched before it can play.
        pub buffering: bool,
        /// Only a short preview: the song is for members.
        pub preview: bool,
        /// The account page's profile, once read.
        pub profile: Option<Profile>,
        /// Scroll restore key (`"account:{uid}"`), empty when signed out.
        pub account_scroll_key: String,
        /// The account's years of listening, the latest first.
        #[keyed(year)]
        pub listen_years: Vec<ListenYear>,
        pub has_listen_years: bool,
        /// What it listened to most, in `top_range`.
        #[keyed(id)]
        pub top_songs: Vec<Song>,
        pub has_top_songs: bool,
        pub top_range: TopRange,
        /// Its medals, the first of them, and how many it has.
        #[keyed(id)]
        pub medals: Vec<Medal>,
        pub has_medals: bool,
        pub medal_count: i64,
        /// The annual reports are offered at all.
        pub annual_report: bool,
        /// What closing the window does.
        pub on_close: CloseAction,
        /// A computer, where windows close and a status area can keep the
        /// application.
        pub desktop: bool,
        /// The annual report's page, shown when not empty; the file of the
        /// account's cookies it signs in with, on which domain, and how it
        /// is told it is in NetEase's app.
        #[content]
        pub report_url: String,
        #[content]
        pub cookie_file: String,
        #[content]
        pub cookie_domain: String,
        #[content]
        pub report_agent: String,
        /// The report's own close button, as a CSS selector.
        #[content]
        pub report_close: String,
        /// The plugins' window is open.
        pub plugins_open: bool,
        /// The installed plugins, by name.
        #[keyed(id)]
        pub plugins: Vec<Plugin>,
        pub has_plugins: bool,
        /// Whether an enabled plugin offers a gain strategy or actions here.
        pub has_gain_plugins: bool,
        pub has_track_actions: bool,
        pub has_player_actions: bool,
        /// The exact song for an open action chooser, not a place in a list.
        pub plugin_action_song: Option<Song>,
        /// True for actions declared for the player, false for track menus.
        pub plugin_action_player: bool,
        /// Each opening gets a new token so obsolete controls cannot act on
        /// a subsequently opened song.
        pub plugin_action_token: i64,
        /// What the plugin market lists, once asked.
        #[keyed(id)]
        pub offers: Vec<Offer>,
        pub has_offers: bool,
        pub offers_loading: bool,
        /// The songs being downloaded, the first started first.
        #[keyed(id)]
        pub downloads: Vec<Download>,
        pub has_downloads: bool,
        /// The playing song is downloading, and how far it is, from 0 to 1.
        pub current_downloading: bool,
        pub current_download: f64,
        /// How the playing song is encoded, such as `FLAC · 921 kbps · 44.1
        /// kHz · 16 bit`; empty until it is known.
        #[content]
        pub format: String,
        /// The line being sung, its translation and the line after it, for
        /// the cover on a phone; empty without lyrics.
        #[content]
        pub lyric_now: String,
        /// How the words of `lyric_now` light up.
        #[content]
        pub lyric_now_path: String,
        #[content]
        pub lyric_now_ruby: String,
        #[content]
        pub lyric_now_translation: String,
        #[content]
        pub lyric_next: String,
        #[content]
        pub lyric_next_ruby: String,
        #[content]
        pub total: String,
        /// How far the song is, from 0 to 1.
        #[stream]
        pub progress: f64,
        #[stream]
        #[content]
        pub elapsed: String,
        /// Zero while the sung line lights up word by word; below zero when
        /// it is not timed by the word.
        #[stream]
        pub lyric_lit: f64,
        /// The second of the song the words were last set by.
        #[stream]
        pub lyric_clock: f64,
        /// When that was, in seconds since the Unix epoch; zero while the
        /// song stands still.
        #[stream]
        pub lyric_since: f64,
        /// Beat pulses for the playing cover, by strength.
        #[stream]
        pub cover_pulse_soft: i64,
        #[stream]
        pub cover_pulse: i64,
        #[stream]
        pub cover_pulse_strong: i64,
        /// Player volume as a percentage (0–100).
        pub volume: f64,
        #[keyed(key)]
        pub lyrics: Vec<LyricLine>,
        /// The sung line and those around it, for a TV to show large.
        #[keyed(key)]
        pub lyrics_near: Vec<LyricLine>,
        pub has_lyrics: bool,
        /// The key of the line being sung.
        pub line: i64,
        /// The key of the line the lyrics scroll to, the sung one, and a
        /// count that changes each time they should scroll there.
        pub scroll_to: i64,
        pub scroll_tick: i64,
        /// The lyrics are scrolled by hand: no line is blurred and they stay
        /// where they are, until three seconds after the scrolling, or until
        /// the music plays on.
        pub browsing: bool,

        /// Beside the playing cover: lyrics, comments or details.
        pub panel: Panel,
        /// On a phone, the panel shows in place of the cover.
        pub panel_open: bool,
        /// Comments and song information are offered in the player.
        pub comments_enabled: bool,
        pub details_enabled: bool,
        #[keyed(id)]
        pub comments: Vec<Comment>,
        pub comments_total: i64,
        pub comments_loading: bool,
        /// More comments can be loaded.
        pub comments_more: bool,
        pub details: Option<Details>,
        pub details_loading: bool,

        // Settings, kept on this computer.
        /// Match the loudness of songs for ordinary playback, off by default.
        pub loudness_enabled: bool,
        /// The selected audio_gain plugin id, or empty for built-in normalization.
        pub loudness_provider: String,
        /// The NetEase Cloud Music module; off, Enji plays local music only.
        pub netease: bool,
        /// Lyrics and covers looked up on NetEase for local songs without them.
        pub online_info: bool,
        /// What is listened to goes to the account's listening record on
        /// NetEase, as in its own apps.
        pub report_listening: bool,
        /// The heart mode joins the play modes.
        pub heart_mode: bool,
        /// Songs NetEase picks for the account play, with no end.
        pub fm: bool,
        /// That starts by itself with the app.
        pub fm_on_start: bool,
        /// Grows as it starts by itself: the playing page opens for it.
        pub fm_opened: i64,
        /// This is Android, whose tablets have a bar across the bottom.
        pub android: bool,
        /// This is an iPhone, whose app is the watch's settings page.
        pub ios: bool,
        /// This is Windows, whose icon buttons keep room around the icon.
        pub windows: bool,
        /// A USB DAC plays each song alone, at the song's own rate.
        pub usb_exclusive: bool,
        /// Whether this system can do that.
        pub usb_available: bool,
        /// A USB output is plugged in, while it is wanted.
        pub usb_plugged: bool,
        /// It is plugged in, and the song plays without it.
        pub usb_refused: bool,
        /// How the DAC plays right now; empty while the song is not on it.
        #[content]
        pub usb_format: String,
        /// Listening together shows beside the player.
        pub together: bool,
        /// Its window is open.
        pub together_open: bool,
        /// The room listened in; empty outside one.
        pub together_room: String,
        /// A room is being entered or left.
        pub together_busy: bool,
        /// The room cannot be reached for now.
        pub together_struggling: bool,
        #[keyed(id)]
        pub together_users: Vec<TogetherUser>,
        /// Nobody else is in the room yet.
        pub together_alone: bool,
        /// The link that invites someone to the room.
        pub together_link: String,
        pub quality: Quality,
        pub watch_auto_quality: bool,
        #[content]
        pub playback_health: String,
        /// Maximum disk cache size (`5 GB` or `8 GB`).
        pub cache_limit: CacheLimit,
        /// Human-readable current disk cache usage (e.g. `128 MB`).
        #[content]
        pub cache_usage: String,
        /// Human-readable active cache cap (may note free-space clamping on small devices).
        #[content]
        pub cache_limit_text: String,
        /// This iPhone is linked to the paired watch over WatchConnectivity.
        pub watch_supported: bool,
        /// Configuration is on its way to the watch.
        pub watch_syncing: bool,
        /// The watch's cache is being read.
        pub watch_cache_loading: bool,
        /// Human-readable total of what the watch's cache holds (e.g. `1.2 GB`).
        #[content]
        pub watch_cache_used: String,
        #[keyed(key)]
        pub watch_cache_rows: Vec<WatchCacheRow>,
        /// The watch's cache listing has rows to show.
        pub has_watch_cache_rows: bool,
        pub show_translation: bool,
        /// Readings above Japanese characters in lyrics.
        pub show_furigana: bool,
        /// Full-screen player lyric size preset.
        pub lyric_size: LyricSize,
        /// Full-screen player lyric horizontal alignment.
        pub lyric_align: LyricAlign,
        /// Derived font sizes and row padding for `lyric_size`.
        pub lyric_metrics: LyricMetrics,
        /// The playing song's cover, blurred, behind the whole window.
        pub backdrop: bool,
        /// Low performance mode: `Auto` follows `window.low_ram`, `Off`/`On` override it.
        pub low_power: LowPowerMode,
        /// The playing song's encoding under its name.
        pub show_format: bool,
        /// On a phone, the sung line under the cover.
        pub cover_lyrics: bool,
        /// Lines timed word by word light up word by word.
        pub word_lyrics: bool,
        /// The search page shows what is searched most on NetEase.
        pub hot_search: bool,
        /// The sung line floating over everything else on the screen.
        pub desktop_lyrics: bool,
        /// Clicks go through the desktop lyrics; unlocked, they can be moved.
        pub desktop_lyrics_locked: bool,
        /// This system shows desktop lyrics.
        pub desktop_lyrics_supported: bool,
        pub desktop_style_supported: bool,
        pub desktop_style: DesktopLyricStyle,
        /// Show "Proudly built with Bern" below the app version.
        pub bern_credit: bool,
        pub bern_link_supported: bool,
        /// Whether this platform can open GitHub links in an external browser.
        pub github_link_supported: bool,
        /// Checking GitHub releases for a newer version of Enji.
        pub update_checking: bool,
        /// A newer version was found and its modal is open.
        pub update_modal_open: bool,
        #[content]
        pub update_version: String,
        #[content]
        pub update_notes: String,
        #[content]
        pub update_url: String,
        /// On Windows, the sung line on a connected speaker with a screen.
        pub speaker_lyrics: bool,
        /// A phone: its playing page can show the sung line under the
        /// cover, and its desktop lyrics, with no pointer over them, unlock
        /// in Settings.
        pub phone: bool,
        pub appearance: Appearance,
        /// This build carries an embedded WebUI page.
        pub web_ui_available: bool,
        /// The embedded WebUI server is enabled by the user.
        pub web_ui_enabled: bool,
        /// Port configured by the user; empty or `0` lets the system pick a free port.
        #[content]
        pub web_ui_port: String,
        /// The embedded WebUI server is currently listening.
        pub web_ui_running: bool,
        #[content]
        pub web_ui_local_url: String,
        #[content]
        pub web_ui_lan_url: String,
        /// The host can hand `web_ui_local_url` to a local browser.
        pub web_ui_can_open: bool,
        #[content]
        pub web_ui_error: String,

        /// A short word that something went well, such as a welcome.
        #[content]
        pub notice: String,
        pub notice_key: i64,
        pub has_notice: bool,
        #[content]
        pub error: String,
        pub error_key: i64,
        pub has_error: bool,
        /// A folder was not added: it cannot be read here.
        pub folder_refused: bool,
        pub folder_refused_key: i64,
        /// Number of unplayed Play Next entries immediately after the current row.
        pub play_next_count: i64,

        // Mini player window (desktop platforms: macOS, Windows, Linux).
        /// Desktop platform supports the floating Mini window.
        pub mini_window_supported: bool,
        /// Whether the Mini window is currently open (not persisted across launches).
        pub mini_window: bool,
        /// Translucent acrylic/material backdrop on the Mini window (persisted).
        pub mini_window_blur: bool,
        /// Appearance override for the Mini window (persisted).
        pub mini_window_theme: MiniWindowTheme,
        /// Lyric text effect for the Mini window main bar and top strip (persisted).
        pub mini_window_lyric_effect: DesktopLyricEffect,
        /// Inline volume strip expanded below the Mini main bar.
        pub mini_volume_open: bool,
        /// 10-row queue drawer expanded below the Mini main bar / volume strip.
        pub mini_playlist_open: bool,
        /// Incremented when opening the playlist drawer to scroll to the active row.
        pub mini_playlist_scroll_tick: i64,
        /// Dynamic logical height of the Mini window (`48` / `82` / `348` / `382`).
        pub mini_height: f64,
        /// Resolved Bern backdrop token (`"acrylic"` or `"solid"`).
        pub mini_backdrop: String,
        /// Resolved Bern appearance token (`"system"`, `"light"`, or `"dark"`).
        pub mini_appearance: String,
        /// Resolved Bern Text effect token (`"none"`, `"shadow"`, or `"outline"`).
        pub mini_lyric_effect_name: String,
        /// Lyric font size mapped from `desktop_style.primary_size` (`11.5..=15.5`).
        pub mini_lyric_size: f64,
        /// Lyric opacity mapped from `desktop_style.opacity` (`0.35..=1.0`).
        pub mini_lyric_opacity: f64,
        /// Current lyric line with fallback `lyric_now -> title -> "Enji Music"`.
        #[content]
        pub mini_lyric_text: String,
        /// Compact rows backing the Mini window's 10-row queue drawer.
        #[keyed(index)]
        pub mini_queue: Vec<MiniQueueRow>,
        /// Whether the Mini window's queue has at least one track.
        pub mini_has_queue: bool,

        // Custom font family settings (empty string follows the system / app default).
        #[content]
        pub ui_font: String,
        #[content]
        pub lyric_font: String,
        #[content]
        pub track_font: String,
        /// System or custom font selection is supported on this platform.
        pub fonts_available: bool,
        #[keyed(family)]
        pub font_options: Vec<FontOption>,
        #[keyed(file)]
        pub custom_fonts: Vec<CustomFont>,
        pub has_custom_fonts: bool,
    }

    #[commands]
    pub trait Commands {
        /// Load the account's playlists again.
        fn refresh(&mut self) -> Result<(), CommandError>;
        /// Show a QR code to sign in with the NetEase Cloud Music app.
        fn sign_in(&mut self) -> Result<(), CommandError>;
        fn cancel_sign_in(&mut self) -> Result<(), CommandError>;
        /// Save the sign-in QR code to this phone's photos, for the NetEase
        /// app on it to scan from the album.
        fn save_sign_in_code(&mut self) -> Result<(), CommandError>;
        /// Forget the account on this computer.
        fn sign_out(&mut self) -> Result<(), CommandError>;
        /// Open a playlist in the main area and load its songs.
        fn open_playlist(&mut self, id: i64) -> Result<(), CommandError>;
        /// A read-only view of complete audio files on this watch.
        fn open_cached(&mut self) -> Result<(), CommandError>;
        /// Open a playlist shown as a card: its name and cover show at once,
        /// while its songs load.
        fn show_playlist(&mut self, list: Playlist) -> Result<(), CommandError>;
        /// Close everything opened over the page.
        fn close_playlist(&mut self) -> Result<(), CommandError>;
        /// Scroll the open playlist to the currently playing song (or queue the
        /// jump until its batch arrives).
        fn locate_current_in_playlist(&mut self) -> Result<(), CommandError>;
        fn open_album(&mut self, id: i64) -> Result<(), CommandError>;
        fn open_artist(&mut self, id: i64) -> Result<(), CommandError>;
        fn open_user(&mut self, id: i64) -> Result<(), CommandError>;
        /// Close what was opened last, showing what was under it.
        fn back(&mut self) -> Result<(), CommandError>;
        /// Switch detail navigation between the pages and a full-screen
        /// overlay (such as phone search), keeping the page's detail stack
        /// intact beneath it.
        fn set_detail_overlay(&mut self, active: bool) -> Result<(), CommandError>;
        /// Add a folder's music to the local library.
        fn add_folder(&mut self, folder: MediaSource) -> Result<(), CommandError>;
        fn remove_folder(&mut self, key: i64) -> Result<(), CommandError>;
        /// Automatically scan device music folders (shared storage on Android, home directory on desktop).
        fn auto_scan_local(&mut self) -> Result<(), CommandError>;
        /// Read the local folders again.
        fn rescan(&mut self) -> Result<(), CommandError>;
        /// Choose by hand which NetEase song the local song at `index` of a
        /// list is.
        fn begin_matching(&mut self, source: Source, index: i64) -> Result<(), CommandError>;
        fn cancel_matching(&mut self) -> Result<(), CommandError>;
        /// Search NetEase with other words for the song being matched.
        fn search_matching(&mut self, text: String) -> Result<(), CommandError>;
        /// The song being matched is the NetEase song `id`.
        fn choose_match(&mut self, id: i64) -> Result<(), CommandError>;
        /// The song being matched is on NetEase under no song.
        fn unmatch(&mut self) -> Result<(), CommandError>;
        /// Play the song at `index` of a list after the playing one.
        fn play_next(&mut self, source: Source, index: i64) -> Result<(), CommandError>;
        /// Put the song at `index` of a list at the end of the queue.
        fn add_to_queue(&mut self, source: Source, index: i64) -> Result<(), CommandError>;
        fn remove_from_queue(&mut self, index: i64) -> Result<(), CommandError>;
        fn remove_history(&mut self, key: i64) -> Result<(), CommandError>;
        fn clear_history(&mut self) -> Result<(), CommandError>;
        /// Choose one of the account's playlists for the song at `index` of
        /// a list.
        fn choose_playlist(&mut self, source: Source, index: i64) -> Result<(), CommandError>;
        fn cancel_choosing(&mut self) -> Result<(), CommandError>;
        /// Add the song being chosen for to the playlist `id`.
        fn add_to_playlist(&mut self, id: i64) -> Result<(), CommandError>;
        /// Take the song at `index` out of the open playlist.
        fn remove_from_playlist(&mut self, index: i64) -> Result<(), CommandError>;
        /// Ask for a new playlist's name; `create_playlist` makes it.
        fn begin_naming(&mut self) -> Result<(), CommandError>;
        fn cancel_naming(&mut self) -> Result<(), CommandError>;
        fn create_playlist(&mut self, name: String) -> Result<(), CommandError>;
        /// Ask before deleting the playlist `id`; `confirm_delete` deletes it.
        fn ask_delete_playlist(&mut self, id: i64) -> Result<(), CommandError>;
        fn confirm_delete(&mut self) -> Result<(), CommandError>;
        fn cancel_delete(&mut self) -> Result<(), CommandError>;
        /// Ask before deleting a downloaded local file; `confirm_delete_download` deletes it.
        fn ask_delete_download(&mut self, url: String, title: String) -> Result<(), CommandError>;
        fn confirm_delete_download(&mut self) -> Result<(), CommandError>;
        fn cancel_delete_download(&mut self) -> Result<(), CommandError>;
        /// Open the playlist `id` and play it from its first song.
        fn play_playlist(&mut self, id: i64) -> Result<(), CommandError>;
        fn set_netease(&mut self, on: bool) -> Result<(), CommandError>;
        fn set_online_info(&mut self, on: bool) -> Result<(), CommandError>;
        /// Play the song at `index` of a list, then the rest of the list.
        fn play(&mut self, source: Source, index: i64) -> Result<(), CommandError>;
        /// Pause, or play on.
        fn toggle(&mut self) -> Result<(), CommandError>;
        fn next_song(&mut self) -> Result<(), CommandError>;
        fn previous_song(&mut self) -> Result<(), CommandError>;
        /// Go to a point of the song, as a fraction of its length.
        fn seek(&mut self, progress: f64) -> Result<(), CommandError>;
        /// Go to where a lyric line is sung.
        fn seek_line(&mut self, key: i64) -> Result<(), CommandError>;
        /// Set the player volume as a percentage (0–100).
        fn set_volume(&mut self, volume: f64) -> Result<(), CommandError>;
        /// Apply loudness normalization starting with the next playback.
        fn set_loudness_enabled(&mut self, on: bool) -> Result<(), CommandError>;
        /// Select an enabled audio_gain plugin; the empty id selects built-in normalization.
        fn set_loudness_provider(&mut self, id: String) -> Result<(), CommandError>;
        /// No sound, or the volume from before again.
        fn toggle_mute(&mut self) -> Result<(), CommandError>;
        /// Like the playing song, or no longer; it needs an account.
        fn toggle_like(&mut self) -> Result<(), CommandError>;
        /// Play a list from a random song, shuffling.
        fn shuffle(&mut self, source: Source) -> Result<(), CommandError>;
        /// The lyrics are being scrolled by hand, or no longer.
        fn browse_lyrics(&mut self, active: bool) -> Result<(), CommandError>;
        /// Play the song at `index` of the queue.
        fn play_queued(&mut self, index: i64) -> Result<(), CommandError>;
        /// Repeat all, repeat one, shuffle, and round again.
        fn next_mode(&mut self) -> Result<(), CommandError>;
        /// Set the play mode outright (the watch's shuffle button).
        fn set_mode(&mut self, mode: PlayMode) -> Result<(), CommandError>;
        /// Show `panel` beside the cover; shown already, the lyrics again.
        fn show_panel(&mut self, panel: Panel) -> Result<(), CommandError>;
        /// On a phone: show `panel` in place of the cover; shown already, the
        /// cover again.
        fn toggle_panel(&mut self, panel: Panel) -> Result<(), CommandError>;
        fn set_comments_enabled(&mut self, on: bool) -> Result<(), CommandError>;
        fn set_details_enabled(&mut self, on: bool) -> Result<(), CommandError>;
        /// The next page of comments.
        fn more_comments(&mut self) -> Result<(), CommandError>;
        fn set_quality(&mut self, quality: Quality) -> Result<(), CommandError>;
        /// Set the maximum disk cache cap (`5 GB` or `8 GB`) and trim excess entries.
        fn set_cache_limit(&mut self, limit: CacheLimit) -> Result<(), CommandError>;
        /// Clear unprotected cached audio and covers while keeping the playing track.
        fn clear_cache(&mut self) -> Result<(), CommandError>;
        fn auto_quality(&mut self) -> Result<(), CommandError>;
        fn show_playback_health(&mut self) -> Result<(), CommandError>;
        fn watch_clock(&mut self, visible: bool) -> Result<(), CommandError>;
        /// Push this phone's account, sound quality and playback settings to the watch.
        fn push_to_watch(&mut self) -> Result<(), CommandError>;
        /// Read what the watch's cache holds now.
        fn load_watch_cache(&mut self) -> Result<(), CommandError>;
        /// Delete the watch's cached tracks by comma-joined keys, or all of
        /// them with `all`.
        fn delete_watch_cache(&mut self, keys: String) -> Result<(), CommandError>;
        /// Order the songs of the open playlist and of the local folders.
        fn set_order(&mut self, order: SongOrder) -> Result<(), CommandError>;
        fn set_order_reversed(&mut self, reversed: bool) -> Result<(), CommandError>;
        fn set_show_plays(&mut self, shown: bool) -> Result<(), CommandError>;
        /// Send what is listened to to the account's listening record on NetEase, or stop.
        fn set_report_listening(&mut self, on: bool) -> Result<(), CommandError>;
        /// Show listening together beside the player, or leave it and hide it.
        fn set_usb_exclusive(&mut self, on: bool) -> Result<(), CommandError>;
        fn play_fm(&mut self) -> Result<(), CommandError>;
        fn fm_dislike(&mut self) -> Result<(), CommandError>;
        fn set_fm_on_start(&mut self, on: bool) -> Result<(), CommandError>;
        fn set_together(&mut self, on: bool) -> Result<(), CommandError>;
        fn open_together(&mut self) -> Result<(), CommandError>;
        fn close_together(&mut self) -> Result<(), CommandError>;
        /// Start a room with what plays now, or go back to the account's room.
        fn create_together(&mut self) -> Result<(), CommandError>;
        /// Join the room of an invitation link from NetEase.
        fn join_together(&mut self, link: String) -> Result<(), CommandError>;
        fn leave_together(&mut self) -> Result<(), CommandError>;
        fn copy_together_link(&mut self) -> Result<(), CommandError>;
        /// Let the play modes include NetEase's heart mode, or not.
        fn set_heart_mode(&mut self, on: bool) -> Result<(), CommandError>;
        /// The playlist the account's page opens straight into; 0 for none.
        fn set_default_playlist(&mut self, id: i64) -> Result<(), CommandError>;
        /// Another page was chosen: close what was open over the page; on
        /// the account's page (`library`), open its playlist, if it has one.
        fn page_changed(&mut self, library: bool) -> Result<(), CommandError>;
        fn set_show_translation(&mut self, shown: bool) -> Result<(), CommandError>;
        fn set_show_furigana(&mut self, shown: bool) -> Result<(), CommandError>;
        fn set_lyric_size(&mut self, size: LyricSize) -> Result<(), CommandError>;
        fn step_lyric_size(&mut self, larger: bool) -> Result<(), CommandError>;
        fn set_lyric_align(&mut self, align: LyricAlign) -> Result<(), CommandError>;
        fn set_backdrop(&mut self, shown: bool) -> Result<(), CommandError>;
        fn set_low_power(&mut self, enabled: bool) -> Result<(), CommandError>;
        fn set_show_format(&mut self, shown: bool) -> Result<(), CommandError>;
        /// Download the song at `index` of a list from NetEase: the full
        /// song, tagged, with its lyrics beside it.
        fn download(&mut self, source: Source, index: i64) -> Result<(), CommandError>;
        /// Download the playing song.
        fn download_current(&mut self) -> Result<(), CommandError>;
        /// Turn an installed plugin on or off.
        fn set_plugin_enabled(&mut self, id: String, on: bool) -> Result<(), CommandError>;
        /// Set a declared preference, addressed by both plugin and setting id.
        fn set_plugin_bool(&mut self, plugin: String, id: String, value: bool) -> Result<(), CommandError>;
        /// Map a slider position in 0..=1 into the plugin's declared numeric range.
        fn set_plugin_number_position(&mut self, plugin: String, id: String, position: f64) -> Result<(), CommandError>;
        fn set_plugin_choice(&mut self, plugin: String, id: String, value: String) -> Result<(), CommandError>;
        /// Open actions for the supplied song snapshot, even if playback or its list changes.
        fn open_plugin_actions(&mut self, song: Song, player: bool) -> Result<(), CommandError>;
        fn close_plugin_actions(&mut self, token: i64) -> Result<(), CommandError>;
        /// Run only an action for this chooser's token and context, on its captured song.
        fn run_plugin_action(&mut self, plugin: String, id: String, token: i64) -> Result<(), CommandError>;
        fn remove_plugin(&mut self, id: String) -> Result<(), CommandError>;
        /// Show what NetEase says of the account.
        fn open_account(&mut self) -> Result<(), CommandError>;
        /// Rank what the account listened to over `range`.
        fn set_top_range(&mut self, range: TopRange) -> Result<(), CommandError>;
        /// Quit when the window closes, or stay in the status area.
        fn set_on_close(&mut self, action: CloseAction) -> Result<(), CommandError>;
        /// Offer the annual listening reports, or not.
        fn set_annual_report(&mut self, on: bool) -> Result<(), CommandError>;
        /// Show NetEase's annual listening report of the account for `year`.
        fn open_report(&mut self, year: i64) -> Result<(), CommandError>;
        fn close_report(&mut self) -> Result<(), CommandError>;
        /// Show the installed plugins and what the market lists.
        fn open_plugins(&mut self) -> Result<(), CommandError>;
        fn close_plugins(&mut self) -> Result<(), CommandError>;
        /// Ask the plugin market what it lists.
        fn load_offers(&mut self) -> Result<(), CommandError>;
        /// Install, or update, a plugin the market lists.
        fn install_plugin(&mut self, id: String) -> Result<(), CommandError>;
        /// Install a plugin from a `.enj` package.
        fn import_plugin(&mut self, file: MediaSource) -> Result<(), CommandError>;
        fn set_cover_lyrics(&mut self, shown: bool) -> Result<(), CommandError>;
        fn set_word_lyrics(&mut self, on: bool) -> Result<(), CommandError>;
        fn set_hot_search(&mut self, on: bool) -> Result<(), CommandError>;
        fn set_desktop_lyrics(&mut self, shown: bool) -> Result<(), CommandError>;
        fn set_desktop_lyrics_locked(&mut self, locked: bool) -> Result<(), CommandError>;
        fn set_desktop_lyric_value(&mut self, field: DesktopLyricValue, value: f64) -> Result<(), CommandError>;
        fn set_desktop_lyric_color(&mut self, primary: bool, rgb: i64) -> Result<(), CommandError>;
        fn set_desktop_lyric_effect(&mut self, effect: DesktopLyricEffect) -> Result<(), CommandError>;
        fn set_bern_credit(&mut self, on: bool) -> Result<(), CommandError>;
        fn open_bern_homepage(&mut self) -> Result<(), CommandError>;
        /// Check GitHub releases for a newer version of Enji.
        fn check_update(&mut self) -> Result<(), CommandError>;
        fn dismiss_update_modal(&mut self) -> Result<(), CommandError>;
        fn open_update_release(&mut self) -> Result<(), CommandError>;
        fn open_github_repo(&mut self) -> Result<(), CommandError>;
        fn set_speaker_lyrics(&mut self, shown: bool) -> Result<(), CommandError>;
        fn set_appearance(&mut self, appearance: Appearance) -> Result<(), CommandError>;
        fn set_web_ui_enabled(&mut self, enabled: bool) -> Result<(), CommandError>;
        fn set_web_ui_port(&mut self, port: String) -> Result<(), CommandError>;
        fn open_web_ui(&mut self) -> Result<(), CommandError>;
        fn copy_web_ui_url(&mut self, url: String) -> Result<(), CommandError>;
        fn dismiss_error(&mut self) -> Result<(), CommandError>;
        /// The songs a module lists under `source`, so the commands that
        /// take a song by its place in a list find it: today's songs, what
        /// a search found.
        fn set_songs(&mut self, source: Source, songs: Vec<Song>) -> Result<(), CommandError>;
        /// Show `message` as a failure, as the core shows its own; for the
        /// modules.
        fn show_error(&mut self, message: String) -> Result<(), CommandError>;
        /// Remove only pending Play Next requests, keeping the current track.
        fn clear_play_next(&mut self) -> Result<(), CommandError>;
        /// Raise or lower the player volume by five percentage points.
        fn step_volume(&mut self, up: bool) -> Result<(), CommandError>;
        /// Enter Mini window mode: open `"mini"` first, then close `"main"`.
        fn enter_mini_window(&mut self) -> Result<(), CommandError>;
        /// Settings switch: open `"mini"` without closing `"main"`, or close `"mini"`.
        fn set_mini_window(&mut self, shown: bool) -> Result<(), CommandError>;
        /// Toggle Mini window: restore main if open, otherwise enter Mini mode.
        fn toggle_mini_window(&mut self) -> Result<(), CommandError>;
        /// Restore main window from Mini window: open `"main"`, then close `"mini"`.
        fn restore_from_mini(&mut self) -> Result<(), CommandError>;
        /// Close only `"mini"` (platform close policy applies if `"main"` is closed).
        fn close_mini_window(&mut self) -> Result<(), CommandError>;
        /// Expand or collapse the Mini window's inline volume strip.
        fn toggle_mini_volume(&mut self) -> Result<(), CommandError>;
        /// Expand or collapse the Mini window's 10-row queue drawer.
        fn toggle_mini_playlist(&mut self) -> Result<(), CommandError>;
        /// Toggle translucent backdrop on the Mini window.
        fn set_mini_window_blur(&mut self, on: bool) -> Result<(), CommandError>;
        /// Change the Mini window appearance override.
        fn set_mini_window_theme(&mut self, theme: MiniWindowTheme) -> Result<(), CommandError>;
        /// Change the Mini window lyric text effect.
        fn set_mini_window_lyric_effect(&mut self, effect: DesktopLyricEffect) -> Result<(), CommandError>;
        /// Set the global interface font family (empty string follows system default).
        fn set_ui_font(&mut self, family: String) -> Result<(), CommandError>;
        /// Set the lyrics font family (empty string follows interface/system default).
        fn set_lyric_font(&mut self, family: String) -> Result<(), CommandError>;
        /// Set the track title and artist font family (empty string follows interface/system default).
        fn set_track_font(&mut self, family: String) -> Result<(), CommandError>;
        /// Import a `.ttf`, `.otf`, or `.ttc` font file into the app's fonts directory.
        fn import_font(&mut self, file: MediaSource) -> Result<(), CommandError>;
        /// Remove an imported custom font file and reset any slot using its family.
        fn remove_custom_font(&mut self, file: String) -> Result<(), CommandError>;
    }

    #[events]
    pub trait Events {
        /// An account signed in, or out.
        fn account_changed(&self, signed_in: bool);
        /// NetEase was switched on or off.
        fn netease_changed(&self, on: bool);
        /// The list of what is searched most was switched on or off.
        fn hot_search_changed(&self, on: bool);
    }
}
