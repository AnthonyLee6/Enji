//! The engine of Enji Music. Commands hand jobs to the worker thread, which
//! talks to NetEase and plays the songs; the engine copies the worker's
//! state each time the worker wakes it.

mod audio;
mod audio_cache;
mod beats;
mod covers;
mod downloads;
mod http;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod k20;
mod listens;
mod local;
mod lyrics;
mod net;
mod plugins;
mod resume;
mod shuffle;
mod store;
mod together;
mod update;
#[cfg(any(target_os = "android", test))]
#[cfg_attr(test, allow(dead_code))]
mod android_audio;
#[cfg(target_os = "ios")]
mod ios_audio;
#[cfg(target_os = "tvos")]
mod tv_audio;
#[cfg(any(target_os = "android", test))]
#[cfg_attr(test, allow(dead_code))]
mod usb_audio;
mod watch_link;
#[cfg(target_os = "watchos")]
mod watch_audio;
#[cfg(any(target_os = "watchos", test))]
mod watch_health;
#[cfg(any(target_os = "watchos", test))]
mod watch_pcm;
#[cfg(any(target_os = "watchos", test))]
mod watch_session;

use bern::{media::MediaSource, CommandError};
use enji_kit::{convert, plays};
use enji_protocol::enji::{
    self, Appearance, CloseAction, DesktopLyricEffect, Login, LyricAlign, LyricSize,
    MiniWindowTheme, Panel, Playlist, Quality, Song, SongOrder, Source, State, TopRange,
};
use net::Job;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tokio::sync::mpsc;

pub struct EnjiEngine {
    state: State,
    shared: Arc<Mutex<State>>,
    /// The worker changed `shared`: `wake` wakes for other parts too, many
    /// times a second, and this state is too big to copy each time.
    changed: Arc<AtomicBool>,
    /// The last `wake` found `shared` as it was.
    quiet: bool,
    jobs: Option<mpsc::UnboundedSender<Job>>,
    /// Set on Android after requesting All Files Access so `wake()` starts the
    /// whole-storage scan automatically once permission is granted.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pending_auto_scan: Option<std::time::Instant>,
}

impl Default for EnjiEngine {
    fn default() -> Self {
        let state = net::initial_state();
        Self {
            shared: Arc::new(Mutex::new(state.clone())),
            changed: Arc::new(AtomicBool::new(true)),
            quiet: false,
            state,
            jobs: None,
            pending_auto_scan: None,
        }
    }
}

impl EnjiEngine {
    fn start(&mut self) {
        if self.jobs.is_some() {
            return;
        }
        let (jobs, receive) = mpsc::unbounded_channel();
        let (shared, changed, waker, own) = (self.shared.clone(), self.changed.clone(), bern::wake::waker(), jobs.clone());
        let started = std::thread::Builder::new()
            .name("enji-worker".into())
            .spawn(move || enji_kit::runtime().block_on(net::run(receive, own, shared, changed, waker)));
        if started.is_ok() {
            self.jobs = Some(jobs);
        }
    }

    fn sync_live(&mut self) {
        enji_kit::live::read(|live| {
            self.state.progress = live.progress;
            if self.state.elapsed != live.elapsed {
                self.state.elapsed = live.elapsed.clone();
            }
            self.state.lyric_lit = live.lit;
            self.state.lyric_clock = live.clock;
            self.state.lyric_since = live.since;
            self.state.cover_pulse_soft = live.pulse_soft;
            self.state.cover_pulse = live.pulse;
            self.state.cover_pulse_strong = live.pulse_strong;
        });
    }

    fn submit(&mut self, job: Job) -> Result<(), CommandError> {
        self.start();
        self.jobs
            .as_ref()
            .ok_or_else(|| CommandError::new("unavailable", "the worker did not start"))?
            .send(job)
            .map_err(|e| CommandError::new("unavailable", e.to_string()))
    }
}

impl enji::Engine for EnjiEngine {
    fn state(&self) -> &State {
        &self.state
    }

    fn wake(&mut self) {
        self.start();
        // Bern wakes us for headset and Control Center commands even while
        // the watch worker is asleep. No periodic polling is needed at rest.
        #[cfg(target_os = "watchos")]
        for command in bern::now_playing::take_commands() {
            let _ = self.submit(Job::WatchRemote(command));
        }
        #[cfg(target_os = "android")]
        if let Some(asked_at) = self.pending_auto_scan {
            if bern::platform::all_files_allowed() {
                self.pending_auto_scan = None;
                let _ = self.submit(Job::AutoScanLocal);
            } else if asked_at.elapsed() >= std::time::Duration::from_secs(600) {
                self.pending_auto_scan = None;
            }
        }
        self.quiet = !self.changed.swap(false, Ordering::Acquire);
        if self.quiet {
            self.sync_live();
            return;
        }
        let (signed_in, netease, hot_search) = (self.state.login == Login::In, self.state.netease, self.state.hot_search);
        self.state = self.shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.sync_live();
        // The modules follow the account and the NetEase switch.
        if (self.state.login == Login::In) != signed_in {
            enji::emit::account_changed(!signed_in);
        }
        if self.state.netease != netease {
            enji::emit::netease_changed(self.state.netease);
        }
        if self.state.hot_search != hot_search {
            enji::emit::hot_search_changed(self.state.hot_search);
        }
    }

    fn quiet(&self) -> bool {
        self.quiet
    }
}

impl enji::Commands for EnjiEngine {
    fn refresh(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Refresh)
    }
    fn sign_in(&mut self) -> Result<(), CommandError> {
        self.submit(Job::SignIn)
    }
    fn cancel_sign_in(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CancelSignIn)
    }
    fn save_sign_in_code(&mut self) -> Result<(), CommandError> {
        self.submit(Job::SaveCode)
    }
    fn sign_out(&mut self) -> Result<(), CommandError> {
        self.submit(Job::SignOut)
    }
    fn open_cached(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Open(net::CACHED_LIST))
    }
    fn open_playlist(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::Open(id))
    }
    fn show_playlist(&mut self, list: Playlist) -> Result<(), CommandError> {
        self.submit(Job::Show(list))
    }
    fn close_playlist(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Close)
    }
    fn locate_current_in_playlist(&mut self) -> Result<(), CommandError> {
        self.submit(Job::LocateCurrentInPlaylist)
    }
    fn add_folder(&mut self, folder: MediaSource) -> Result<(), CommandError> {
        match bern::files::list(&folder.url) {
            Ok(_) => self.submit(Job::AddFolder(folder.url)),
            Err(_) => self.submit(Job::RefuseFolder),
        }
    }
    fn remove_folder(&mut self, key: i64) -> Result<(), CommandError> {
        self.submit(Job::RemoveFolder(place(key)?))
    }
    fn auto_scan_local(&mut self) -> Result<(), CommandError> {
        #[cfg(target_os = "android")]
        if !bern::platform::all_files_allowed() {
            self.pending_auto_scan = Some(std::time::Instant::now());
            if let Err(err) = bern::platform::ask_all_files() {
                self.pending_auto_scan = None;
                let _ = self.submit(Job::Fail(format!("鏃犳硶鎵撳紑瀛樺偍鏉冮檺璁剧疆锛歿}", err.message)));
            }
            return Ok(());
        }
        self.pending_auto_scan = None;
        self.submit(Job::AutoScanLocal)
    }
    fn rescan(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Rescan)
    }
    fn begin_matching(&mut self, source: Source, index: i64) -> Result<(), CommandError> {
        self.submit(Job::BeginMatching(source, place(index)?))
    }
    fn cancel_matching(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CancelMatching)
    }
    fn search_matching(&mut self, text: String) -> Result<(), CommandError> {
        self.submit(Job::SearchMatching(text))
    }
    fn choose_match(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::ChooseMatch(id))
    }
    fn unmatch(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Unmatch)
    }
    fn play_next(&mut self, source: Source, index: i64) -> Result<(), CommandError> {
        self.submit(Job::PlayNext(source, place(index)?))
    }
    fn add_to_queue(&mut self, source: Source, index: i64) -> Result<(), CommandError> {
        self.submit(Job::AddToQueue(source, place(index)?))
    }
    fn remove_from_queue(&mut self, index: i64) -> Result<(), CommandError> {
        self.submit(Job::RemoveFromQueue(place(index)?))
    }
    fn clear_play_next(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ClearPlayNext)
    }
    fn remove_history(&mut self, key: i64) -> Result<(), CommandError> {
        self.submit(Job::RemoveHistory(place(key)?))
    }
    fn clear_history(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ClearHistory)
    }
    fn choose_playlist(&mut self, source: Source, index: i64) -> Result<(), CommandError> {
        self.submit(Job::ChoosePlaylist(source, place(index)?))
    }
    fn cancel_choosing(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CancelChoosing)
    }
    fn add_to_playlist(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::AddToPlaylist(id))
    }
    fn remove_from_playlist(&mut self, index: i64) -> Result<(), CommandError> {
        self.submit(Job::RemoveFromPlaylist(place(index)?))
    }
    fn begin_naming(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Naming(true))
    }
    fn cancel_naming(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Naming(false))
    }
    fn create_playlist(&mut self, name: String) -> Result<(), CommandError> {
        if name.trim().is_empty() {
            return Err(CommandError::new("empty_name", "a playlist needs a name"));
        }
        self.submit(Job::CreatePlaylist(name.trim().to_string()))
    }
    fn ask_delete_playlist(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::AskDelete(id))
    }
    fn confirm_delete(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ConfirmDelete)
    }
    fn cancel_delete(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CancelDelete)
    }
    fn ask_delete_download(&mut self, url: String, title: String) -> Result<(), CommandError> {
        self.submit(Job::AskDeleteDownload { url, title })
    }
    fn confirm_delete_download(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ConfirmDeleteDownload)
    }
    fn cancel_delete_download(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CancelDeleteDownload)
    }
    fn play_playlist(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::PlayPlaylist(id))
    }
    fn set_netease(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetNetease(on))
    }
    fn set_online_info(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetOnlineInfo(on))
    }
    fn play(&mut self, source: Source, index: i64) -> Result<(), CommandError> {
        if index < 0 {
            return Err(CommandError::new("invalid_index", "the index starts at 0"));
        }
        self.submit(Job::Play(source, index as usize))
    }
    fn toggle(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Toggle)
    }
    fn next_song(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Next)
    }
    fn previous_song(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Previous)
    }
    fn seek(&mut self, progress: f64) -> Result<(), CommandError> {
        self.submit(Job::Seek(progress))
    }
    fn seek_line(&mut self, key: i64) -> Result<(), CommandError> {
        self.submit(Job::SeekLine(key))
    }
    fn set_volume(&mut self, volume: f64) -> Result<(), CommandError> {
        self.submit(Job::Volume(volume))
    }
    fn step_volume(&mut self, up: bool) -> Result<(), CommandError> {
        self.submit(Job::StepVolume(up))
    }
    fn enter_mini_window(&mut self) -> Result<(), CommandError> {
        self.submit(Job::EnterMiniWindow)
    }
    fn set_mini_window(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetMiniWindow(shown))
    }
    fn toggle_mini_window(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ToggleMiniWindow)
    }
    fn restore_from_mini(&mut self) -> Result<(), CommandError> {
        self.submit(Job::RestoreFromMini)
    }
    fn close_mini_window(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CloseMiniWindow)
    }
    fn toggle_mini_volume(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ToggleMiniVolume)
    }
    fn toggle_mini_playlist(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ToggleMiniPlaylist)
    }
    fn set_mini_window_blur(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetMiniWindowBlur(on))
    }
    fn set_mini_window_theme(&mut self, theme: MiniWindowTheme) -> Result<(), CommandError> {
        self.submit(Job::SetMiniWindowTheme(theme))
    }
    fn set_mini_window_lyric_effect(&mut self, effect: DesktopLyricEffect) -> Result<(), CommandError> {
        self.submit(Job::SetMiniWindowLyricEffect(effect))
    }
    fn set_ui_font(&mut self, family: String) -> Result<(), CommandError> {
        self.submit(Job::SetUiFont(family))
    }
    fn set_lyric_font(&mut self, family: String) -> Result<(), CommandError> {
        self.submit(Job::SetLyricFont(family))
    }
    fn set_track_font(&mut self, family: String) -> Result<(), CommandError> {
        self.submit(Job::SetTrackFont(family))
    }
    fn import_font(&mut self, file: MediaSource) -> Result<(), CommandError> {
        self.submit(Job::ImportFont(file.url))
    }
    fn remove_custom_font(&mut self, file: String) -> Result<(), CommandError> {
        self.submit(Job::RemoveCustomFont(file))
    }
    fn set_loudness_enabled(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetLoudnessEnabled(on))
    }
    fn set_loudness_provider(&mut self, id: String) -> Result<(), CommandError> {
        self.submit(Job::SetLoudnessProvider(id))
    }
    fn toggle_mute(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ToggleMute)
    }
    fn browse_lyrics(&mut self, active: bool) -> Result<(), CommandError> {
        self.submit(Job::Browse(active))
    }
    fn play_queued(&mut self, index: i64) -> Result<(), CommandError> {
        if index < 0 {
            return Err(CommandError::new("invalid_index", "the index starts at 0"));
        }
        self.submit(Job::PlayQueued(index as usize))
    }
    fn next_mode(&mut self) -> Result<(), CommandError> {
        self.submit(Job::NextMode)
    }
    fn set_mode(&mut self, mode: enji::PlayMode) -> Result<(), CommandError> {
        self.submit(Job::SetMode(mode))
    }
    fn show_panel(&mut self, panel: Panel) -> Result<(), CommandError> {
        self.submit(Job::ShowPanel(panel))
    }
    fn toggle_panel(&mut self, panel: Panel) -> Result<(), CommandError> {
        self.submit(Job::TogglePanel(panel))
    }
    fn set_comments_enabled(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetCommentsEnabled(on))
    }
    fn set_details_enabled(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetDetailsEnabled(on))
    }
    fn more_comments(&mut self) -> Result<(), CommandError> {
        self.submit(Job::MoreComments)
    }
    fn set_quality(&mut self, quality: Quality) -> Result<(), CommandError> {
        self.submit(Job::SetQuality(quality))
    }
    fn set_cache_limit(&mut self, limit: enji::CacheLimit) -> Result<(), CommandError> {
        self.submit(Job::SetCacheLimit(limit))
    }
    fn auto_quality(&mut self) -> Result<(), CommandError> {
        self.submit(Job::AutoQuality)
    }
    fn show_playback_health(&mut self) -> Result<(), CommandError> {
        self.submit(Job::PlaybackHealth)
    }
    fn watch_clock(&mut self, visible: bool) -> Result<(), CommandError> {
        self.submit(Job::WatchClock(visible))
    }
    fn clear_cache(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ClearCache)
    }
    fn push_to_watch(&mut self) -> Result<(), CommandError> {
        self.submit(Job::PushWatchConfig)
    }
    fn load_watch_cache(&mut self) -> Result<(), CommandError> {
        self.submit(Job::LoadWatchCache)
    }
    fn delete_watch_cache(&mut self, keys: String) -> Result<(), CommandError> {
        self.submit(Job::DeleteWatchCache(keys))
    }
    fn set_order(&mut self, order: SongOrder) -> Result<(), CommandError> {
        self.submit(Job::SetOrder(order))
    }
    fn set_order_reversed(&mut self, reversed: bool) -> Result<(), CommandError> {
        self.submit(Job::SetOrderReversed(reversed))
    }
    fn set_show_plays(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetShowPlays(shown))
    }
    fn set_report_listening(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetReportListening(on))
    }
    fn set_usb_exclusive(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetUsbExclusive(on))
    }
    fn play_fm(&mut self) -> Result<(), CommandError> {
        self.submit(Job::PlayFm)
    }
    fn fm_dislike(&mut self) -> Result<(), CommandError> {
        self.submit(Job::FmDislike)
    }
    fn set_fm_on_start(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetFmOnStart(on))
    }
    fn set_together(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetTogether(on))
    }
    fn open_together(&mut self) -> Result<(), CommandError> {
        self.submit(Job::SetTogetherOpen(true))
    }
    fn close_together(&mut self) -> Result<(), CommandError> {
        self.submit(Job::SetTogetherOpen(false))
    }
    fn create_together(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CreateTogether)
    }
    fn join_together(&mut self, link: String) -> Result<(), CommandError> {
        self.submit(Job::JoinTogether(link))
    }
    fn leave_together(&mut self) -> Result<(), CommandError> {
        self.submit(Job::LeaveTogether)
    }
    fn copy_together_link(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CopyTogetherLink)
    }
    fn set_heart_mode(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetHeartMode(on))
    }
    fn set_default_playlist(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::SetDefaultPlaylist(id))
    }
    fn page_changed(&mut self, library: bool) -> Result<(), CommandError> {
        self.submit(Job::PageChanged(library))
    }
    fn set_show_translation(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetTranslation(shown))
    }
    fn set_show_furigana(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetFurigana(shown))
    }
    fn set_lyric_size(&mut self, size: LyricSize) -> Result<(), CommandError> {
        self.submit(Job::SetLyricSize(size))
    }
    fn step_lyric_size(&mut self, larger: bool) -> Result<(), CommandError> {
        self.submit(Job::StepLyricSize(larger))
    }
    fn set_lyric_align(&mut self, align: LyricAlign) -> Result<(), CommandError> {
        self.submit(Job::SetLyricAlign(align))
    }
    fn set_backdrop(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetBackdrop(shown))
    }
    fn set_low_power(&mut self, enabled: bool) -> Result<(), CommandError> {
        self.submit(Job::SetLowPower(enabled))
    }
    fn set_show_format(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetShowFormat(shown))
    }
    fn download(&mut self, source: Source, index: i64) -> Result<(), CommandError> {
        self.submit(Job::Download(source, place(index)?))
    }
    fn download_current(&mut self) -> Result<(), CommandError> {
        self.submit(Job::DownloadCurrent)
    }
    fn set_plugin_enabled(&mut self, id: String, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetPluginEnabled(id, on))
    }
    fn set_plugin_bool(&mut self, plugin: String, id: String, value: bool) -> Result<(), CommandError> {
        self.submit(Job::SetPluginBool(plugin, id, value))
    }
    fn set_plugin_number_position(&mut self, plugin: String, id: String, position: f64) -> Result<(), CommandError> {
        if !position.is_finite() || !(0.0..=1.0).contains(&position) {
            return Err(CommandError::new("invalid_position", "the slider position must be between 0 and 1"));
        }
        self.submit(Job::SetPluginNumberPosition(plugin, id, position))
    }
    fn set_plugin_choice(&mut self, plugin: String, id: String, value: String) -> Result<(), CommandError> {
        self.submit(Job::SetPluginChoice(plugin, id, value))
    }
    fn open_plugin_actions(&mut self, song: Song, player: bool) -> Result<(), CommandError> {
        self.submit(Job::OpenPluginActions(song, player))
    }
    fn close_plugin_actions(&mut self, token: i64) -> Result<(), CommandError> {
        self.submit(Job::ClosePluginActions(token))
    }
    fn run_plugin_action(&mut self, plugin: String, id: String, token: i64) -> Result<(), CommandError> {
        self.submit(Job::RunPluginAction(plugin, id, token))
    }
    fn remove_plugin(&mut self, id: String) -> Result<(), CommandError> {
        self.submit(Job::RemovePlugin(id))
    }
    fn open_account(&mut self) -> Result<(), CommandError> {
        self.submit(Job::OpenAccount)
    }
    fn set_top_range(&mut self, range: TopRange) -> Result<(), CommandError> {
        self.submit(Job::SetTopRange(range))
    }
    fn set_on_close(&mut self, action: CloseAction) -> Result<(), CommandError> {
        self.submit(Job::SetOnClose(action))
    }
    fn set_annual_report(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetAnnualReport(on))
    }
    fn open_report(&mut self, year: i64) -> Result<(), CommandError> {
        self.submit(Job::OpenReport(year))
    }
    fn close_report(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CloseReport)
    }
    fn open_plugins(&mut self) -> Result<(), CommandError> {
        self.submit(Job::SetPluginsOpen(true))
    }
    fn close_plugins(&mut self) -> Result<(), CommandError> {
        self.submit(Job::SetPluginsOpen(false))
    }
    fn load_offers(&mut self) -> Result<(), CommandError> {
        self.submit(Job::LoadOffers)
    }
    fn install_plugin(&mut self, id: String) -> Result<(), CommandError> {
        self.submit(Job::InstallPlugin(id))
    }
    fn import_plugin(&mut self, file: MediaSource) -> Result<(), CommandError> {
        self.submit(Job::ImportPlugin(file.url))
    }
    fn set_word_lyrics(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetWordLyrics(on))
    }

    fn set_hot_search(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetHotSearch(on))
    }
    fn set_cover_lyrics(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetCoverLyrics(shown))
    }
    fn set_desktop_lyrics(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetDesktopLyrics(shown))
    }
    fn set_desktop_lyrics_locked(&mut self, locked: bool) -> Result<(), CommandError> {
        self.submit(Job::SetDesktopLyricsLocked(locked))
    }
    fn set_desktop_lyric_value(&mut self, field: enji::DesktopLyricValue, value: f64) -> Result<(), CommandError> {
        if !value.is_finite() {
            return Err(CommandError::new("invalid_value", "expected a finite number"));
        }
        self.submit(Job::EditDesktopStyle(net::DesktopEdit::Number(field, value)))
    }
    fn set_desktop_lyric_color(&mut self, primary: bool, rgb: i64) -> Result<(), CommandError> {
        self.submit(Job::EditDesktopStyle(net::DesktopEdit::Color { primary, rgb }))
    }
    fn set_desktop_lyric_effect(&mut self, effect: enji::DesktopLyricEffect) -> Result<(), CommandError> {
        self.submit(Job::EditDesktopStyle(net::DesktopEdit::Effect(effect)))
    }
    fn set_bern_credit(&mut self, on: bool) -> Result<(), CommandError> {
        self.submit(Job::SetBernCredit(on))
    }
    fn open_bern_homepage(&mut self) -> Result<(), CommandError> {
        self.submit(Job::OpenBernHomepage)
    }
    fn check_update(&mut self) -> Result<(), CommandError> {
        self.submit(Job::CheckUpdate)
    }
    fn dismiss_update_modal(&mut self) -> Result<(), CommandError> {
        self.submit(Job::DismissUpdateModal)
    }
    fn open_update_release(&mut self) -> Result<(), CommandError> {
        self.submit(Job::OpenUpdateRelease)
    }
    fn open_github_repo(&mut self) -> Result<(), CommandError> {
        self.submit(Job::OpenGithubRepo)
    }
    fn set_speaker_lyrics(&mut self, shown: bool) -> Result<(), CommandError> {
        self.submit(Job::SetSpeakerLyrics(shown))
    }
    fn set_appearance(&mut self, appearance: Appearance) -> Result<(), CommandError> {
        self.submit(Job::SetAppearance(appearance))
    }
    fn set_web_ui_enabled(&mut self, enabled: bool) -> Result<(), CommandError> {
        self.submit(Job::SetWebUiEnabled(enabled))
    }
    fn set_web_ui_port(&mut self, port: String) -> Result<(), CommandError> {
        self.submit(Job::SetWebUiPort(port))
    }
    fn open_web_ui(&mut self) -> Result<(), CommandError> {
        self.submit(Job::OpenWebUi)
    }
    fn copy_web_ui_url(&mut self, url: String) -> Result<(), CommandError> {
        self.submit(Job::CopyWebUiUrl(url))
    }
    fn toggle_like(&mut self) -> Result<(), CommandError> {
        self.submit(Job::ToggleLike)
    }
    fn shuffle(&mut self, source: Source) -> Result<(), CommandError> {
        self.submit(Job::Shuffle(source))
    }
    fn open_album(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::OpenAlbum(id))
    }
    fn open_artist(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::OpenArtist(id))
    }
    fn open_user(&mut self, id: i64) -> Result<(), CommandError> {
        self.submit(Job::OpenUser(id))
    }
    fn back(&mut self) -> Result<(), CommandError> {
        self.submit(Job::Back)
    }
    fn set_detail_overlay(&mut self, active: bool) -> Result<(), CommandError> {
        self.submit(Job::SetDetailOverlay(active))
    }
    fn dismiss_error(&mut self) -> Result<(), CommandError> {
        self.submit(Job::DismissError)
    }
    fn set_songs(&mut self, source: Source, songs: Vec<Song>) -> Result<(), CommandError> {
        self.submit(Job::SetSongs(source, songs))
    }
    fn show_error(&mut self, message: String) -> Result<(), CommandError> {
        self.submit(Job::Fail(message))
    }
}

/// A place in a list, which starts at 0.
fn place(index: i64) -> Result<usize, CommandError> {
    usize::try_from(index).map_err(|_| CommandError::new("invalid_index", "the index starts at 0"))
}
