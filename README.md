<div align="center">

<img src="docs/images/banner.svg" alt="Stream Chat: YouTube, Twitch and Kick chat merged into one" width="880">

A plugin for **[OBS Studio](https://obsproject.com)** that merges the live chats of YouTube, Twitch and Kick: one source to put on a scene and one dock for the streamer.

**`EN`** · [`RU`](README.ru.md) · [`UKR`](README.uk.md)

[![release](https://img.shields.io/github/v/release/OXOPOHA-1/OBS-STREAMCHAT-plugin-OXOPOHA?style=flat-square&label=release&labelColor=16181b&color=4adb8b&include_prereleases)](../../releases/latest)
[![OBS Studio](https://img.shields.io/badge/OBS%20Studio-30%20–%2033-c3cbd2?style=flat-square&labelColor=16181b)](https://obsproject.com)
[![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011-c3cbd2?style=flat-square&labelColor=16181b)](#-install)
[![Rust](https://img.shields.io/badge/engine-Rust-f5bb45?style=flat-square&labelColor=16181b)](#-build-from-source)
[![license](https://img.shields.io/badge/license-GPL--3.0-c3cbd2?style=flat-square&labelColor=16181b)](LICENSE)

<img src="docs/images/obs-en.png" alt="The chat as viewers see it on stream, and the dock the streamer sees in OBS" width="820">

</div>

## ▲ What it does

- **A chat source for the scene.** *Stream Chat* in the Sources list shows the chats of the channels you entered, merged into one, with the platforms' badges and the emotes of 7TV, BetterTTV and FrankerFaceZ. Dragging its frame changes the chat area; the text keeps its size.
- **A dock for the streamer.** Every message, including deleted and filtered ones, with the time and the platform. On Twitch, after signing in: write, reply, delete, time out and ban. On any platform: a person's message history, and hiding a message or a person from the stream.
- **No account needed to read.** YouTube is read through its web chat, Twitch through its public chat servers, Kick through the realtime service its website uses. A YouTube broadcast is found from the channel name about 20 seconds after it starts.
- **Styles.** Eleven built-in styles and your own. The editor has a live preview and covers layout, background, border, a coloured stripe, text, names and eight entrance animations. A style can be saved to a file and loaded from one. Every chat source has its own style and text size.
- **Spotlight.** A message picked in the dock is shown on stream on its own, larger than the rest, for a set time or until removed. Messages from moderators, VIPs or named people can be spotlighted automatically.
- **Combos.** A message that many viewers repeat is counted in one card (×2, ×3, ×4…) instead of filling the chat.
- **Room for the cards.** The spotlight and the combo can push the chat aside, lie over it, keep a strip of their own, or be shown by a separate source placed anywhere on the scene.
- **Filters.** Profanity is replaced by a picture or by stars, or the message is hidden. Words can be replaced by emotes or pictures. Repeats and flooding from one person can be hidden, as can `!commands` and bots. Messages that mention you are highlighted in the dock.
- **Throttled networks.** Where YouTube is slowed down, the plugin looks for a working route by itself: a direct connection, a split TLS handshake, or a proxy or VPN that it finds on the computer or that you enter.

## ▲ Install

1. Close OBS Studio.
2. Download the `.zip` from the [latest release](../../releases/latest) and unpack it.
3. Run **`Install.cmd`**. It finds OBS by itself and asks for administrator rights when OBS is in *Program Files*.
4. Start OBS. The **Stream Chat** dock opens on the right: enter your channels and press **Add chat to the scene**.

> [!NOTE]
> Windows may show a SmartScreen warning because the files are not code-signed: *More info → Run anyway*.
> To install by hand, or into a portable OBS, copy `stream_chat.dll` into `<OBS folder>\obs-plugins\64bit`.

To remove the plugin run **`Uninstall.cmd`**. Settings stay in `%APPDATA%\obs-studio\plugin_config\stream_chat`.

## ▲ Use

### The chat on a scene

1. In the dock open the settings (the gear) → **Chat on stream** and press **Add chat to the scene**, or add *Stream Chat* with **+** in the Sources list.
2. Choose a size preset or drag the frame of the source.

   > [!TIP]
   > Hold **Shift** while you drag an edge or a corner of the frame. Without it OBS keeps the proportions and the chat only grows or shrinks as a whole; with Shift you give it any shape: narrower, wider, taller. The text keeps its size all the while; it is changed separately, with the "Text size" slider.

3. Pick its style, its text size and what it shows (the chat with its cards, the chat only, or the cards only) in the same list, or in the source's *Properties*.

### The dock

*Docks → Stream Chat*. Right-click a message for its menu: reply, delete, time out, ban, the person's history, spotlight, hide from the stream. The buttons that appear when you point at a message are chosen in *Settings → My chat*.

### Writing and moderating on Twitch

*Settings → Accounts → Sign in*. The plugin shows a code; enter it on the Twitch page that opens. No key and no password is typed into the plugin. YouTube and Kick are read-only for now.

### 7TV emotes on YouTube and Kick: replacements and mod commands

On Twitch, 7TV emotes have everything they need: a set for the channel and an extension for the viewers. YouTube has none of it. The plugin brings the same to the chat on stream, that is, to the source on the scene and to the dock; it was made for YouTube first.

- **The 7TV set.** Names of the emotes of your 7TV set turn into pictures in YouTube messages too (*Settings → Advanced → 7TV emotes*).
- **Replacements.** Any word or phrase is replaced with a 7TV emote or a picture of yours: viewers type `KEKWait`, the stream shows the emote instead of the word (*Settings → Replacements*). Works on all three platforms.
- **Mod commands.** Replacements are added and removed right from the chat, without opening the settings:

```text
!replace KEKWait https://7tv.app/emotes/…         word → the 7TV emote from the link, in any letter case
!replace exact KEKWait https://7tv.app/emotes/…   only exactly as written
!replace hello KEKW                               an emote by name: from the channel's emotes or 7TV
!remove KEKWait                                  remove the replacement
```

The commands are understood in three languages at once: `!replace`, `!замена`, `!заміна` and `!remove`, `!убрать`, `!прибрати`, so a moderator writes in their own. They are accepted from moderators and the streamer, or from the streamer only. That is set in *Settings → Mod commands*; a command can also be renamed there, and then it answers to the new name only.

All of this changes only how the chat looks on stream. In the chat on the YouTube, Twitch or Kick site the message stays text; the emote is seen by those who watch the stream.

### The chat on top of the screen (for one monitor)

The same chat in a transparent window over the game: you see it, and it is not in the way, because the mouse goes through the window.

1. *Settings → Chat on stream → Chat on top of the screen → Show on top of the screen*.
2. Press **Move and resize**: the window gets a frame. Drag the bar at the top to move it, an edge or a corner to resize it. Then **Done** (or Enter). The place is remembered.
3. **Take off the screen** closes the window. It also closes by itself with OBS.

The window is shown over games in windowed and borderless modes; over "exclusive full screen" Windows shows nothing. Viewers see it with Display Capture; with Game Capture they do not, so add the ordinary chat to the scene for them. You cannot write or moderate from this window; the dock is for that.

### Hotkeys

*OBS Settings → Hotkeys*: clear the chat, remove the spotlight, spotlight the next message, send test messages.

## ▲ The settings, section by section

The settings open with the gear in the dock. Everything is saved at once; there is no Save button.

| Section | What is in it and when you need it |
|---|---|
| **Channels** | Your channels on YouTube, Twitch and Kick: a name, an `@handle` or a link. Each one shows whether its chat is connected. A YouTube stream is found by the channel name; if it was not, paste the link to the broadcast here. |
| **Accounts** | Signing in to Twitch, to write and moderate from the dock. The plugin shows a code (hidden until you press the eye); you enter it on the Twitch page. Reading chats needs no sign-in. |
| **Chat on stream** | Everything the viewers see. The list of your chats in OBS: the style, text size, size and what each shows (the chat with its cards, the chat only, the cards only). Common to all chats: which platforms, how many messages to keep, how donations, subscriptions and raids are shown (highlighted, as a plain message, or hidden), viewers' avatars, badges. The spotlighted message: on or off and for how many seconds. The chat on top of the screen and the test messages are here too. |
| **Styles** | How the chat looks. Eleven ready styles and your own; the ones in use come first. In the editor with a live preview: layout, background and rounding, the coloured stripe, text, names, the entrance animation, the look of the spotlighted message and of the combo. A style can be saved to a file and loaded from one. |
| **Your chat** | How the dock looks to you: text size, time, compact rows, events, deleted messages. Which buttons appear when you point at a message (spotlight, reply, delete, time out, ban, history). Whether repeats are folded into a ×N combo above the chat, and whether the spotlighted message is shown above the chat as viewers see it; both switches are also in the dock itself, to the right of "All / Mentions / Events". |
| **Profanity** | What happens to profanity on stream: replaced with a picture, with asterisks, or the message is hidden. Your own words and exceptions. In the dock the message stays readable in full. |
| **Replacements** | A word or a phrase → a 7TV emote or a picture of yours. Made first of all for places without 7TV (YouTube). More in the section about 7TV emotes above. |
| **Mod commands** | The same replacements, from the chat: `!replace`, `!remove`. Who may use them and what they are called. |
| **Spam** | The same thing from different people: a ×N combo card, one row with a counter, hide the repeats, or show everything. Repeats and flood from one person: how many messages in how many seconds count as spam. Spam is not shown on stream; in the dock it is pale or hidden. |
| **Mentions** | Words and names that make a message count as addressed to you. Such messages are highlighted in the dock and collected in the "Mentions" tab. |
| **Advanced** | A proxy for networks where YouTube is throttled; the 7TV set; the language; a copy of all settings in one file and restoring from a copy; the folder with logs; a report to describe a problem. |
| **About** | The version, the licence, links. |

## ▲ If something is wrong

| You see | Try |
|---|---|
| YouTube: "no connection" | The plugin looks for a working route by itself; give it a minute. If your network needs a proxy or a VPN, enter it in *Settings → Advanced*. |
| No dock | OBS menu *Docks → Stream Chat*. |
| Kick chat is a few seconds late | Kick changed its chat service; until the plugin reconnects it reads the message list instead. It recovers by itself. |
| The chat on the scene is empty | Check that the channels are entered and connected (*Settings → Channels*), then send test messages from the dock's "⋯" menu. |
| Something else | *Settings → Advanced → Make a report*, and attach the file to an [issue](../../issues). |

## ▲ How it works

```text
YouTube ─┐
Twitch  ─┼─▸ engine (Rust, inside OBS) ─┬─▸ chat source ─▸ embedded browser ─▸ your scene
Kick    ─┘                              └─▸ dock        ─▸ embedded browser ─▸ you
```

- **The engine** runs inside the OBS process: one connector per platform, the emote and picture cache, the filters and the settings. It serves the chat and dock pages on `127.0.0.1` (port 4790, or the next free one), which only this computer can open.
- **Drawing** is done by OBS's embedded browser, the same one browser sources use.
- **The platforms.** None of the three chats is read through an API meant for this purpose, so a change on a platform can break reading until the plugin is updated. Writing and moderating on Twitch use Twitch's official API.
- **What leaves the computer.** Requests to YouTube, Twitch and Kick; to 7TV, BetterTTV and FrankerFaceZ for emotes; to Google's static servers for emoji pictures; to api.ivr.fi for Twitch profile pictures, only while "Viewers' pictures" is on. No telemetry and no server of ours.
- **Secrets.** The Twitch sign-in is stored encrypted with Windows DPAPI for the current Windows user.

| Folder | Contents |
|---|---|
| `crates/core` | Message model, the hub that feeds the pages, style schema, translations |
| `crates/twitch`, `youtube`, `kick` | One connector per platform |
| `crates/net` | HTTPS and WebSocket client, proxies, the route around throttling |
| `crates/emotes`, `pics`, `rules`, `accounts` | Emotes, picture cache, filters and anti-spam, sign-in and moderation |
| `crates/server` | The engine: settings, local web server, assembly |
| `crates/plugin` | The OBS module: source, dock, hotkeys |
| `web/` | The chat, the dock and the settings pages |

## ▲ Build from source

Requirements: Windows, [Rust](https://rustup.rs) 1.89 or newer with the MSVC toolchain, Visual Studio Build Tools (C++). OBS does not need to be installed to build: the plugin links against it at load time.

```powershell
cargo test --workspace                       # all tests
cargo build -p streamchat-obs --release      # the plugin -> target\release\stream_chat.dll
cargo run -p streamchat-standalone --release # the same engine without OBS
powershell -File tools\package.ps1           # the release zip -> dist\
```

## ▲ Status

Developed and tested with **OBS Studio 33.0.3 on Windows 11**. It declares compatibility with OBS 30 and newer, but versions before 33 have not been tried yet; reports are welcome.

- About 500 automated tests, plus an end-to-end check that drives a real OBS: adding, renaming, restyling, resizing and deleting chat sources.
- Twitch moderation (delete, time out, ban) is written against Twitch's API but has not yet been exercised on a channel with real viewers.
- Memory in a 1.5-hour run with a live chat: about 30 MB for the engine and about 340 MB for the embedded browser's processes, both flat.
- The interface is in English and Russian and follows the language of OBS.
- The chat on top of the screen was checked on Windows 11 over ordinary windows; with games in their various modes, not yet.

Known problems of this version:

- After a dock was dragged with the mouse, the OBS window sometimes stops fitting its contents to its size. The cause is not established; restarting OBS puts everything back.
- A dock in a window of its own may stay white after OBS was minimised: OBS's embedded browser gives no picture. The plugin works around it by itself; if the dock is white all the same, resize it a little and report it.

Not supported: macOS and Linux; writing and moderating on YouTube and Kick (see [the roadmap](docs/ROADMAP.md)).

## ▲ License

[GNU GPL v3](LICENSE). Use the plugin however you like. You may change the code and reuse it as long as your version stays open under the same licence and credits the author, **OXOPOHA** (see [NOTICE](NOTICE)). Third-party parts are listed in [THIRD-PARTY.md](THIRD-PARTY.md).

OBS Studio is a project of the OBS Project. This plugin is not affiliated with or endorsed by it, nor by YouTube, Twitch or Kick.
