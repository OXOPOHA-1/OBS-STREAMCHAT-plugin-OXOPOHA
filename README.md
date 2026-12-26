<div align="center">

<img src="docs/images/banner.svg" alt="Stream Chat: YouTube, Twitch and Kick chat merged into one" width="880">

A plugin for **[OBS Studio](https://obsproject.com)** that merges the live chats of YouTube, Twitch and Kick: one source to put on a scene and one dock for the streamer.

**`EN`** · [`RU`](README.ru.md) · [`UKR`](README.uk.md)

[![release](https://img.shields.io/github/v/release/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA?style=flat-square&label=release&labelColor=16181b&color=4adb8b&include_prereleases)](../../releases/latest)
[![OBS Studio](https://img.shields.io/badge/OBS%20Studio-30%20–%2033-c3cbd2?style=flat-square&labelColor=16181b)](https://obsproject.com)
[![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-c3cbd2?style=flat-square&labelColor=16181b)](#-install)
[![Rust](https://img.shields.io/badge/engine-Rust-f5bb45?style=flat-square&labelColor=16181b)](#-build-from-source)
[![license](https://img.shields.io/badge/license-GPL--3.0-c3cbd2?style=flat-square&labelColor=16181b)](LICENSE)

<img src="docs/images/obs-en.webp" alt="The chat as viewers see it on stream, and the dock the streamer sees in OBS" width="820">

</div>

## ▲ What it does

- **A chat source for the scene.** *Stream Chat* in the Sources list shows the chats of your channels, merged into one, with the platforms' badges and the emotes of 7TV, BetterTTV and FrankerFaceZ. The plugin draws it itself, without a browser: many chats in one scene cost little.
- **84 ready styles**, most with several sets of colours. One press and the chat on stream looks different: cards, frosted glass, bubbles, plain text, a running line, messages that fly, pile up or walk along the bottom.
- **A designer for your own.** Click any part right on the live chat and change it with sliders, or drag it with the mouse. How messages arrive, what they do while they are there and how they leave, down to single letters. Another look for donations, moderators, single people or words. Your own pictures, frames and texts around the chat. Snow, embers, hearts. A tilt, an old screen, glitches.
- **A dock for the streamer.** Every message, including deleted and filtered ones, with the time and the platform. Ready themes, colours of your own, or messages that look the same as on stream. On Twitch, after signing in: write, reply, delete, time out and ban. On any platform: a person's message history, and hiding a message or a person from the stream.
- **No account needed to read.** YouTube is read through its web chat, Twitch through its public chat servers, Kick through the realtime service its website uses. A YouTube broadcast is found by itself about 20 seconds after it starts: all it takes is the @handle of the channel or a link to it.
- **Spotlight.** A message picked in the dock is shown on stream on its own, larger than the rest, for as long as you set. Messages from moderators, VIPs or named people can be picked automatically.
- **Combos.** A message that many viewers repeat is counted in one card (×2, ×3, ×4…) instead of filling the chat.
- **Chat over the game.** With one monitor: the same chat in a see-through window that the mouse goes through and that viewers do not see.
- **Filters.** Profanity is replaced by a picture or by asterisks, or the message is hidden. Words can be replaced by emotes or pictures. Repeats and flooding from one person can be hidden, as can `!commands` and bots. Messages that mention you are highlighted in the dock.
- **Throttled networks.** Where YouTube is slowed down, the plugin looks for a working route by itself: a direct connection, a split TLS handshake, or a proxy or VPN that it finds on the computer or that you enter.

<div align="center">

<img src="docs/images/live-en.webp" alt="Six styles in motion: around the webcam, pop-ups, an emote jar, gravity, fly-by, walkers" width="820">

<img src="docs/images/styles-en.webp" alt="Twelve of the ready styles" width="820">

</div>

<details>
<summary>All 84 styles in one picture</summary>
<br>
<div align="center"><img src="docs/images/all-en.webp" alt="All ready styles with their names" width="820"></div>

</details>

## ▲ Install

1. Download **`Stream-Chat-Setup-….exe`** from the [latest release](../../releases/latest) and start it.
2. It finds every OBS on the computer, from Steam too, and puts the plugin into the ones you tick. A portable OBS it cannot find by itself: press **Another folder…** and show it. If OBS is open, the installer waits until you close it. It asks for administrator rights only when OBS is in a protected folder such as *Program Files*.
3. Start OBS. The **Stream Chat** dock opens on the right: enter your channels and press **Add chat to the current scene**. If the dock is closed: menu *Docks → Stream Chat*.

To update, start the newer installer: channels and styles stay.

> [!NOTE]
> The installer is not code-signed, so Windows SmartScreen may say *Windows protected your PC*: press *More info → Run anyway*. To make sure that the file is the one published here, compare its SHA-256 with the line in `SHA256SUMS.txt` of the same release:
>
> ```powershell
> Get-FileHash .\Stream-Chat-Setup-*.exe
> ```

**By hand.** `StreamChat-…-windows-x64.zip` holds the same file for those who would rather copy them, for example into a portable OBS: close OBS and drag the `obs-plugins` folder from the archive into the OBS folder.

**Removing.** Windows *Settings → Apps → Installed apps → Stream Chat for OBS Studio*, or the same installer again: **Remove…**. Channels and styles stay unless you switch that off; they are in `%APPDATA%\obs-studio\plugin_config\stream_chat` (portable OBS: `config\obs-studio\plugin_config\stream_chat` in its folder). Copied by hand: close OBS and delete `stream_chat.dll` from `<OBS folder>\obs-plugins\64bit` (and `stream-chat-overlay.exe`, if an earlier version left it there).

<details>
<summary>Without a window: for scripts and package managers</summary>

```
Stream-Chat-Setup-….exe --silent [--obs-dir <folder>]...
Stream-Chat-Setup-….exe --silent --uninstall [--delete-settings]
```

Exit codes: 0 done, 1 failed, 2 OBS is running, 3 no suitable OBS found, 4 administrator rights were not given. The log is `Stream-Chat-Setup.log` in the folder for temporary files (`%TEMP%`).

</details>

## ▲ Use

### The chat on a scene

1. In the dock open the settings (the gear) → **Chat on stream** → **Scene** and press **Add the chat to the scene**, or add *Stream Chat* with **+** in the Sources list.
2. Drag the frame of the chat in OBS: narrower, wider, taller. The text keeps its size; it has a slider of its own.
3. Pick a style in **Chat on stream → Styles**. With several chats, choose above which of them you are changing; every one can have its own style, text size and share of the chat (everything, the chat only, the cards only).

Most styles suit a tall narrow chat. Some are made for another shape: *Around the camera* wants a frame about the size of your webcam, *Visual novel* a wide low strip at the bottom. When the shape does not suit the style, the settings say so, and **Resize in OBS** puts the chat right; it can be taken back.

### A style of your own

*Chat on stream → Change* shows the chat as viewers see it. Click a name, a message, the picture of a viewer: what can be changed about it appears below. Drag things where you want them. **Undo** takes back every step, and the ready style you began with stays as it was: yours is saved separately, under *Styles → Mine*.

The chat in the preview writes by itself, from calm to a crowd, so you see at once how a style copes with a fast chat. While you are changing a part, it stands still. Viewers without a picture, or all of them, can get pictures you add yourself.

<div align="center"><img src="docs/images/editor-en.webp" alt="Three pages of the settings: the ready styles, the box of a message, the ways messages appear" width="820"></div>

A style is saved to a small file and loaded from one, so it can be given to somebody else.

### The dock

*Docks → Stream Chat*. Right-click a message for its menu: reply, delete, time out, ban, the person's history, spotlight, hide from the stream. The buttons that appear when you point at a message are chosen in *Settings → Your chat panel*.

Its look is set there too: eight themes or your own colours for the background, the text and the accent, the font, its size, the name next to the text or above it. **Like on stream** shows them in the style of your chat on stream. If letters could not be read on the background you chose, they get a little lighter or darker, and the page says so.

With channels of one platform the messages have no platform icon, in the dock and on stream. It appears when a second platform is connected and can be set to always or never.

<div align="center"><img src="docs/images/panel-en.webp" alt="The same dock in the blue and beige themes and in the style of the chat on stream" width="820"></div>

### Writing and moderating on Twitch

*Settings → Channels and sign-in → Sign in*. The plugin shows a code; enter it on the Twitch page that opens. No key and no password is typed into the plugin. YouTube and Kick are read-only for now.

Type `/` in the message field for a list of commands: `/ban`, `/timeout`, `/raid`, `/announce` and others. The smiley next to the field opens the emotes of the channel and emoji.

<div align="center"><img src="docs/images/write-en.webp" alt="The dock with the list of commands, with the emoji panel and with the menu of a message" width="820"></div>

### 7TV emotes on YouTube and Kick: replacements and mod commands

On Twitch, 7TV emotes have everything they need: a set for the channel and an extension for the viewers. YouTube has none of it. The plugin brings the same to the chat on stream, that is, to the source on the scene and to the dock; it was made for YouTube first.

- **The 7TV set.** Names of the emotes of your 7TV set turn into pictures in YouTube messages too (*Settings → App*).
- **Replacements.** Any word or phrase is replaced with a 7TV emote or a picture of yours: viewers type `KEKWait`, the stream shows the emote instead of the word (*Settings → Replacements*). Works on all three platforms.
- **Mod commands.** Replacements are added and removed right from the chat, without opening the settings:

```text
!replace KEKWait https://7tv.app/emotes/…         word → the 7TV emote from the link, in any letter case
!replace exact KEKWait https://7tv.app/emotes/…   only exactly as written
!replace hello KEKW                               an emote by name: from the channel's emotes or 7TV
!remove KEKWait                                  remove the replacement
```

The commands are understood in three languages at once: `!replace`, `!замена`, `!заміна` and `!remove`, `!убрать`, `!прибрати`, so a moderator writes in their own. They are accepted from moderators and the streamer, or from the streamer only, and only in the streamer's own channels: the first one in the list of each platform. Moderators of a guest's channel further down change nothing. Who may use the commands is set in *Settings → Mod commands*; a command can also be renamed there, and then it answers to the new name only.

All of this changes only how the chat looks on stream. In the chat on the YouTube, Twitch or Kick site the message stays text; the emote is seen by those who watch the stream.

### Chat over the game (for one monitor)

The same chat in a see-through window over the game: you see it, and it is not in the way, because the mouse goes through it.

1. *Settings → Chat over the game (overlay) → Show over the game*.
2. Drag the window by any part, pull its edges, change the text size with the mouse wheel. Then **Done** (or Enter). The place is remembered.
3. **Take off the screen** closes the window. It also closes by itself with OBS.

The window is shown over games in windowed and borderless modes; over "exclusive full screen" Windows shows nothing. Viewers do not see it, even when the whole screen is captured; that can be switched. You cannot write or moderate from this window; the dock is for that.

### Hotkeys

*OBS Settings → Hotkeys*: clear the chat, remove the spotlight, spotlight the next message, send test messages.

## ▲ The settings

They open with the gear in the dock. Everything is saved as you change it.

<div align="center"><img src="docs/images/settings-en.webp" alt="The list of settings, the channels and the page of the chat panel" width="820"></div>

| Page | What is in it |
|---|---|
| **Channels and sign-in** | Your channels on YouTube, Twitch and Kick: a name, an `@handle` or a link (for YouTube not the channel title). Each one shows whether its chat is connected. Signing in to Twitch. |
| **Chat on stream** | *Styles*, *Change* for the style in use, and *Scene*: your chats in OBS with their style, size and share; what gets into the chat (platforms, donations, subscriptions, raids, commands); the spotlight. |
| **Filters** | *Hidden people*, *Profanity*, *Replacements* of words with pictures, *Spam*, *Mod commands* and *Mentions* of you. |
| **Your chat panel** | How the dock looks to you: theme and colours, the same style as on stream, font, name next to the text or above it, time, which buttons appear on a message, the ×N combos and the spotlight above the chat. |
| **Chat over the game (overlay)** | The window for one monitor. |
| **App** | The language, a proxy for networks where YouTube is throttled, the 7TV set, a copy of all settings and the way back from it, the logs and a report for describing a problem. It also says when a new version is out: once a day it asks GitHub for the number, and that can be switched off. |

## ▲ If something is wrong

| You see | Try |
|---|---|
| YouTube: "no connection" | The plugin looks for a working route by itself; give it a minute. If your network needs a proxy or a VPN, enter it in *Settings → App*. |
| No dock | OBS menu *Docks → Stream Chat*. |
| Kick chat is a few seconds late | Kick changed its chat service; until the plugin reconnects it reads the message list instead. It recovers by itself. |
| The chat on the scene is empty | Check that the channels are entered and connected (*Settings → Channels and sign-in*), then send test messages from the dock's "⋯" menu. |
| The dock stays white | Change its size a little. If that does not help, restart OBS and make a report. |
| The OBS window no longer fits its contents after a dock was dragged | Restart OBS. |
| Something else | *Settings → App → Make a report*, and attach the file to an [issue](../../issues). |

## ▲ How it works

```text
YouTube ─┐
Twitch  ─┼─▸ engine (Rust, inside OBS) ─┬─▸ chat source   ─▸ your scene
Kick    ─┘                              ├─▸ over the game ─▸ your screen
                                        └─▸ dock          ─▸ you
```

- **The engine** runs inside the OBS process: one connector per platform, the emote and picture cache, the filters and the settings.
- **Drawing.** The plugin lays out and draws the chat itself, text, animated emotes and effects included, with the graphics of OBS. Every chat is prepared on a thread of its own, so OBS never waits for it. Only a style with CSS of its own, from an earlier version, is still shown by OBS's embedded browser.
- **The dock and the settings** are pages in OBS's embedded browser. The engine serves them on `127.0.0.1` (port 4790, or the next free one), which only this computer can open.
- **The platforms.** None of the three chats is read through an API meant for this purpose, so a change on a platform can break reading until the plugin is updated. Writing and moderating on Twitch use Twitch's official API.
- **What leaves the computer.** Requests to YouTube, Twitch and Kick; to 7TV, BetterTTV and FrankerFaceZ for emotes; to Google's static servers for emoji pictures; to api.ivr.fi for Twitch profile pictures, only while "Viewers' pictures" is on; to GitHub once a day for the number of the newest version, which can be switched off. No telemetry and no server of ours.
- **Secrets.** The Twitch sign-in is stored encrypted with Windows DPAPI for the current Windows user.

| Folder | Contents |
|---|---|
| `crates/core` | Message model, the hub that feeds everybody who shows the chat, translations |
| `crates/twitch`, `youtube`, `kick` | One connector per platform |
| `crates/net` | HTTPS and WebSocket client, proxies, the route around throttling |
| `crates/emotes`, `pics`, `rules`, `accounts` | Emotes, picture cache, filters and anti-spam, sign-in and moderation |
| `crates/stage`, `text`, `draw`, `show` | The chat on screen: designs and ready styles, text, a renderer without a graphics card, a running chat |
| `crates/server` | The engine: settings, local web server, assembly |
| `crates/plugin` | The OBS module: source, dock, hotkeys |
| `crates/overlay` | The window over the game |
| `crates/setup` | The installer |
| `web/` | The dock and the settings |

## ▲ Build from source

Requirements: Windows, [Rust](https://rustup.rs) 1.96 or newer with the MSVC toolchain, Visual Studio Build Tools (C++). OBS does not need to be installed to build: the plugin links against it at load time.

```powershell
cargo test --workspace                       # all tests
cargo build -p streamchat-obs --release      # the plugin -> target\release\stream_chat.dll
cargo run -p streamchat-standalone --release # the same engine without OBS
powershell -File tools\package.ps1           # installer and zip -> dist\
```

## ▲ Status

Developed and tested with **OBS Studio 33.0.3 on Windows 11**. It declares compatibility with OBS 30 and newer, but versions before 33 have not been tried yet; reports are welcome.

- More than 1,200 automated tests, plus runs in a real OBS: adding, restyling, resizing and deleting chat sources, many chats at once, a fast chat, closing.
- Drawing was tried on an Intel graphics card; NVIDIA and AMD not yet.
- Twitch moderation (delete, time out, ban) is written against Twitch's API but has not yet been exercised on a channel with real viewers.
- The interface is in English, Russian and Ukrainian and follows the language of OBS.
- The window over the game was checked on Windows 11 over ordinary windows; with games in their various modes, not yet.

Not supported: macOS and Linux; writing and moderating on YouTube and Kick (see [the roadmap](docs/ROADMAP.md)).

## ▲ License

[GNU GPL v3](LICENSE). Use the plugin however you like. You may change the code and reuse it as long as your version stays open under the same licence and credits the author, **OXOPOHA** (see [NOTICE](NOTICE)). Third-party parts are listed in [THIRD-PARTY.md](THIRD-PARTY.md).

OBS Studio is a project of the OBS Project. This plugin is not affiliated with or endorsed by it, nor by YouTube, Twitch or Kick.
