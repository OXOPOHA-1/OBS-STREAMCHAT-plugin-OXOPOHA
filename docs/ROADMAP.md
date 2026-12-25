# Roadmap

Ideas that are planned but not part of the current version. Nothing here is a promise.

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

## Linux and macOS

The engine and the drawing do not depend on Windows, and the plugin's code for the other systems is
begun. What is missing: a build and somebody to try it there, a way to install it, and a window over
the game for each of them.

## Writing from the window over the game

Today it only shows the chat. Answering and moderating from it would need a key that gives it the
keyboard for a moment, without taking it from the game by accident.

## The dock without a browser

The chat on stream is drawn by the plugin; the dock and the settings are still pages in OBS's embedded
browser. Drawing them natively as well would save most of the memory the plugin still costs.
