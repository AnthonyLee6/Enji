//! Watch-only streaming. The next song owns at most one suspended URLSession
//! transfer. Only the active song owns a cache writer or can publish Ready.
use super::watch_quality::{self, Link};
use super::{CACHED_LIST, Job, SourceLevel, TrackAddress, Worker, normalization, resolve_track};
use crate::{
    audio::Stream,
    audio_cache::{self, library},
    http::{Client, Response, StatusCode, header},
};
use enji_protocol::enji::{PlayMode, Quality, Song};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use tokio::{
    sync::mpsc::UnboundedSender,
    task::JoinHandle,
    time::{sleep, timeout},
};

const LEAD: f64 = 12.0;
const RECOVERY_LEAD: f64 = 20.0;
const PREFIX: usize = 384 * 1024;
const OPEN: Duration = Duration::from_secs(8);
const IDLE: Duration = Duration::from_secs(5);
const SLOW: Duration = Duration::from_secs(3);
const PREFETCH_WAIT: Duration = Duration::from_millis(1400);

fn fallback_delay(lead: Duration) -> Duration {
    // Even a long prefetch gets its full handoff window and a short head
    // start on a fresh connection before we try a different cached song.
    SLOW.saturating_sub(lead).max(PREFETCH_WAIT + Duration::from_millis(400))
}

// Owned by the worker select loop. On resume, completion or track change
// the wait is dropped instead of leaving a detached task to wake the watch.
pub(super) async fn hold_timeout(since: Option<Instant>) {
    if let Some(start) = since {
        tokio::time::sleep_until((start + Duration::from_secs(30)).into()).await;
    } else {
        std::future::pending::<()>().await;
    }
}

struct Prepared {
    track: TrackAddress,
    tier: Quality,
    fetching: Duration,
    unstable: bool,
    response: Response,
    total: Option<u64>,
    prefix: Vec<u8>,
}

struct Pending {
    id: i64,
    tier: Quality,
    since: Instant,
    task: JoinHandle<Result<Prepared, String>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub(super) struct Playback {
    pub(super) opening: Option<(u64, Instant)>,
    pub(super) link: Link,
    pub(super) recovery: crate::watch_session::Recovery,
    pub(super) held_since: Option<Instant>,
    active: Option<JoinHandle<()>>,
    next: Option<Pending>,
    attempted: bool,
    pub(super) reopened: bool,
    // Only natural transitions are allowed to substitute another cached song.
    pub(super) after_end: Option<i64>,
    pub(super) deferred: Option<i64>,
    substitute: bool,
}

impl Playback {
    // Cover time before Ready, including a stalled download task. Only
    // the owner of this token can time out the current selection.
    pub(super) fn opening_expired(&self, token: u64, now: Instant) -> bool {
        self.opening.is_some_and(|(id, since)| {
            id == token && now.saturating_duration_since(since) >= Duration::from_secs(20)
        })
    }

    pub(super) fn cancel_active(&mut self) {
        self.opening = None;
        if let Some(task) = self.active.take() {
            task.abort();
        }
    }

    pub(super) fn cancel_next(&mut self) {
        self.next = None;
        self.attempted = false;
    }

    pub(super) fn queue_changed(&mut self) {
        self.cancel_next();
        self.deferred = None;
        self.after_end = None;
    }

    pub(super) fn new_track(&mut self) {
        self.attempted = false;
        self.reopened = false;
        self.deferred = None;
    }

    pub(super) fn clear(&mut self) {
        self.cancel_active();
        *self = Self::default();
    }
}

impl Worker {
    fn watch_tier(&self) -> (Quality, bool) {
        self.shared.read(|s| {
            if s.watch_auto_quality {
                (self.watch.link.tier(), true)
            } else {
                (s.quality.clone(), false)
            }
        })
    }

    #[cfg(target_os = "watchos")]
    pub(super) fn hold_current(&mut self, position: f64) {
        self.watch.cancel_next();
        self.watch.held_since = self.stream.as_ref().filter(|s| !s.is_complete()).map(|_| Instant::now());
        self.paused = true;
        self.output_pending = None;
        self.position = position;
        self.resume.place(self.at, position);
        self.shared.update(|s| {
            s.buffering = false;
            s.playing = false;
        });
        self.show_now_playing(Some(position));
        self.tell_playback();
    }

    #[cfg(target_os = "watchos")]
    pub(super) fn watch_session_changed(&mut self, status: &crate::audio::Status) -> bool {
        let detached = status.route_lost_while_loading && self.shared.read(|s| s.buffering);
        if self.left_at.is_some() || self.queue.is_empty() {
            return false;
        }
        let lost = status.external_pause == Some(self.token);
        if detached || (lost && (!status.active || status.error_token == Some(self.token))) {
            if status.error_token == Some(self.token) {
                crate::watch_health::HEALTH.output_failed();
            }
            self.stop_loading();
            if let Some(message) = &status.error {
                self.shared.fail(message.clone());
            }
            return true;
        }
        if status.token != Some(self.token) || (!lost && status.session_events.is_empty()) {
            return false;
        }
        let was_playing = !self.paused && self.shared.read(|s| s.playing);
        if lost && !self.paused {
            // The audio thread has already paused. Leave the decoder, live
            // cache file, track token and queue intact across a short interruption.
            self.hold_current(status.position);
        }
        if self.watch.recovery.observe(
            self.token,
            was_playing,
            &status.session_events,
            status.same_headphones,
            Instant::now(),
        ) && self.paused
            && status.active
            && self.stream.is_some()
        {
            self.watch.held_since = None;
            self.paused = false;
            self.output_pending = Some((self.token, Instant::now()));
            self.shared.update(|s| s.buffering = true);
            self.audio.resume_headphones(self.token);
            return true;
        }
        // If resumption wasn't appropriate, restore the paused system card
        // after the other app gives up focus. Do not activate audio for this.
        if !lost
            && self.paused
            && status
                .session_events
                .iter()
                .any(|event| matches!(event, crate::watch_session::Event::Ended { .. }))
        {
            self.show_now_playing(None);
        }
        lost
    }

    pub(super) fn stop_loading(&mut self) {
        let from = self.start_at.unwrap_or(self.position);
        self.watch.cancel_next();
        self.audio.pause();
        self.reset_source();
        self.paused = true;
        self.show_left(from, true);
        self.shared.update(|s| {
            s.buffering = false;
            s.playing = false;
        });
        self.show_now_playing(None);
        self.tell_playback();
    }

    /// A truncated transfer is not a natural track end. If byte-range
    /// recovery was impossible, reopen at the last valid position once.
    pub(super) fn watch_interrupted(&mut self, status: &crate::audio::Status) -> bool {
        let ended = status.ended == Some(self.token);
        let failed = status.error_token == Some(self.token);
        if (!ended && !failed)
            || status.external_pause == Some(self.token)
            || self.paused
            || self.left_at.is_some()
        {
            return false;
        }
        let Some(stream) = &self.stream else {
            return false;
        };
        let Some(song) = self.queue.get(self.at) else {
            return false;
        };
        let from = if status.token == Some(self.token) {
            self.position.max(status.position)
        } else {
            self.position
        };
        let cut_short = ended && song.seconds > from + 5.0 && !self.shared.read(|s| s.preview);
        if !stream.failed() && !cut_short {
            return false;
        }
        if !self.watch.reopened
            && self.queue_list != CACHED_LIST
            && song.id > 0
            && song.file.is_empty()
            && !stream.is_complete()
        {
            self.watch.reopened = true;
            self.watch.link.observe(0);
            self.watch.cancel_next();
            self.reload_at(song.clone(), from);
        } else {
            self.position = from;
            self.stop_loading();
            self.shared.fail("播放中断，已保留进度，点播放重试");
        }
        true
    }

    /// The displayed queue already accounts for inserted songs and shuffling.
    /// A new shuffle round isn't predictable, so don't guess at the boundary.
    pub(super) fn prepare_next(&mut self, remaining: f64) {
        let recovering = self.watch.deferred.is_some();
        let lead = if recovering { RECOVERY_LEAD } else { LEAD };
        if self.watch.attempted
            || self.queue_list == CACHED_LIST
            || self.paused
            || self.queue.len() < 2
            || self.room.is_some()
            || self.in_fm()
            || !(0.0..=lead).contains(&remaining)
            || (remaining > 6.0 && crate::watch_health::HEALTH.changing_scene())
            || !self.stream.as_ref().is_some_and(Stream::is_complete)
        {
            return;
        }
        self.watch.attempted = true;
        let Some(song) = self.shared.read(|s| {
            if !s.netease || s.preview || s.mode == PlayMode::RepeatOne {
                return None;
            }
            let target = if let Some(id) = self.watch.deferred {
                self.queue.iter().find(|song| song.id == id)?
            } else {
                if s.mode == PlayMode::Shuffle
                    && self.play_next_count == 0
                    && self.shuffle.position + 1 >= self.shuffle.order.len()
                {
                    return None;
                }
                s.queue.get(1)?
            };
            (target.id > 0
                && target.id != s.current_id
                && target.file.is_empty()
                && !target.unavailable)
                .then(|| target.clone())
        }) else {
            return;
        };
        let (tier, automatic) = self.watch_tier();
        let cached = if automatic {
            library::automatic(song.id).is_some()
        } else {
            library::present(song.id, &tier)
        };
        if cached {
            return;
        }
        let http = self.http.clone();
        let (id, quality) = (song.id, tier.clone());
        let task = tokio::spawn(async move {
            let quality = watch_quality::for_download(quality, automatic).await;
            let budget = if recovering { OPEN * 2 } else { OPEN };
            timeout(budget, prepare(&http, &song, &quality, true))
                .await
                .map_err(|_| "预缓冲超时".to_owned())?
        });
        self.watch.next = Some(Pending {
            id,
            tier,
            since: Instant::now(),
            task,
        });
    }

    pub(super) fn load_watch(&mut self, song: Song) {
        let (tier, automatic) = self.watch_tier();
        let token = self.token;
        self.watch.opening = Some((token, Instant::now()));
        crate::watch_health::HEALTH.opening();
        let jobs = self.jobs.clone();
        let previous = self.watch.after_end.take();
        let offline = self.queue_list == CACHED_LIST;
        let substitute = std::mem::take(&mut self.watch.substitute);
        let pending = self.watch.next.take().filter(|p| {
            p.id == song.id && p.tier == tier && p.since.elapsed() < Duration::from_secs(25)
        });
        // Walk the cache once, best first. A hit needs neither a battery
        // reading nor an online request, even for a legacy bitrate.
        let preferred = if automatic || substitute { &Quality::Hires } else { &tier };
        if let Some((path, actual)) =
            library::find(song.id, preferred, offline || automatic || substitute)
        {
            play_file(&jobs, token, path, actual);
            return;
        }
        if offline || substitute || !self.shared.read(|s| s.netease) {
            let _ = jobs.send(Job::Failed {
                token,
                message: "缓存已清理，请重新打开已缓存列表".into(),
            });
            return;
        }
        let http = self.http.clone();
        self.watch.active = Some(tokio::spawn(async move {
            let lead = pending
                .as_ref()
                .map_or(Duration::ZERO, |p| p.since.elapsed());
            let opening = acquire(&http, &song, &tier, pending, automatic);
            tokio::pin!(opening);
            // Give automatic transitions a local escape route on a slow handoff.
            // A foreground selection and a resumed song always keep their identity.
            let mut checked = false;
            let result = tokio::select! {
                biased;
                result = &mut opening => result,
                _ = sleep(fallback_delay(lead)), if previous.is_some() => {
                    checked = true;
                    let _ = jobs.send(Job::WatchRate { token, bytes_per_sec: 0 });
                    fallback(&jobs, token, previous).await;
                    opening.await
                }
            };
            match result {
                Ok(prepared) => play_stream(&http, &jobs, token, &song, prepared).await,
                Err(message) => {
                    if transient(&message) {
                        let _ = jobs.send(Job::WatchRate {
                            token,
                            bytes_per_sec: 0,
                        });
                    }
                    if let Some(available) = library::automatic(song.id)
                        && let Some((path, actual)) = library::find(song.id, &available, false)
                    {
                        play_file(&jobs, token, path, actual);
                        return;
                    }
                    if !checked && previous.is_some() && transient(&message) {
                        fallback(&jobs, token, previous).await;
                    }
                    let message = if transient(&message) {
                        "网络暂不可用，点播放重试或打开「已缓存」".to_owned()
                    } else {
                        message
                    };
                    let _ = jobs.send(Job::Failed { token, message });
                }
            }
        }));
    }

    pub(super) fn substitute_cached(&mut self, token: u64, previous: i64, ids: HashSet<i64>) {
        if self.token != token
            || self.paused
            || self.stream.is_some()
            || self.queue_list == CACHED_LIST
            || self.room.is_some()
            || self.play_next_count > 0
            || self.in_fm()
        {
            return;
        }
        let Some(wanted) = self.queue.get(self.at).map(|song| song.id) else {
            return;
        };
        // A different cached quality of the requested song is always
        // preferable to a substitute. Invalidate the slower online job.
        if ids.contains(&wanted) {
            self.watch.substitute = true;
            self.reload_at(self.queue[self.at].clone(), self.start_at.unwrap_or(0.0));
            return;
        }
        let index = self.shared.read(|s| {
            if s.mode == PlayMode::RepeatOne {
                return None;
            }
            cached_candidate(&s.queue, &ids, previous, wanted)
        });
        if let Some(index) = index.filter(|&i| i < self.queue.len()) {
            self.watch.substitute = true;
            self.start(index);
            self.watch.deferred = Some(wanted);
        }
    }
}

fn cached_candidate(
    queue: &[Song],
    ids: &HashSet<i64>,
    previous: i64,
    wanted: i64,
) -> Option<usize> {
    // On repeated offline transitions walk forward from the last substitute
    // instead of alternating between the same two cached songs.
    let first = queue
        .iter()
        .position(|s| s.id == previous)
        .map_or(0, |i| i + 1);
    queue[first..]
        .iter()
        .chain(&queue[..first])
        .find(|s| s.id != previous && s.id != wanted && !s.unavailable && ids.contains(&s.id))
        .and_then(|s| usize::try_from(s.index).ok())
}

async fn fallback(jobs: &UnboundedSender<Job>, token: u64, previous: Option<i64>) {
    if let Some(previous) = previous
        && let Ok(ids) = tokio::task::spawn_blocking(library::ids).await
        && !ids.is_empty()
    {
        let _ = jobs.send(Job::WatchFallback {
            token,
            previous,
            ids,
        });
    }
}

fn play_file(jobs: &UnboundedSender<Job>, token: u64, path: std::path::PathBuf, tier: Quality) {
    let label = super::quality_label(audio_cache::quality_tag(&tier));
    let _ = jobs.send(Job::Ready {
        token,
        stream: Stream::cached(path),
        cached: Some(tier),
        preview: false,
        lines: Vec::new(),
        format: format!("{label} · 本机"),
    });
}

fn transient(message: &str) -> bool {
    #[cfg(target_os = "watchos")]
    if watchos_http::is_transient_network_error(message) {
        return true;
    }
    message.contains("code -1001") || message.contains("code -1005")
}

async fn prepare(
    http: &Client,
    song: &Song,
    tier: &Quality,
    warm: bool,
) -> Result<Prepared, String> {
    let requested = Instant::now();
    let track = resolve_track(&enji_kit::client(), song, tier).await?;
    let started = Instant::now();
    let mut response = http
        .get(&track.url)
        .header("Accept-Encoding", "identity")
        .send()
        .await
        .and_then(Response::error_for_status)
        .map_err(|e| format!("音频连接失败：{e}"))?;
    if response.status() != StatusCode::OK || response.headers().contains_key(header::CONTENT_RANGE)
    {
        return Err("音频响应不完整（code -1005）".into());
    }
    // Some clients report remaining bytes once chunk() has been called.
    let total = response.content_length();
    let target = PREFIX.max(Stream::start_bytes(total, song.seconds));
    let mut prefix = Vec::with_capacity(if warm { target } else { 0 });
    // Wait for actual data, not merely HTTP headers, before handing off.
    loop {
        match response.chunk().await.map_err(|e| e.to_string())? {
            Some(chunk) => prefix.extend_from_slice(&chunk),
            None if prefix.is_empty() => return Err("音源为空（code -1005）".into()),
            None => break,
        }
        if !prefix.is_empty() && (!warm || prefix.len() >= target) {
            break;
        }
    }
    #[cfg(target_os = "watchos")]
    if warm {
        response.suspend();
    }
    Ok(Prepared {
        tier: tier.clone(),
        fetching: started.elapsed(),
        unstable: requested.elapsed() >= SLOW,
        track,
        response,
        total,
        prefix,
    })
}

async fn acquire(
    http: &Client,
    song: &Song,
    tier: &Quality,
    pending: Option<Pending>,
    automatic: bool,
) -> Result<Prepared, String> {
    let had_prefetch = pending.is_some();
    if let Some(mut pending) = pending
        && let Ok(Ok(Ok(prepared))) = timeout(PREFETCH_WAIT, &mut pending.task).await
    {
        #[cfg(target_os = "watchos")]
        prepared.response.resume();
        return Ok(prepared);
    }
    // The per-attempt deadline includes metadata, DNS, connection and first byte.
    let floor = if automatic { &Quality::Exhigh } else { tier };
    let selected = if had_prefetch {
        floor.clone()
    } else {
        watch_quality::for_download(tier.clone(), automatic).await
    };
    let budget = first_attempt(&selected, automatic);
    match open(http, song, &selected, budget).await {
        Err(e) if transient(&e) => {
            sleep(Duration::from_millis(if automatic { 400 } else { 1200 })).await;
            let mut recovered = open(http, song, floor, OPEN).await?;
            recovered.unstable = true;
            Ok(recovered)
        }
        Ok(mut prepared) => {
            prepared.unstable |= had_prefetch;
            Ok(prepared)
        }
        result => result,
    }
}

fn first_attempt(tier: &Quality, automatic: bool) -> Duration {
    if automatic && matches!(tier, Quality::Hires | Quality::Lossless) {
        Duration::from_secs(4)
    } else {
        OPEN
    }
}

async fn open(http: &Client, song: &Song, tier: &Quality, budget: Duration) -> Result<Prepared, String> {
    timeout(budget, prepare(http, song, tier, false))
        .await
        .unwrap_or_else(|_| Err("网络连接超时（code -1001）".into()))
}

fn valid_range(range: &str, offset: u64, size: u64) -> bool {
    let Some((span, total)) = range.strip_prefix("bytes ").and_then(|s| s.split_once('/')) else {
        return false;
    };
    let Some((first, last)) = span.split_once('-') else {
        return false;
    };
    offset < size
        && first.parse().ok() == Some(offset)
        && last.parse().ok() == Some(size - 1)
        && total.parse().ok() == Some(size)
}

/// Never append a full response or a different encoding to a partial file.
async fn resume(
    http: &Client,
    url: &str,
    size: u64,
    offset: u64,
    etag: Option<&str>,
) -> Option<Response> {
    let mut request = http
        .get(url)
        .header("Accept-Encoding", "identity")
        .header("Range", format!("bytes={offset}-"));
    if let Some(tag) = etag {
        request = request.header("If-Range", tag);
    }
    let response = timeout(Duration::from_secs(5), request.send())
        .await
        .ok()?
        .ok()?;
    let range = response
        .headers()
        .get(header::CONTENT_RANGE)?
        .to_str()
        .ok()?;
    if response.status() != StatusCode::PARTIAL_CONTENT
        || !valid_range(range, offset, size)
        || response
            .content_length()
            .is_some_and(|len| len != size - offset)
        || etag.is_some_and(|tag| {
            response
                .headers()
                .get(header::ETAG)
                .and_then(|v| v.to_str().ok())
                != Some(tag)
        })
    {
        return None;
    }
    Some(response)
}

async fn play_stream(
    http: &Client,
    jobs: &UnboundedSender<Job>,
    token: u64,
    song: &Song,
    prepared: Prepared,
) {
    let resumed = Instant::now();
    let input_gaps = crate::watch_health::HEALTH.input_gaps();
    let Prepared {
        tier,
        fetching,
        unstable,
        track,
        mut response,
        total,
        prefix,
    } = prepared;
    // A slow start or a retry isn't evidence for an upgrade, even if
    // the remaining bytes arrive in a single burst.
    if unstable {
        let _ = jobs.send(Job::WatchRate { token, bytes_per_sec: 0 });
    }
    let tag = response
        .headers()
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.starts_with('"') && v.ends_with('"'))
        .map(str::to_owned);
    let key = track
        .key
        .or_else(|| normalization::etag_key(song.id, &response));
    let _ = jobs.send(Job::SourcePrepared {
        token,
        level: SourceLevel::new(key, None, track.preview),
    });
    let mut sink = track
        .cache_quality
        .as_ref()
        .filter(|_| !track.preview)
        .and_then(|actual| audio_cache::begin_stream_cache(song.id, actual));
    let file = sink.as_ref().and_then(audio_cache::StreamSink::reader);
    let stream = Stream::watch(total, song.seconds, file);
    stream.cache_chunk(&prefix, sink.as_mut());
    let format = match &track.cache_quality {
        Some(actual) => format!(
            "{} · {}",
            super::quality_label(audio_cache::quality_tag(actual)),
            track.format
        ),
        None => track.format,
    };
    let tier = track.cache_quality.unwrap_or(tier);
    if jobs
        .send(Job::Ready {
            token,
            stream: stream.clone(),
            preview: track.preview,
            lines: Vec::new(),
            format,
            cached: Some(tier.clone()),
        })
        .is_err()
    {
        return;
    }
    let mut offset = prefix.len() as u64;
    drop(prefix);
    let mut attempts = 0;
    while !stream.cancelled() {
        match timeout(IDLE, response.chunk()).await {
            Ok(Ok(Some(bytes))) => {
                offset += bytes.len() as u64;
                stream.cache_chunk(&bytes, sink.as_mut());
            }
            Ok(Ok(None)) if total.is_none_or(|n| n == offset) => {
                stream.finish();
                if !stream.is_complete() || stream.cancelled() {
                    return;
                }
                if sink.is_some_and(|s| s.finish()) {
                    library::save(song, &tier);
                    let _ = jobs.send(Job::PruneCache);
                }
                if !track.preview {
                    if !unstable && let Some(bytes_per_sec) = watch_quality::sample(
                        offset,
                        fetching + resumed.elapsed(),
                        attempts > 0 || crate::watch_health::HEALTH.input_gaps() != input_gaps,
                    ) {
                        let _ = jobs.send(Job::WatchRate {
                            token,
                            bytes_per_sec,
                        });
                    }
                    let _ = jobs.send(Job::SourceComplete { token, stream });
                }
                return;
            }
            _ => {
                drop(response);
                if stream.cancelled() {
                    return;
                }
                let mut restored = None;
                if let Some(size) = total.filter(|n| offset < *n) {
                    while attempts < 2 && restored.is_none() && !stream.cancelled() {
                        attempts += 1;
                        sleep(Duration::from_millis(400 * attempts)).await;
                        if stream.cancelled() {
                            return;
                        }
                        restored = resume(http, &track.url, size, offset, tag.as_deref()).await;
                    }
                }
                if stream.cancelled() {
                    return;
                }
                let Some(next) = restored else {
                    stream.fail();
                    let _ = jobs.send(Job::SourceIncomplete { token });
                    return;
                };
                response = next;
            }
        }
    }
}

#[cfg(all(test, not(target_os = "watchos")))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    fn song(id: i64, index: usize) -> Song {
        enji_kit::convert::song_from_json(&serde_json::json!({"id": id}), index)
    }

    #[test]
    fn watch_fallback_leaves_time_for_an_inflight_prefetch() {
        assert_eq!(fallback_delay(Duration::ZERO), SLOW);
        assert_eq!(fallback_delay(Duration::from_secs(1)), SLOW - Duration::from_secs(1));
        for lead in [
            Duration::from_secs(2),
            SLOW,
            Duration::from_secs_f64(LEAD),
            Duration::from_secs_f64(RECOVERY_LEAD),
        ] {
            let delay = fallback_delay(lead);
            assert!(delay > PREFETCH_WAIT && delay <= SLOW, "{lead:?} lead left {delay:?}");
        }
    }

    #[test]
    fn watch_short_first_attempt_is_only_for_automatic_lossless_streams() {
        for tier in [Quality::Hires, Quality::Lossless] {
            assert_eq!(first_attempt(&tier, true), Duration::from_secs(4));
            assert_eq!(first_attempt(&tier, false), OPEN);
        }
        assert_eq!(first_attempt(&Quality::Exhigh, true), OPEN);
    }

    #[test]
    fn watch_open_deadline_is_scoped_to_the_current_request() {
        let now = Instant::now();
        let mut playback = Playback { opening: Some((3, now)), ..Playback::default() };
        let late = now + Duration::from_secs(20);
        assert!(!playback.opening_expired(3, late - Duration::from_millis(1)));
        assert!(!playback.opening_expired(4, late));
        assert!(playback.opening_expired(3, late));
        playback.cancel_active();
        assert!(!playback.opening_expired(3, late));
    }

    #[tokio::test]
    async fn watch_pause_deadline_does_not_restart_and_clears_on_resume() {
        let budget = Duration::from_millis(30);
        let now = Instant::now();
        assert!(timeout(budget, hold_timeout(Some(now))).await.is_err());
        assert!(timeout(budget, hold_timeout(None)).await.is_err());
        let expired = now - Duration::from_secs(31);
        timeout(budget, hold_timeout(Some(expired))).await.unwrap();
    }

    #[tokio::test]
    async fn watch_detach_releases_active_and_prebuffer_jobs() {
        let (active, closed) = tokio::sync::oneshot::channel::<()>();
        let (next, cancelled) = tokio::sync::oneshot::channel::<()>();
        let mut playback = Playback {
            active: Some(tokio::spawn(async move {
                let _keep = active;
                std::future::pending().await
            })),
            next: Some(Pending {
                id: 1,
                tier: Quality::Lossless,
                since: Instant::now(),
                task: tokio::spawn(async move {
                    let _keep = next;
                    std::future::pending().await
                }),
            }),
            ..Default::default()
        };
        tokio::task::yield_now().await;
        playback.cancel_next();
        playback.cancel_active();
        assert!(
            timeout(Duration::from_secs(1), closed)
                .await
                .unwrap()
                .is_err()
        );
        assert!(
            timeout(Duration::from_secs(1), cancelled)
                .await
                .unwrap()
                .is_err()
        );
        assert!(playback.next.is_none() && playback.active.is_none());
    }

    #[test]
    fn watch_fallback_walks_the_display_order_and_skips_missing_songs() {
        let mut queue = vec![song(7, 2), song(8, 1), song(9, 0), song(10, 3), song(11, 4)];
        queue[1].unavailable = true;
        let ids = HashSet::from([7, 8, 9, 10, 11]);
        assert_eq!(cached_candidate(&queue, &ids, 11, 7), Some(0));
        assert_eq!(cached_candidate(&queue, &ids, 9, 7), Some(3));
        assert_eq!(cached_candidate(&queue, &ids, 10, 7), Some(4));
        assert_eq!(
            cached_candidate(&queue, &HashSet::from([7, 8, 9]), 9, 7),
            None
        );
        assert_eq!(cached_candidate(&[], &ids, 7, 8), None);
    }

    fn server(replies: Vec<&'static str>) -> (String, thread::JoinHandle<Vec<String>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/song", server.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut requests = vec![];
            for reply in replies {
                let (mut socket, _) = server.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut req = String::new();
                while !req.ends_with("\r\n\r\n") && reader.read_line(&mut req).unwrap() != 0 {}
                requests.push(req.to_ascii_lowercase());
                write!(socket, "HTTP/1.1 {reply}").unwrap();
            }
            requests
        });
        (url, handle)
    }

    #[tokio::test]
    async fn watch_slow_open_cannot_upgrade_after_a_fast_burst() {
        let http = Client::builder().no_proxy().build().unwrap();
        let (url, mock) = server(vec!["200 OK\r\nConnection: close\r\nContent-Length: 1\r\n\r\nx"]);
        let response = http.get(&url).send().await.unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let prefix = vec![0; 600 * 1024];
        let total = Some(prefix.len() as u64 + 1);
        let track = TrackAddress {
            url,
            preview: false,
            format: String::new(),
            key: None,
            cache_quality: None,
        };
        play_stream(&http, &tx, 11, &song(12, 0), Prepared {
            tier: Quality::Exhigh,
            fetching: Duration::from_millis(5),
            unstable: true,
            track,
            response,
            total,
            prefix,
        }).await;
        let mut samples = Vec::new();
        let mut complete = false;
        while let Ok(job) = rx.try_recv() {
            match job {
                Job::WatchRate { token: 11, bytes_per_sec } => samples.push(bytes_per_sec),
                Job::SourceComplete { token: 11, .. } => complete = true,
                _ => {}
            }
        }
        assert!(complete);
        assert_eq!(samples, [0]);
        assert_eq!(mock.join().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn watch_interrupted_transfer_continues_at_exact_byte_offset() {
        let http = Client::builder().no_proxy().build().unwrap();
        let (url, mock) = server(vec![
            "200 OK\r\nConnection: close\r\nETag: \"one\"\r\nContent-Length: 10\r\n\r\nabc",
            "206 Partial Content\r\nConnection: close\r\nETag: \"one\"\r\nContent-Range: bytes 3-9/10\r\nContent-Length: 7\r\n\r\ndefghij",
        ]);
        let mut response = http.get(&url).send().await.unwrap();
        let total = response.content_length();
        let prefix = response.chunk().await.unwrap().unwrap().to_vec();
        let track = TrackAddress {
            url,
            preview: false,
            format: String::new(),
            key: None,
            cache_quality: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        play_stream(
            &http,
            &tx,
            3,
            &song(12, 0),
            Prepared {
                tier: Quality::Exhigh,
                fetching: Duration::ZERO,
                unstable: false,
                track,
                response,
                total,
                prefix,
            },
        )
        .await;
        let mut ready = false;
        let mut complete = false;
        while let Ok(job) = rx.try_recv() {
            match job {
                Job::Ready {
                    token: 3, stream, ..
                } => {
                    assert!(!ready);
                    ready = true;
                    assert_eq!(stream.complete_bytes().unwrap().as_slice(), b"abcdefghij");
                }
                Job::SourceComplete { token: 3, .. } => complete = true,
                Job::SourceIncomplete { .. } | Job::Failed { .. } => {
                    panic!("unexpected playback error")
                }
                _ => {}
            }
        }
        assert!(ready && complete);
        let requests = mock.join().unwrap();
        assert!(requests[1].contains("range: bytes=3-\r\n"));
        assert!(requests[1].contains("if-range: \"one\"\r\n"));
    }

    #[tokio::test]
    async fn watch_resume_rejects_ignored_range_changed_file_and_bad_offsets() {
        let http = Client::builder().no_proxy().build().unwrap();
        let (url, mock) = server(vec![
            "200 OK\r\nConnection: close\r\nETag: \"one\"\r\nContent-Length: 10\r\n\r\nabcdefghij",
            "206 Partial Content\r\nConnection: close\r\nETag: \"two\"\r\nContent-Range: bytes 3-9/10\r\nContent-Length: 7\r\n\r\ndefghij",
        ]);
        for _ in 0..2 {
            assert!(resume(&http, &url, 10, 3, Some("\"one\"")).await.is_none());
        }
        mock.join().unwrap();
        for range in [
            "bytes 0-9/10",
            "bytes 3-8/10",
            "bytes 3-9/11",
            "bytes 3-9/*",
            "garbage",
        ] {
            assert!(!valid_range(range, 3, 10));
        }
    }

    #[tokio::test]
    async fn watch_cancel_stops_download_without_resuming_or_completing() {
        let http = Client::builder().no_proxy().build().unwrap();
        let (url, mock) = server(vec![
            "200 OK\r\nConnection: close\r\nETag: \"one\"\r\nContent-Length: 10\r\n\r\nabc",
        ]);
        let mut response = http.get(&url).send().await.unwrap();
        let total = response.content_length();
        let prefix = response.chunk().await.unwrap().unwrap().to_vec();
        let track = TrackAddress {
            url,
            preview: false,
            format: String::new(),
            key: None,
            cache_quality: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = tokio::spawn(async move {
            play_stream(
                &http,
                &tx,
                4,
                &song(13, 0),
                Prepared {
                    tier: Quality::Exhigh,
                    fetching: Duration::ZERO,
                    unstable: false,
                    track,
                    response,
                    total,
                    prefix,
                },
            )
            .await;
        });
        let stream = loop {
            match timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap() {
                Job::Ready { token: 4, stream, .. } => break stream,
                _ => {}
            }
        };
        stream.cancel();
        timeout(Duration::from_secs(2), job).await.unwrap().unwrap();
        assert!(!stream.is_complete());
        assert!(stream.cancelled());
        while let Ok(other) = rx.try_recv() {
            assert!(
                !matches!(other, Job::SourceComplete { .. } | Job::SourceIncomplete { .. }),
                "cancelled stream must not emit completion or error"
            );
        }
        assert_eq!(mock.join().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn watch_unrecoverable_disconnect_marks_stream_failed_and_incomplete() {
        let http = Client::builder().no_proxy().build().unwrap();
        let (url, mock) = server(vec![
            "200 OK\r\nConnection: close\r\nETag: \"one\"\r\nContent-Length: 10\r\n\r\nabc",
            "503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            "200 OK\r\nConnection: close\r\nETag: \"one\"\r\nContent-Length: 10\r\n\r\nabcdefghij",
        ]);
        let mut response = http.get(&url).send().await.unwrap();
        let total = response.content_length();
        let prefix = response.chunk().await.unwrap().unwrap().to_vec();
        let track = TrackAddress {
            url,
            preview: false,
            format: String::new(),
            key: None,
            cache_quality: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        play_stream(
            &http,
            &tx,
            5,
            &song(14, 0),
            Prepared {
                tier: Quality::Exhigh,
                fetching: Duration::ZERO,
                unstable: false,
                track,
                response,
                total,
                prefix,
            },
        )
        .await;
        let mut ready_stream = None;
        let mut incomplete = false;
        while let Ok(job) = rx.try_recv() {
            match job {
                Job::Ready { token: 5, stream, .. } => ready_stream = Some(stream),
                Job::SourceIncomplete { token: 5 } => incomplete = true,
                Job::SourceComplete { .. } => panic!("incomplete transfer must not complete"),
                _ => {}
            }
        }
        let stream = ready_stream.unwrap();
        assert!(incomplete);
        assert!(stream.failed() && !stream.is_complete());
        assert_eq!(mock.join().unwrap().len(), 3);
    }
}
