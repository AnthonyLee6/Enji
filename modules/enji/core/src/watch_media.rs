//! MPRemoteCommand callbacks may run on a thread without Bern's thread-local
//! waker. Deliver directly to the worker, even with the screen and timers off.
//! Only watch_audio owns AVAudioSession. Publishing metadata must never activate it.
use crate::net::Job;
use bern::now_playing::{Command, NowPlaying};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, ProtocolObject},
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSData, NSMutableDictionary, NSNumber, NSString};
use objc2_media_player::{
    MPChangePlaybackPositionCommandEvent, MPFeedbackCommandEvent, MPMediaItemArtwork,
    MPMediaItemPropertyAlbumTitle, MPMediaItemPropertyArtist, MPMediaItemPropertyArtwork,
    MPMediaItemPropertyPlaybackDuration, MPMediaItemPropertyTitle, MPNowPlayingInfoCenter,
    MPNowPlayingInfoPropertyElapsedPlaybackTime, MPNowPlayingInfoPropertyPlaybackRate,
    MPRemoteCommand, MPRemoteCommandCenter, MPRemoteCommandEvent, MPRemoteCommandHandlerStatus,
};
use std::{ptr::NonNull, sync::Once};
use tokio::sync::mpsc::UnboundedSender;

fn bind(
    target: &MPRemoteCommand,
    jobs: &UnboundedSender<Job>,
    decode: impl Fn(NonNull<MPRemoteCommandEvent>) -> Command + Send + Sync + 'static,
) {
    let jobs = jobs.clone();
    let block = RcBlock::new(move |event: NonNull<MPRemoteCommandEvent>| {
        if jobs.send(Job::WatchRemote(decode(event))).is_ok() {
            MPRemoteCommandHandlerStatus::Success
        } else {
            MPRemoteCommandHandlerStatus::CommandFailed
        }
    });
    // One set of handlers for the process lifetime. Keep their tokens alive.
    unsafe {
        target.setEnabled(true);
        std::mem::forget(target.addTargetWithHandler(&block));
    }
}

pub(crate) fn listen(jobs: UnboundedSender<Job>) {
    static INSTALLED: Once = Once::new();
    DispatchQueue::main().exec_async(move || {
        INSTALLED.call_once(|| unsafe {
            let center = MPRemoteCommandCenter::sharedCommandCenter();
            for (target, command) in [
                (center.playCommand(), Command::Play),
                (center.pauseCommand(), Command::Pause),
                (center.togglePlayPauseCommand(), Command::Toggle),
                (center.previousTrackCommand(), Command::Previous),
                (center.nextTrackCommand(), Command::Next),
            ] {
                bind(&target, &jobs, move |_| command);
            }
            // Each command delivers its documented event subclass.
            bind(&center.changePlaybackPositionCommand(), &jobs, |event| {
                Command::Seek(
                    event
                        .cast::<MPChangePlaybackPositionCommandEvent>()
                        .as_ref()
                        .positionTime(),
                )
            });
            bind(&center.likeCommand(), &jobs, |event| {
                let negative = event.cast::<MPFeedbackCommandEvent>().as_ref().isNegative();
                Command::Like(
                    !negative
                        && !MPRemoteCommandCenter::sharedCommandCenter()
                            .likeCommand()
                            .isActive(),
                )
            });
            center.likeCommand().setEnabled(false);
        });
    });
}

fn artwork(bytes: &[u8]) -> Option<Retained<MPMediaItemArtwork>> {
    // UIImage is provided by the SwiftUI watch host.
    unsafe {
        let class = AnyClass::get(c"UIImage")?;
        let image: Option<Retained<AnyObject>> =
            msg_send![class, imageWithData: &*NSData::with_bytes(bytes)];
        let image = image?;
        let size: CGSize = msg_send![&*image, size];
        let handler = RcBlock::new(move |_: CGSize| NonNull::from(&*image));
        use objc2::AnyThread;
        msg_send![MPMediaItemArtwork::alloc(), initWithBoundsSize: size, requestHandler: &*handler]
    }
}

pub(crate) fn update(now: Option<NowPlaying>) {
    DispatchQueue::main().exec_async(move || unsafe {
        let center = MPNowPlayingInfoCenter::defaultCenter();
        let like = MPRemoteCommandCenter::sharedCommandCenter().likeCommand();
        let liked = now.as_ref().and_then(|n| n.liked);
        like.setActive(liked.unwrap_or(false));
        like.setEnabled(liked.is_some());
        let Some(now) = now else {
            center.setNowPlayingInfo(None);
            return;
        };
        let info = NSMutableDictionary::<NSString, AnyObject>::new();
        let put = |key: &NSString, value: &AnyObject| {
            info.setObject_forKey(value, ProtocolObject::from_ref(key))
        };
        put(MPMediaItemPropertyTitle, &NSString::from_str(&now.title));
        put(MPMediaItemPropertyArtist, &NSString::from_str(&now.artist));
        put(
            MPMediaItemPropertyAlbumTitle,
            &NSString::from_str(&now.album),
        );
        if now.duration > 0.0 {
            put(
                MPMediaItemPropertyPlaybackDuration,
                &NSNumber::new_f64(now.duration),
            );
        }
        put(
            MPNowPlayingInfoPropertyElapsedPlaybackTime,
            &NSNumber::new_f64(now.position.max(0.0)),
        );
        put(
            MPNowPlayingInfoPropertyPlaybackRate,
            &NSNumber::new_f64(if now.playing { 1.0 } else { 0.0 }),
        );
        if let Some(cover) = now.artwork.as_deref().and_then(|bytes| artwork(bytes)) {
            put(MPMediaItemPropertyArtwork, &cover);
        }
        center.setNowPlayingInfo(Some(&info));
    });
}
