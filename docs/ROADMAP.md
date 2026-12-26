# Roadmap

Planned features that are not part of the current version. The order is not fixed.

## Writing and moderating on YouTube and Kick

* Kick has an official API with sign-in on its site and permissions for sending, banning and
  deleting messages. It needs an application registered with Kick and a sign-in that works
  without a secret inside the plugin.
* YouTube's official API gives one application 10,000 units a day for all of its users together
  (a message costs 20, a ban 200), so one shared key is not enough. It takes a key of the
  streamer's own or a higher quota from Google.

Until then both chats are read without an account.

## Linux and macOS

The engine and the drawing do not depend on Windows, and part of the plugin's code for the other
systems exists. Missing: builds, tests on these systems, an installer and the window over the game.

## Writing from the window over the game

The window only shows the chat. Replies and moderation need a hotkey that gives it the keyboard
for a moment without taking it from the game.

## The dock without a browser

The chat on stream is drawn by the plugin; the dock and the settings are pages in OBS's embedded
browser. Drawing them natively would save most of the memory the plugin uses.
