# Building AniCookie

## Build it

Needs Rust, git and Visual Studio 2022 with "Desktop development with C++".

```powershell
.\setup.ps1              # once: builds libtorrent inside this folder, 15 to 20 minutes
cargo run --release
```

The finished program is `target\release\anicookie.exe`.

## Making a release

```powershell
.\release.ps1
```

Raise `version` in `Cargo.toml` first, and give the release the same number as its tag, such as
`v0.2.0`. That is how the app knows there is an update.

The script puts two files in `target\publish`. Attach both to the release on GitHub, without renaming them:

- `anicookie.exe`, built without your Windows user name in it
- `THIRD-PARTY-NOTICES.txt`, the licenses of libtorrent and the other libraries in the
  program, which have to go with it

## Tests

```powershell
cargo test                  # includes a real transfer between two local peers
cargo test -- --ignored     # uses nyaa.si, AniList, mpv and ffmpeg; saves pictures to target\screenshots
cargo test preview -- --ignored   # records the GIFs of the README, into target\preview
python docs\previews\player.py     # records the one of the player, from the release build
python docs\previews\player.py next     # records the one of the next episode
```

## Layout

| Path | Purpose |
| --- | --- |
| `assets` | The icon. `icon-small.svg` is for 24 pixels and less in `icon.ico` |
| `src/app.rs` | The window |
| `src/next.rs` | Picks the release of the next episode to stream |
| `src/nyaa.rs` | Search and torrent files from nyaa.si |
| `src/engine.rs` | Runs libtorrent on its own thread |
| `src/library.rs` | Downloaded videos, positions and watched marks |
| `src/history.rs` | What you finished watching, and when |
| `src/player.rs` | Runs mpv, steers it and follows its progress |
| `src/taste.rs` | The volume, audio and subtitles you chose, for the next video |
| `src/skip.rs` | Where openings and endings are, from chapters or AniSkip |
| `src/screen.rs` | The window inside the app's window that mpv plays in |
| `src/stream.rs` | Local video server that feeds mpv during a download |
| `src/titles.rs` | Reads show, season and episode from file names |
| `src/wanted.rs` | Finds a season, an episode or a complete season |
| `src/theme.rs` | Fonts, buttons, animations and cover cards |
| `src/palettes.rs` | The colours of each theme |
| `src/app/anime.rs` | The Anime page |
| `src/app/window.rs` | Moving, resizing and closing the window, which has no title bar |
| `src/app/watch.rs` | The Watch page and the page of each show |
| `src/app/upnext.rs` | Going on with the next episode of a stream |
| `src/app/cinema.rs` | The player's controls |
| `src/app/options.rs` | The Settings page: its categories and search |
| `src/app/profile.rs` | The Profile page |
| `src/app/past.rs` | The history on the Watch page |
| `src/app/presence.rs` | What the Discord status says |
| `src/app/updates.rs` | Offers new versions of the app |
| `src/app/sync.rs` | Sends finished episodes to your AniList list |
| `src/app/preview.rs` | Records the GIFs of the README, except those of the player and the next episode |
| `docs/previews/player.py` | Records the GIFs of the player and the next episode |
| `src/account.rs` | The AniList sign-in, and what an episode changes on a list |
| `src/anilist.rs` | Names, posters and lists of shows from AniList |
| `src/profile.rs` | Your profile and what you are watching, from AniList |
| `src/discord.rs` | Sends the status to the Discord program |
| `src/update.rs` | Finds, checks and installs new versions |
| `src/moving.rs` | Takes over the data from the old name |
| `src/app/storage.rs` | The Storage settings, and the question when a drive is full |
| `src/storage.rs` | Measures files and free space |
| `src/settings.rs` | Settings file |
| `native/` | C++ layer between Rust and libtorrent |
| `setup.ps1`, `vcpkg.json`, `triplets/` | How libtorrent is built |
| `release.ps1` | Makes the files for a release |

