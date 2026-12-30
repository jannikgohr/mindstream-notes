# Mobile shell

Phones and tablets run `src/lib/mobile/`, picked by user agent in
`src/lib/platform.ts`. Safari on an iPad sends a Mac's user agent, so there the
touch points decide. This page records the layout and navigation decisions
behind it. The code comments say how each piece works.

## Back

Every level the user can leave with Android Back owns one browser-history
entry. `state.svelte.ts` keeps two stacks:

- the base stack: list folder and bucket, the sidebar view in the list's
  place, and the note or plugin view open over or beside it, as one snapshot
  shape;
- overlays: sheets, dialogs, menus and drilled-in settings pages.

A surface gets Back by calling `useNavOverlay(isOpen, close)` while it
initialises. It holds an entry while `isOpen()` is truthy. A queue dialog
passes its current item, so each queued confirm gets its own level. The helper
does nothing until the mobile shell runs `installMobileHistoryNav`, so the
desktop shell never pushes entries for its dialogs.

Rules that came from bugs:

- A forward navigation while overlays are open, such as opening a search hit
  or a note from a sheet, closes them and reuses the top overlay's entry. Before
  this, the overlay's late reclaim `history.back()` popped the new note's
  entry.
- An overlay closed by its own UI gives its entry back a microtask later. An
  overlay opened in the same tick takes that entry instead, as when a menu item
  opens a sheet. A `back()` followed at once by a `pushState` can collapse
  into no popstate in Chrome. The bookkeeping counter then swallowed the
  user's next Back.
- `useNavOverlay` opens its level untracked. SvelteKit's `pushState` reads
  page state, so a tracked call re-ran the effect on every push and closed and
  reopened the level.
- A level pushed while a reclaim's `back()` is in flight waits for that pop.
  A tap closes a menu on pointerdown and opens a folder on click; pushed at
  once, the folder's entry was the one the reclaim popped.
- Settings' root level lives in the always-mounted `LazyMobileSettingsDialog`,
  not in the top bar that opens it or in the lazily loaded dialog. A tablet's
  layout change remounts the bar, and Back pressed during a cold load found
  no level and left the page.
- One reclaim at a time, and a level that closes before its deferred entry
  is written cancels that push. Two `back()` calls from the first entry
  would leave the page.
- Closing a sidebar view drops its level directly instead of calling Back,
  which a sheet open over the note beside it would have taken.
- Shared components (`ContextMenu`, `ConfirmDialog`, `SettingSelect`) call the
  helper themselves, with a unique id per instance, so a menu opened over a
  sheet closes on its own.
- We decided against a popstate fallback that sends Escape to whatever looks
  open. It would need DOM guessing and would still leave no entry for the
  dialog, so the base level underneath would pop.

A new sheet, dialog or menu that the mobile shell can show needs the helper.
Back inside a focused text field first hides the keyboard. The WebView does
that, not us.

## A folder that goes while it is open

Another device can put the open folder in the trash, delete it, move it or end
its share. A list left in it would create notes in the trash. `whenFoldersGo`
is the one rule, for the phone, the tablet and the desktop tree's name field:

- The list goes up to the nearest folder its view still has, else to the view's
  root, and one toast names the folder that is gone. Every Back level follows.
  Levels that show the same afterwards become one, or a Back would do nothing.
- A note open from the folder stays open. The list under or beside it moves.
- An open name sheet keeps the typed name and says where it creates now. In
  Shared it closes when no folder is left, since its root takes no notes.
- A sync can take a folder's row out and put it back, so a missing row counts
  only once the sync and the reload after it have ended. A folder in the trash
  counts at once.

## Where a list was scrolled to

A phone unmounts the list under a note, so `state.svelte.ts` keeps a place for
each list and `rowWindow` brings the list back to it.

- The place is the rows that were in view, not only a scroll position. A sync
  may have added rows above them, and the first of them may be gone.
- The note last opened doesn't count as one of those rows. Editing it moves it
  to the top of a list sorted by date, and the list would follow it there.
- Going forward into a folder or another bucket forgets the place of the list
  it opens, so that one starts at its top. Only Back returns to a place.

## Note list toolbar

Plugin views come first: tab views (Graph), then sidebar views (Journal).
After a divider come the list's own settings: one **Sort and filter** button,
then the list/grid switch.

- The list/grid switch is one button that shows the layout it switches to,
  labelled as the action, like Google Keep.
- Sort and the tag filter share one bottom sheet in the whole mobile shell. A
  width threshold would mean two code paths, two sets of surfaces to wire for
  Back, and a control that changes on rotation. The tablet list pane is as
  narrow as a phone anyway. The button shows the sort glyph, so the order stays
  readable at a glance, with the number of filter tags on it.
- The button, not the sheet, registers the tag filter control. New notes take
  the filter's tags only while a control is mounted (`tagsForNewNote`), and the
  sheet is usually closed.

## Plugin sidebar views

Obsidian's mobile app has no ribbon. It puts ribbon actions under a menu at
the end of the navigation bar and sidebar views in swipe-in drawers. We gave
Journal a direct button instead, beside Graph, since a daily note is a
daily tap.

- A sidebar view takes the list's place: a screen of its own on a phone, the
  list pane on a tablet. Its actions sit in its header as icons.
- Views about the open note set `followsOpenNote` in the manifest. The mobile
  shell leaves them out, so Graph's local graph is desktop-only for now. On a
  phone the list and a note are never on screen together, and
  `ui.activeNoteId` outlives the editor, so a listed local graph would show
  whatever note was open last.
- A single **Views** button holds them when separate buttons would leave the
  breadcrumb under 160px (at the default UI font size), enough for a folder
  name of two words. With Graph and Journal that happens on a 360px phone and
  in a tablet's 320px list pane, but not at 412px. It depends on the row's
  width, not on the folder, so the buttons don't move while browsing.

## Tablets

From 720 CSS px wide, in either orientation, the list pane (320px, 384px from
1024px) and the open note sit side by side. Material's list-detail layout
starts at 840px. We start at 720 so portrait tablets (about 800px) get two
panes too, rather than phone rows stretched across the screen.

- The nav state is the same in both layouts; only the rendering differs
  (`MediaQuery` in `MobileLayout`). Rotating keeps the place in history.
- A note opened from the list pane (rows, the Journal, search) replaces the
  open note instead of stacking a Back level. The levels below that showed the
  same note follow the swap, so Back walks the list out without bringing the
  old note back. A link followed inside the note still stacks. List rows say
  they come from the list. Other opens, such as Journal rows and search hits,
  count as from the list when the list pane had the last touch or focus.
- The note keeps its back arrow, which still steps back through followed
  links. Back from the first note opened leaves the pane empty.
- A button left of the note's back arrow hides the list. Portrait hides it
  whenever a note or plugin view opens beside it, however it was opened, like
  a drawer: at about 800px, a 320px list leaves the note too narrow.
  Landscape shows it until the user hides it. Rotating resets the choice to
  the orientation's default, and with nothing open the list always shows.
  Hiding is a layout choice, not a Back level. The hidden list stays mounted
  so it keeps its scroll, but hiding it closes the list's sheets and menus,
  the create menu and a selection; otherwise Back would first close something
  the user can't see.
- The list's top bar and the note's header share one height, so their
  borders line up across the panes.
- The editor's floating toolbar and the note details sheet are fixed to the
  window, so they read `--detail-inset-left` from the note pane to stay off
  the list, which stays usable beside them. The pane is `isolate`, so they
  stay under the shell's own sheets and menus, and the details sheet is not
  `aria-modal` there. We tried
  `contain: layout` on the pane instead. It moved every popup and drag ghost
  that positions itself in window coordinates, such as the PDF zoom menu.
- Bottom sheets carry `.mobile-sheet`: centred and capped at 40rem, as
  Material caps modal sheets on large screens. Settings and plugin docs cap
  their content at 42rem.
- We rejected running the desktop shell on tablets. It is built for a
  pointer, with hover-revealed actions and dockview tabs, and it has no Back
  integration.

## Touch sizes at any width

Settings controls used `sm:` for the desktop sizes, so a tablet, or a phone in
landscape, got desktop-sized switches and inputs. They now use the `desk:`
variant from `app.css`: at least 640px wide and outside the mobile shell.
`MobileLayout` sets `data-shell="mobile"` on the root for this.

## Plugin docs on a phone

Docs open as a drilled-in page, like a settings category: Back at the top
left, the plugin name centred. They open on the requested or first section.
With several sections, a **Contents** menu at the top right switches between
them in place, so Back always closes the docs. The header keeps the plugin
name because each section's own heading opens the page. The menu sits inside
the dialog's content, so bits-ui doesn't count a tap on it as a tap outside.
