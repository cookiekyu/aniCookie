<img src="assets/icon.svg" width="96" alt="">

# AniCookie

A Windows desktop app to find anime on nyaa.si, download or stream it, and watch it in the
same window. Downloads use a built-in [libtorrent](https://libtorrent.org), so no separate
torrent client is needed. Written in Rust, with an [egui](https://github.com/emilk/egui) window.

Only download what you have the right to. Other peers can see your IP address,
as with any torrent client.

## What it does

**Find anime.** See what is on now, follow a show for new episodes, and search by season,
episode, release group and quality.

![Following a show that is airing, then searching for one and finding its releases on Nyaa](docs/previews/find.gif)

**Keep a library.** Shows get their covers and proper names, and the app remembers where you
stopped and what you have watched. Pick one of 12 themes.

![The library, the page of a show with its episodes, and changing the theme](docs/previews/watch.gif)

**Watch in the app.** Downloads and streams play in the window. Choose subtitles and audio,
change the volume with the mouse wheel, and skip openings and endings.

![A video playing in the app: choosing subtitles and audio, changing the volume, jumping ahead and going to the next episode](docs/previews/player.gif)

**Go on with one press.** When a streamed episode is almost over, the player offers the next one,
finds it on Nyaa and plays it.

![The button for the next episode appears near the end of the first one, and a click plays the second](docs/previews/next.gif)

**Keep space free.** See what your videos take up, and delete the streams and downloads you
are done with.

![Storage under Settings: how full the drive is, what the videos take, and the question before deleting the watched ones](docs/previews/storage.gif)

**Find any setting.** Settings are in categories, with a search across all of them.

![Settings: opening categories from the list, then searching for speed and for subtitles](docs/previews/settings.gif)

It can also update your [AniList list](docs/guide.md#syncing-with-your-anilist-account) when you
finish an episode, show what you are watching [on Discord](docs/guide.md#discord-status), keep a
[history](docs/guide.md#history), and [update itself](docs/guide.md#updates).

## Get it

Nothing needs to be built. Download `anicookie.exe` from the
[Releases page](https://github.com/cookiekyu/aniCookie/releases) and double-click it.
There is no installer.

| | |
| --- | --- |
| Windows | 10 or 11, 64-bit |
| [Microsoft Visual C++ Redistributable (x64)](https://aka.ms/vs/17/release/vc_redist.x64.exe) | **Required.** Many computers already have it. Install it if Windows says that `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll` or `MSVCP140.dll` was not found. |
| [mpv](https://mpv.io/installation/) | For **Stream** and for watching in the app, where it remembers your position, marks episodes as watched and goes on to the next one. Searching and downloading work without it. |
| Internet connection | For Nyaa, AniList and the downloads themselves |

The app finds mpv if `mpv.exe` is in `C:\Program Files\mpv`, on your `PATH`, or installed
with [Scoop](https://scoop.sh). Start the app again after installing it.

- Windows may say "Windows protected your PC", because the program is not signed. If you got
  it from the Releases page above, press **More info**, then **Run anyway**.
- If Windows Firewall asks, allowing access lets other peers connect to you, which can make
  downloads faster.

## More

- [Guide](docs/guide.md): how each part works, with the player's keys
- [Building](docs/development.md): build it yourself, run the tests, make a release
