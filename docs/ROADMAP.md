# Roadmap

Ideas that are planned but not part of the current version. Nothing here is a promise.

## Chat designer

A separate editor, started as its own program, for building a chat from scratch: layout and
placement of every element, how messages arrive and leave, animation down to individual letters,
saved as a style that the plugin can use. Today's style editor (presets, a schema of settings,
custom CSS, export and import as a file) is the first step in that direction.

## Native renderer

Drawing the chat inside the plugin instead of in OBS's embedded browser: far less memory and no
extra process, at the price of an own text, emote and animation engine. To be decided on measured
numbers of the browser-based overlay under a busy chat. It would also be the animation engine the
chat designer needs.

## Pixel style

A built-in style in the spirit of blocky pixel games, with a freely licensed pixel font that
covers Cyrillic bundled into the plugin.

## Accounts beyond Twitch

Writing and moderating from the dock on YouTube and Kick. Put off for now; what is known:

* Kick has an official API with sign-in on its site and permissions for sending, banning and
  deleting messages. It needs an application registered with Kick, and a way to sign in without
  shipping a secret if Kick asks for one.
* YouTube's official API gives one application 10,000 units a day for all of its users together
  (a message costs 20, a ban 200), so one shared key cannot serve every streamer. The choices are
  a key each streamer creates in Google's console, a quota increase from Google, or acting through
  a YouTube chat page signed in inside OBS's embedded browser (unofficial, and Google may refuse
  that sign-in).

Until then the plugin reads those chats without an account.
