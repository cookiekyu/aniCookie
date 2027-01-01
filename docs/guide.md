# Guide to AniCookie

How each part works. For what the app is and how to get it, see the [README](../README.md).

- [Anime](#anime)
  - [Following shows](#following-shows)
- [Streaming](#streaming)
- [Watching](#watching)
  - [The player](#the-player)
  - [History](#history)
  - [Names and posters](#names-and-posters)
- [Syncing with your AniList account](#syncing-with-your-anilist-account)
- [Your profile](#your-profile)
- [Discord status](#discord-status)
- [Settings](#settings)
  - [Storage](#storage)
  - [Themes](#themes)
  - [Resolution](#resolution)
- [The window](#the-window)
- [Updates](#updates)
- [Good to know](#good-to-know)

## Anime

The app opens on the Anime page. It lists the anime that is on now, from
[AniList](https://anilist.co), with the time until the next episode. Use the search
box to find any other show there. Click a cover to find the
show on Nyaa. It searches for the English title from AniList, and for the Japanese one if
that finds nothing. Only English-translated releases are searched, unless you untick
**Only English subtitles** under **Settings** or pick another category. That opens the Search page, where **Open on nyaa.si** shows the same
results in your browser.

### Following shows

Press **Follow** under a show. Choose a release group and quality, and whether new
episodes only show up as new or download by themselves. The window shows the newest
release that fits, so you can see that the choices work. If nothing fits, use the name
or season that the releases use.

The app looks on Nyaa when it starts and every half hour while it is open, also when
minimised. It looks at English-translated releases. **Following** on the Anime page
lists your shows with what is new, and the taskbar button lights up when something is
found. Episodes that came out while the app was closed are found the next time it runs.
Episodes that were out before you followed the show are left alone.

**Find on Nyaa** for a show you follow opens the Search page with its group and quality
filled in. Clear them there to see everything, or use them for any other search.

## Streaming

**Stream** on a search result plays a video in the app while it
arrives. It needs [mpv](https://mpv.io). The files go to a temporary folder and are deleted
when you close the player after watching at least 90%. If you stop earlier, they
stay so you can resume from the Watch page, or press Delete there.

The show itself stays on the Watch page when you finish an episode, with all the episodes you
streamed of it together. **Delete** takes the show off the page.

Once you have watched them all, **Play episode 2** streams the next one right away. The player
offers it too, when an episode is 90% over. It takes the release of the same group if it can, or else the
best English-translated one from another group, always in the quality you just watched. If no release
with at least 5 seeders clearly is that episode, the Search page opens for you to choose.
**Find episode 2** goes there directly.

If the torrent holds several episodes, its page lists them all. Each one downloads
when you play it and is deleted by itself once watched.

It is still a torrent: you upload to others while watching, it needs disk space
for the video, and it only plays smoothly if enough seeders are online.

## Watching

Finished videos appear on the Watch page and stay there after the download is
removed, for as long as the file exists. With [mpv](https://mpv.io) installed,
the app remembers your position, marks episodes as watched and goes on to the
next one. Without it, videos open in the Windows default player and you mark
them yourself.

### The player

Downloads and streams play inside the app, with mpv behind the controls. Move the mouse to
see them; they hide after 2 seconds, or at once with **Hide**. **Subtitles** and **Audio**
list what the video has. **Previous** and **Next** are there for downloads with several episodes.

| | |
| --- | --- |
| Space, or a click | Pause or go on |
| Left, Right | 5 seconds back or forward |
| Mouse wheel, Up, Down | Volume |
| J, A | Next subtitles, next audio |
| F, or a double click | Fullscreen. Esc leaves it |
| H | Hide or show the controls |
| S | Skip the opening or ending |
| N | Play the next episode of a stream, once it is offered |

**Skip opening** and **Skip ending** appear, see-through, for the first 10 seconds of the song.
After that they show with the controls. The times come from the video's chapters. If it has none
for the songs, the app asks [AniSkip](https://aniskip.com), where viewers collect them; this sends
the show's MyAnimeList number, the episode number and the length of the video. You can turn that
off under **Settings**, Watching. Without times from either, there is no button.

The volume, audio and subtitles you choose stay for the next video, of any show, also after you
close the app. The app looks for the same language in it, and tells full subtitles from those with only
signs and songs. If a video does not have your language, it plays as it would otherwise, and your
choice stays for the one after it. This does not work in a separate mpv window.

To use a separate mpv window instead, tick that under **Settings**, Watching. The app also
does this by itself on a PC without DirectX 12.

### History

**History** on the Watch page lists what you finished and when, newest first. It
keeps streamed episodes after their files are deleted. Play an episode again if
its file is still there, or look the show up on Nyaa. Unticking **Watched** soon
after ticking it takes the episode off the list again. What you had watched before
this list existed is under Earlier, as far as the files are still in the library.

### Names and posters

The Watch page takes proper names, posters, banners and descriptions from
[AniList](https://anilist.co) and groups episodes by show. Click a cover to open
its page. It sends only the show name it reads from the file
or torrent name. Answers are stored, so each show is looked up once. If a match
is wrong, press **Wrong show?** and pick the right one. Files on disk keep their
names, because renaming them would break seeding. Turn it off under Settings.

## Syncing with your AniList account

Sign in once under **Settings**, and finishing an episode updates your AniList list.
The last episode, or a film, sets the show to Completed.

1. Press **Create one on AniList** and register an app there. Any name will do; the
   redirect URL must be `https://anilist.co/api/v2/oauth/pin`. Type the ID it gets into the app.
2. Press **Open AniList**, allow it, and copy the code it shows.
3. Paste the code and press **Sign in**.

- An episode counts as finished at 90% in mpv, or when you tick **Watched**.
- Your list only moves forward: unticking an episode, or watching a completed show
  again, changes nothing. A show set to Rewatching on AniList is followed.
- Only what you finish after signing in is sent. Without a connection it waits and is sent later.
- If the show or season is not certain, nothing is sent until you choose it under Settings.
- AniList has no limited permissions, so the code gives full access to your account. It is
  stored encrypted by Windows for your user and sent only to AniList. Remove the access
  under Apps in your AniList settings.

## Your profile

Once you are signed in, **Profile** shows your AniList profile: your numbers, your list, the
last 6 months of activity, your favourites and what you are watching. **Find next on Nyaa**
under a show searches for the episode after the last one on your list. The page only reads
from AniList. It asks again after 15 minutes, when an episode you finish updates your list, or when you
press **Refresh**.

## Discord status

Tick **Show what I'm watching on my profile** under **Settings**, and your Discord profile
shows the show, the episode, the time and the cover while a video plays. It is off until you do.

- It needs mpv, and the Discord program running on the same PC. There is nothing to sign in to.
- It never shows the name of the file or torrent. If AniList has no match, the show name is the
  one read from the file name, and there is no cover.
- The name on the profile is that of the Discord application whose ID is `APP_ID` in `src/discord.rs`.

## Settings

**Settings** is divided into categories, listed on the left. To find a setting, type in
**Search settings** above them, or press Ctrl+F; it shows what fits from every category, also by
words such as "speed" or "router". **Save** stays in view and saves the changes in all categories.

### Storage

**Storage** under **Settings** shows how full the drive is and how much of that is videos from
this app, divided into unfinished streams, watched downloads and downloads to watch. Downloads
that are not complete count as everything else. Point at a bar to see each share.

- **Clear unfinished streams** deletes every stream that is not playing. You lose your place in them.
- **Delete watched downloads** permanently deletes the videos you have watched, which also stops
  seeding them. The rest of their torrents stays, unless only things such as subtitles are left.
  They still count as watched.
- **Delete streams I have not played for** some days does it by itself. It is off until you tick
  it and press **Save**. For streams you already had, the days count from the first start
  of the new version.

Both buttons list what goes and ask first. The app also asks before a download or stream that does
not fit on the drive. It cannot tell for magnet links, because their size is not known beforehand.

### Themes

Pick one under **Settings**; it applies at once. **AniList** is the default and follows
Windows between dark and light. The others are Tachibana Hinano (dark and light, after her
VSPO! member colour), Catppuccin Mocha and Latte, Dracula, Tokyo Night, Nord, Gruvbox,
Rosé Pine, One Dark and Monokai. To add one, add its colours to `src/palettes.rs`.

### Resolution

Pick a 16:9 window size under **Settings**, from 1280 × 720 to 3840 × 2160. It applies at
once, and the app opens at that size from then on. Sizes your monitor has no room for are
greyed out. You can still drag the edges; the app goes back to your choice next time.

## The window

There is no title bar. Drag the window by the top bar, double-click it to fill the
screen or go back, and pull any edge or corner to resize it.

## Updates

From version 0.2.0 on, the app looks for a new version here on GitHub when it opens, and twice a
day while it stays open. **Update and restart** downloads it, checks it against GitHub's
checksum and puts it in place of the old one. Your settings, downloads and watch list stay. Turn
the looking off, or do it by hand, under **Settings**. Keep `anicookie.exe` in a folder you can
write to, so not in `C:\Program Files`.

## Good to know

- Season, Episode and **Complete season** on the Search page go by how releases are
  named, so an oddly named one can be missed. A name without a season counts as season 1.
- Search shows the 75 newest matches. Nyaa's feed has no paging or sorting, so
  column sorting applies to those 75.
- Downloads and seeding stop when the window closes, and continue the next time it opens.
- Seeding stops at ratio 1.00 by default. Change it under Settings.
- Settings and progress are kept in `%LOCALAPPDATA%\anicookie\data`. Set
  `ANICOOKIE_DIR` to use another folder. Data from when the app was called Nyaa
  Downloader is moved there the first time it starts.
