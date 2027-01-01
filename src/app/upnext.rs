//! Going on with the next episode of a streamed show by one press.

use super::*;
use crate::next::Wish;

#[derive(Clone)]
pub(super) enum Next {
    /// Already listed.
    Here(Video),
    /// Still to be found on Nyaa. `seen` is the one before it.
    Find { show: Show, episode: u32, seen: Video },
}

/// The episode that is being looked for.
pub(super) struct Coming {
    request: u64,
    show: Show,
    episode: u32,
}

impl App {
    pub(super) fn looking_for(&self, show: &Show) -> bool {
        self.coming.as_ref().is_some_and(|c| c.show.id == show.id)
    }

    /// What follows a streamed video, with its number.
    pub(super) fn after_video(&self, path: &Path) -> Option<(u32, Next)> {
        let (shelf, _) = self.stream_shelves().into_iter().find(|(s, _)| s.videos.iter().any(|(v, _)| v.path == path))?;
        let (seen, number) = shelf.videos.iter().find(|(v, _)| v.path == path)?;
        let episode = (*number)? + 1;
        if let Some((v, _)) = shelf.videos.iter().find(|(_, n)| *n == Some(episode)) {
            return Some((episode, Next::Here(v.clone())));
        }
        let show = shelf.can_have(episode)?.clone();
        Some((episode, Next::Find { show, episode, seen: seen.clone() }))
    }

    pub(super) fn play_next(&mut self, ctx: &egui::Context, next: Next) {
        let (show, episode, seen) = match next {
            Next::Here(video) => return self.stream_video(ctx, video),
            Next::Find { show, episode, seen } => (show, episode, seen),
        };
        if self.mpv.is_none() {
            return self.error("Streaming needs the mpv player. Install it from mpv.io, then restart this app.");
        }
        self.next_request += 1;
        let request = self.next_request;
        self.info(format!("Looking for episode {episode} of {} on Nyaa", show.title()));
        let wish = Wish::new(&show, episode, &seen);
        self.coming = Some(Coming { request, show, episode });
        let client = self.client.clone();
        self.spawn(ctx, move || Some(Event::NextFound { request, result: wish.search(&client) }));
    }

    pub(super) fn next_found(&mut self, ctx: &egui::Context, request: u64, result: Result<Option<Release>>) {
        // You may have started something else meanwhile.
        let Some(Coming { show, episode, .. }) = self.coming.take_if(|c| c.request == request) else { return };
        match result {
            Ok(Some(release)) => {
                self.fetch_stream(ctx, release);
                self.coming = Some(Coming { request, show, episode }); // until its torrent is here
            }
            Ok(None) => {
                self.find_episode(ctx, &show, Some(episode));
                self.info(format!("No release of episode {episode} was a sure match. Choose one here."));
            }
            Err(e) => self.error(format!("Could not look for episode {episode}: {e:#}")),
        }
    }

    /// As if it was asked for as request 1.
    #[cfg(test)]
    pub(super) fn expect_next(&mut self, episode: u32) {
        let show = self.stream_shelves().remove(0).0.show.unwrap();
        self.coming = Some(Coming { request: 1, show, episode });
    }
}
