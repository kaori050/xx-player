//! Windows System Media Transport Controls for the console player.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use image::{ExtendedColorType, ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use windows::Foundation::TypedEventHandler;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{
    BSOS_DEFAULT, CreateRandomAccessStreamOverStream, ISystemMediaTransportControlsInterop, RO_INIT_MULTITHREADED,
    RoInitialize, RoUninitialize,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, Result, factory, w};

use crate::app::App;
use crate::audio::{Command, PlayState};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // Runs on the UI thread after releasing the session and its window.
        unsafe { RoUninitialize() };
    }
}

struct MediaWindow(HWND);

impl Drop for MediaWindow {
    fn drop(&mut self) {
        // The window was created on this thread.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

pub(super) struct MediaControls {
    controls: SystemMediaTransportControls,
    token: i64,
    buttons: Receiver<Button>,
    state: PlayState,
    track: Option<PathBuf>,
    cover_generation: Option<u64>,
    has_tags: bool,
    window: MediaWindow,
    _apartment: Apartment,
}

impl MediaControls {
    pub(super) fn new() -> Result<Self> {
        // RoInitialize and RoUninitialize are paired on the calling thread.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        let apartment = Apartment;
        // Windows Terminal owns the console host window. SMTC needs a top-level window owned by this process.
        let window = MediaWindow(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("XX Player"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }?);
        let interop = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let controls = unsafe { interop.GetForWindow::<SystemMediaTransportControls>(window.0) }?;
        controls.SetIsEnabled(false)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        let (send, buttons) = mpsc::sync_channel(32);
        let handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                let button = args.Button()?;
                if matches!(button, Button::Play | Button::Pause | Button::Next | Button::Previous) {
                    let _ = send.try_send(button);
                }
            }
            Ok(())
        });
        let token = controls.ButtonPressed(&handler)?;
        Ok(Self {
            controls,
            token,
            buttons,
            state: PlayState::Stopped,
            track: None,
            cover_generation: None,
            has_tags: false,
            window,
            _apartment: apartment,
        })
    }

    fn update(&mut self, app: &App) -> Result<()> {
        let state = app.status.state;
        let path = app.status.path.as_ref().filter(|_| state != PlayState::Stopped);
        let tags = path.and_then(|path| app.track(path));
        let cover = app.cover.as_ref().filter(|cover| {
            cover.image.is_some() && path.is_some_and(|path| cover.track == crate::library::cue::source(path))
        });
        let generation = cover.map(|cover| cover.generation);
        if self.track.as_ref() != path || self.cover_generation != generation || self.has_tags != tags.is_some() {
            let display = self.controls.DisplayUpdater()?;
            display.ClearAll()?;
            if let Some(path) = path {
                let fallback = path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy();
                let title = tags.map(|t| t.title.as_str()).filter(|title| !title.is_empty());
                display.SetType(MediaPlaybackType::Music)?;
                let music = display.MusicProperties()?;
                music.SetTitle(&HSTRING::from(title.unwrap_or(&fallback)))?;
                if let Some(tags) = tags {
                    music.SetArtist(&HSTRING::from(&tags.artist))?;
                    music.SetAlbumTitle(&HSTRING::from(&tags.album))?;
                }
                if let Some(image) = cover.and_then(|cover| cover.image.as_deref())
                    && let Some(thumbnail) = thumbnail(image)
                {
                    let _ = display.SetThumbnail(&thumbnail);
                }
            }
            display.Update()?;
            self.track = path.cloned();
            self.cover_generation = generation;
            self.has_tags = tags.is_some();
        }
        if state != self.state {
            self.controls.SetPlaybackStatus(match state {
                PlayState::Stopped => MediaPlaybackStatus::Stopped,
                PlayState::Playing => MediaPlaybackStatus::Playing,
                PlayState::Paused => MediaPlaybackStatus::Paused,
            })?;
            if state == PlayState::Stopped || self.state == PlayState::Stopped {
                self.controls.SetIsEnabled(state != PlayState::Stopped)?;
            }
            self.state = state;
        }
        Ok(())
    }

    fn pump_window(&self) {
        let mut msg = MSG::default();
        // Dispatch only messages for our top-level window, on its creating thread.
        unsafe {
            while PeekMessageW(&mut msg, Some(self.window.0), 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for MediaControls {
    fn drop(&mut self) {
        let _ = self.controls.RemoveButtonPressed(self.token);
        let _ = self.controls.SetIsEnabled(false);
    }
}

fn thumbnail(image: &RgbaImage) -> Option<RandomAccessStreamReference> {
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(image.as_raw(), image.width(), image.height(), ExtendedColorType::Rgba8)
        .ok()?;
    // The memory stream owns its copy of the encoded cover.
    let stream = unsafe { SHCreateMemStream(Some(&png)) }?;
    let stream: IRandomAccessStream = unsafe { CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT) }.ok()?;
    RandomAccessStreamReference::CreateFromStream(&stream).ok()
}

pub(super) fn tick(media: &mut Option<MediaControls>, app: &mut App) -> bool {
    let Some(controls) = media else { return false };
    controls.pump_window();
    let mut input = false;
    for button in controls.buttons.try_iter() {
        match button {
            Button::Play if app.status.state == PlayState::Stopped => app.toggle_pause(),
            Button::Play => app.engine.send(Command::Resume),
            Button::Pause => app.engine.send(Command::Pause),
            Button::Next => app.next(),
            Button::Previous => app.prev(),
            _ => continue,
        }
        input = true;
    }
    if let Err(error) = controls.update(app) {
        app.log.push_back(format!("Windows media controls: {error}"));
        *media = None;
    }
    input
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager, GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };

    use super::*;

    fn wait<T>(app: &mut App, media: &mut Option<MediaControls>, mut condition: impl FnMut(&App) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            app.tick();
            tick(media, app);
            assert!(media.is_some(), "{:?}", app.log);
            if let Some(result) = condition(app) {
                return result;
            }
            assert!(start.elapsed() < Duration::from_secs(8), "{:?}", app.status);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore = "requires the Windows desktop media session broker"]
    fn windows_media_session_receives_transport_commands() {
        let dir = tempfile::tempdir().unwrap();
        let title = format!("XX Player SMTC {}", dir.path().file_name().unwrap().to_string_lossy());
        let first = dir.path().join(format!("{title}.wav"));
        let second = dir.path().join("next.wav");
        for path in [&first, &second] {
            crate::testgen::write_wav_sine(path, 48_000, 16, 2, 20.0, 330.0).unwrap();
        }
        RgbaImage::from_pixel(32, 32, image::Rgba([100, 25, 200, 255]))
            .save(dir.path().join("cover.png"))
            .unwrap();
        let mut app = App::new(super::super::tests::paths(dir.path()), false, false).unwrap();
        let mut media = Some(MediaControls::new().unwrap());
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .unwrap()
            .join()
            .unwrap();
        app.queue = vec![first.clone(), second.clone()];
        app.play_index(0);

        let session = wait(&mut app, &mut media, |_| {
            manager.GetSessions().ok()?.into_iter().find(|session| {
                session
                    .TryGetMediaPropertiesAsync()
                    .and_then(|op| op.join())
                    .is_ok_and(|info| info.Title().is_ok_and(|value| value == title.as_str()))
            })
        });
        wait(&mut app, &mut media, |_| {
            let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
            let cover = properties.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
            (cover.Size().ok()? > 0).then_some(())
        });
        assert!(session.TryPauseAsync().unwrap().join().unwrap());
        wait(&mut app, &mut media, |app| {
            (app.status.state == PlayState::Paused).then_some(())
        });
        wait(&mut app, &mut media, |_| {
            let state = session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()?;
            (state == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused).then_some(())
        });
        assert!(session.TryPlayAsync().unwrap().join().unwrap());
        wait(&mut app, &mut media, |app| {
            (app.status.state == PlayState::Playing).then_some(())
        });
        assert!(session.TrySkipNextAsync().unwrap().join().unwrap());
        wait(&mut app, &mut media, |app| {
            (app.status.path.as_ref() == Some(&second)).then_some(())
        });
        assert!(session.TrySkipPreviousAsync().unwrap().join().unwrap());
        wait(&mut app, &mut media, |app| {
            (app.status.path.as_ref() == Some(&first)).then_some(())
        });

        app.engine.send(Command::Stop);
        wait(&mut app, &mut media, |app| {
            (app.status.state == PlayState::Stopped).then_some(())
        });
        assert!(!media.as_ref().unwrap().controls.IsEnabled().unwrap());
    }
}
