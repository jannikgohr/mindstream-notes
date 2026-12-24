# Plugin views

A Wasm plugin can add a view to the sidebar, or open one as a tab beside
notes. The plugin returns the view as data, and the app draws it with its own
components, so it follows the theme, the keyboard and screen readers. A view
runs no code in the page.

## Sidebar views

```json
"sidebarViews": [{
  "id": "calendar",
  "labelKey": "view.label",
  "icon": "icons/calendar.svg",
  "actions": [{ "id": "today", "labelKey": "action.today", "icon": "icons/today.svg" }],
  "render": { "type": "schema", "render": "render", "onEvent": "onEvent" }
}]
```

The view gets an entry in the sidebar's navigation, after **Home**.

| Field             | Value                                                                                                                                          |
| ----------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `labelKey`        | required. The navigation entry's name                                                                                                          |
| `icon`            | required. The navigation entry's `.svg` icon                                                                                                   |
| `actions`         | optional buttons, each `{ id, labelKey, icon, inline? }`, all but `inline` required. See below                                                 |
| `followsOpenNote` | `true` for a view about the open note, such as a local graph. Phones and tablets leave it out                                                  |
| `render`          | required. Always `type: "schema"`, with the names of the `render` and `onEvent` exports. Both are required, even when the view sends no events |

Actions show in the row above the navigation while the view is selected: the
first with its label, the rest as icons. With `inline: true` an action is an
icon at the end of the view's own navigation entry instead. A click calls `onEvent` with the
action's `id` as `event` and `null` as `value`.

## Tab views

```json
"tabViews": [{
  "id": "graph",
  "labelKey": "tab.label",
  "icon": "icons/graph.svg",
  "render": { "type": "schema", "render": "renderTab", "onEvent": "onEvent" }
}]
```

`labelKey` is the tab's title; all four fields are required. A tab view has no entry of its own. The plugin opens
it by returning the `{ effect: "openTabView", viewId: "graph" }` effect from a
command, a toolbar button or a view. Each view has at most one tab. The app
restores it with the rest of the layout and closes it when the plugin is
turned off. While the tab is active no note is open, so `activeNoteId` is
`null`, except in a sidebar view with `followsOpenNote`. That one keeps the note
that was open before the tab, until you close the note.

## Drawing a view

The app calls the `render` export with the [context](plugin-api.md#the-context)
plus `state`, and draws the `view` it returns. This view lists the ten notes
edited last and needs `notes.read`:

```ts
import { definePlugin, notes, type Context } from '@mindstream/plugin-sdk';

type State = { limit: number } | null;

export const invoke = definePlugin({
  render(ctx: Context & { state: State }) {
    const limit = ctx.state?.limit ?? 10;
    const recent = notes.query({ limit });
    return {
      state: { limit },
      view: {
        type: 'stack',
        children: [
          {
            type: 'heading',
            text: { key: 'view.recent', count: recent.length }
          },
          {
            type: 'list',
            items: recent.map(({ note }) => ({
              label: note.title,
              noteKind: note.kind,
              on: { effect: 'openNote', noteId: note.id }
            }))
          },
          { type: 'button', label: { key: 'view.more' }, on: { event: 'more' } }
        ]
      }
    };
  },
  onEvent(ctx: Context & { state: State; event: string; value: unknown }) {
    if (ctx.event === 'more')
      return { state: { limit: (ctx.state?.limit ?? 10) + 10 } };
    return {};
  }
});
```

A plugin keeps nothing between calls, so a view keeps its state by returning
it. The app hands back the last `state` returned on the next call. It starts
as `null`; a returned `state` replaces it, and a result without a `state` key
keeps the old one. State lives in memory: switching sidebar views keeps it,
restarting the app does not. Keep what must survive a restart in
[storage](plugin-api.md#storage-pluginstorageread-pluginstoragewrite).

The app calls `render` again, 150 ms after the last of these: a note is
created, edited, renamed, moved, trashed or deleted; folders change; the
plugin's settings change; the language or the open note changes. Writing
plugin data on a note does not count.

### Events

Anything clickable has an `on`, which is either:

- an [effect](plugin-api.md#effects), performed directly without calling the
  plugin, or
- `{ event, value? }`, which calls `onEvent` with the context, `state`,
  `event` and `value`. An event name starts with a letter and holds letters,
  digits, `_` and `-`, at most 64 characters.

`onEvent` returns `{ state?, effect? }`. The app performs the effect, then
calls `render` again. Calendar and graph nodes send their own `value`, as
described below. Calls run one at a time, in order. If an export throws, the
view shows the message above what it last drew.

## Nodes

| Node                                                                       | Draws                                                                  |
| -------------------------------------------------------------------------- | ---------------------------------------------------------------------- |
| `{ type: "stack", children }`                                              | its children, top to bottom                                            |
| `{ type: "heading", text }`                                                | a section label                                                        |
| `{ type: "text", text, tone? }`                                            | a line of text. As the whole view, it shows centred, as an empty state |
| `{ type: "button", label, icon?, on }`                                     | a button                                                               |
| `{ type: "list", items }`                                                  | rows like the file tree's                                              |
| `{ type: "calendar", month, selected?, days, onSelect, onOpen?, onMonth }` | a month grid                                                           |
| `{ type: "graph", nodes, onSelect, … }`                                    | notes as a graph of their links                                        |

`tone` is `"muted"` or `"accent"`. `icon` is an `.svg` path in the plugin
folder.

A list item is `{ label, detail?, icon?, noteKind?, tone?, on? }`. `noteKind`
shows that kind's icon in place of `icon`. An item without `on` cannot be
clicked. In a sidebar view on the desktop, a row whose `on` is an `openNote`
effect behaves like the note in the file tree: it has the note's menu,
without **Move to…**, and its favourite and delete buttons.

A `calendar` shows `month`, as `YYYY-MM`, with weeks starting on the day the
app's language starts them, today marked and the neighbouring months' days
greyed out. `days` maps `YYYY-MM-DD` to `{ marks?, strong?, title? }`: up to
four dots, each `"accent"` or `"muted"`, a bold number when `strong` is
`true`, and a tooltip. `onSelect`, `onOpen` and `onMonth` are event names. A
click sends `onSelect` with the day as `value`, a double click also sends
`onOpen` with the day, and paging sends `onMonth` with the new `YYYY-MM`.

### Text

Wherever a node shows text (`text`, `label`, `detail`, a day's `title`), give
one of:

- a string, shown as it is. Use it for content such as a note title.
- `{ key, params?, count? }`: a string from the plugin's
  [`i18n`](plugin-manifest.md#i18n) in the app's language. `{name}` in it is
  filled from `params`, whose values are strings or numbers. With `count`, the
  key gets the language's plural category as a suffix, such as
  `view.recent.one` or `view.recent.other`, and `{count}` is filled in.
  `.other` is the fallback; the key without a suffix need not exist.
- `{ date: "YYYY-MM-DD", format }`: the day in the app's language. `format` is
  an object of parts as `Intl.DateTimeFormat` takes them: `weekday` (`long`,
  `short`, `narrow`), `day` (`numeric`, `2-digit`), `month` (`long`, `short`,
  `narrow`, `numeric`, `2-digit`), `year` (`numeric`, `2-digit`).

### Graph

A `graph` draws `nodes` and the links between them. It needs only
`notes.read`, because the app finds the links in the notes' text itself.

| Field        | Value                                                                                                                                                                   |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `nodes`      | `[{ id, label?, group? }]`. A node without `label` is a note, by its id. One with a `label` is the plugin's own, such as a tag, drawn as a ring. `group` picks a colour |
| `links`      | `[[id, id], …]`: extra links between any two nodes                                                                                                                      |
| `onSelect`   | the event sent with a clicked node's id as `value`                                                                                                                      |
| `focus`      | a node id: draw only what is within `depth` links of it. An empty `focus`, or one not in `nodes`, draws nothing                                                         |
| `depth`      | 1 to 5, default 1                                                                                                                                                       |
| `orphans`    | `false` leaves out nodes without links. Default `true`                                                                                                                  |
| `directions` | `true` colours the links of the hovered or focused node by direction                                                                                                    |
| `forces`     | `{ centre?, repel?, link?, linkDistance? }`. The first three scale the usual strength, 0 to 2. `linkDistance` is 10 to 200, default 40                                  |
| `action`     | `{ label, on }`: a button over the graph's top left corner, such as a way back out of a focused view                                                                    |

If the plugin has settings, the graph gets a button that opens them over it, with presets people can save.

### Limits

The app drops what it cannot use instead of refusing the view. Unknown nodes
and fields are left out; a view whose top node is unusable shows an error.

| Limit                      | Value          |
| -------------------------- | -------------- |
| nesting below the top node | 6 levels       |
| children of a stack        | 100            |
| list items                 | 200            |
| calendar days              | 62             |
| text                       | 300 characters |
| `params` per text          | 8              |
| graph nodes                | 200,000        |
| graph links                | 1,000,000      |

Past a limit the rest is cut off.
