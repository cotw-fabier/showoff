# Product

## Register

product

## Users

People who show their screen to other people: developers recording a bug or a
demo, teachers and course makers narrating slides, presenters drawing over
their screen during a webinar or a call. They are on a Mac, usually in the
middle of something else, and ShowOff is the interruption they want to be as
short as possible.

Two states of mind matter:

- **Capturing.** They are mid-task, or live in front of an audience. Attention
  is on their own content, not on ShowOff. They reach for a hotkey, glance at a
  small overlay, and go back to what they were doing. Anything that makes them
  hunt, read or wait is a failure.
- **Editing.** They have sat down to trim, annotate and export. Attention is on
  the media. They want the familiar shape of a video editor (viewer, timeline,
  inspector) without having to learn one.

## Product Purpose

ShowOff is a fast, keyboard-first screenshot and screen recording app for
macOS with a built-in editor, open source under MIT OR Apache-2.0. It joins
capture, live annotation, narrated decks, live shows and a real multi-track
editor in one small app, so a capture goes from hotkey to finished file
without leaving it.

It exists because the polished tools are closed and paid, and the open ones
are capture-only or awkward. Success is a capture that reaches the clipboard
or a file without a main window opening, an edit a first-time user can finish
without a tutorial, and an interface that never feels slower than the thing
it is recording.

## Brand Personality

**Quick, quiet, a little cheeky.**

The working interface is calm and native: it looks like it belongs on a Mac
next to Final Cut and Keynote, and it gets out of the way. Its voice is plain
and short. Labels are verbs and nouns, errors say what happened and what to
do, nothing is cute while the user is working.

The humour lives at the edges only: the logo (an open hand presenting a
butterfly, a nod to the "is this a pigeon?" meme and a literal "show off"
gesture), the about box, empty states and the occasional easter egg. A user
who never notices the joke loses nothing.

Reference feel: Apple's pro apps and Adobe Premiere for the editor (dark
canvas, media first, viewer over timeline, inspector at the side), with far
less on screen than either.

## Anti-references

- **A web app in a window.** No Electron feel: no web-style buttons, oversized
  padding, custom scrollbars or non-native menus and dialogs.
- **Material / Android.** Flutter's defaults must not leak: no ripples, no
  floating action buttons, no Material dialogs, sheets or snackbars.
- **An OBS-style control wall.** Never every option at once. No dense grey
  panels that intimidate on first open.
- **Glossy AI-SaaS.** No purple gradients, glass cards, glow effects or
  marketing-page styling inside a tool.

## Design Principles

1. **The interface is never the slow part.** Every interaction answers within
   a frame. No animation delays an action; motion only confirms a change that
   has already happened. If a design choice costs input latency, it loses.
2. **The user's content is the star.** While capturing, ShowOff is a few small
   floating pieces over someone else's screen. While editing, the media has
   the most pixels and the most contrast, and the chrome recedes.
3. **Keys are visible.** Every action has a shortcut and every surface shows
   it, in tooltips, menus and overlays. The interface teaches the keyboard so
   the user needs the interface less.
4. **Small surface, deep model.** Show the few controls that matter now and
   reveal the rest on demand. A first-time user sees a simple app; the full
   timeline is underneath when they want it.
5. **One app, two toolkits, one look.** A Flutter window and a Swift overlay
   must be indistinguishable in colour, type, shape and behaviour. If the same
   control looks different in two places, one is wrong.
6. **Native first, jokes last.** Follow macOS conventions before inventing
   anything. Personality is saved for the logo and the edges.

## Accessibility & Inclusion

- WCAG 2.1 AA contrast for text and controls in both appearances, including
  overlays drawn over arbitrary screen content (overlays carry their own
  backing, never bare text over the screen).
- Everything is operable from the keyboard, with a visible focus indicator.
- Respect the system settings: Reduce Motion, Increase Contrast, Reduce
  Transparency, and light or dark appearance where a surface follows it.
- Colour is never the only signal: recording, selection, errors and tool
  state also carry an icon, a label or a shape.
- Controls carry accessibility labels for VoiceOver in both Flutter and Swift.
