# Batching host calls

`batch.execute` sends several [host calls](plugin-api.md#host-calls) to the
app in one crossing instead of one at a time. It is experimental: its shape
may change in a way that needs a rebuild.
Use the ordinary calls first, and batch only where you have measured that the
crossings cost more than building the batch.

## What a batch can do

A batch is a list of commands, run in order. Each command is one host call
and behaves exactly as that call does, with the same permissions and limits.
A batch can hold these operations:

| Operation                                                         | Same as                                                     |
| ----------------------------------------------------------------- | ----------------------------------------------------------- |
| `log`                                                             | `log`                                                       |
| `uuid`, `random-bytes`, `has-permission`                          | `uuid`, `randomBytes`, `hasPermission`                      |
| `now`, `now-millis`, `clock-format`, `clock-add`                  | `clock.now`, `clock.nowMillis`, `clock.format`, `clock.add` |
| `frontmatter`                                                     | `markdown.frontmatter`                                      |
| `notes-all`, `notes-get`                                          | `notes.all`, `notes.get`                                    |
| `storage-read`, `storage-list`, `storage-write`, `storage-delete` | `storage.read`, `list`, `write`, `delete`                   |
| `tool-available`, `tool-run`                                      | `nativeTools.available`, `nativeTools.run`                  |

`notes.query`, `notes.countByDay`, `noteData`, jobs and ink cannot be batched.

A text argument is either a literal, `batch.text("…")`, or the text result of
an earlier command, `batch.previous(index)`. Only `uuid`, `now`,
`clock-format`, `clock-add`, `frontmatter` and `storage-read` give text, and a
`storage-read` that finds no file fails the batch. Batched clock operations
take times as RFC 3339 text, and `log` always names its level. A reference is
the only way one command uses another's result: there are no forward references, no picking fields
out of a result and no conditions. If your code needs to look at a result to
decide what to do next, run one batch, then build the next.

Each command has `keep`. Only results with `keep: true` come back to the
plugin, as `{ index, value }` with the command's index in the batch. `value`
is tagged by type, such as `{ tag: 'text', val }`; the variants are in
`batch.wit`. A result with `keep: false` can still be used by
`batch.previous` within the batch.

```ts
import { batch } from '@mindstream/plugin-sdk';

const replies = batch.execute([
  {
    operation: {
      tag: 'frontmatter',
      val: batch.text(JSON.stringify({ title: 'Example' }))
    },
    keep: false
  },
  {
    operation: {
      tag: 'storage-write',
      val: { path: batch.text('example.txt'), contents: batch.previous(0) }
    },
    keep: false
  },
  {
    operation: { tag: 'storage-read', val: batch.text('example.txt') },
    keep: true
  },
  {
    operation: { tag: 'notes-get', val: batch.text('known-note-id') },
    keep: true
  }
]);
// replies holds the results of commands 2 and 3
```

This batch needs `pluginStorage.read`, `pluginStorage.write` and
`notes.read`.

## Limits

| Limit                                    | Value |
| ---------------------------------------- | ----- |
| commands                                 | 128   |
| text arguments                           | 1,024 |
| literal text                             | 1 MiB |
| results, kept or not, with some overhead | 8 MiB |

The app checks the commands, references and sizes before it runs anything. A
batch whose arguments pass the 9 MiB
[per-call limit](plugin-api.md#limits) stops the call outright instead.

## When a command fails

The batch stops at the first failure. What earlier commands did stays done;
nothing is rolled back. TypeScript throws `HostBatchError`; Rust gets the WIT
`failure` record, which holds the error as `cause` in place of `kind` and
`detail`. They carry:

| Field            | Holds                                                                       |
| ---------------- | --------------------------------------------------------------------------- |
| `index`          | the command that stopped the batch, or 0 for a problem with the whole batch |
| `phase`          | `validation`, `execution` or `result-limit`                                 |
| `completed`      | how many commands finished                                                  |
| `replies`        | the kept results of the commands that finished                              |
| `kind`, `detail` | the [`HostError`](plugin-api.md#host-calls) kind and message                |

- `validation`: nothing ran, and `kind` is `invalid`. Fix the batch.
- `execution`: command `index` failed, and `completed` equals `index`. The
  failing command may have done part of its work, such as a program that
  wrote a file before it failed. Check before you repeat it.
- `result-limit`: command `index` succeeded, but its result went over the
  8 MiB. `completed` is `index + 1`, and that result is missing from
  `replies`. `kind` is `invalid`. Repeating the command repeats what it did.

```ts
import { batch, HostBatchError } from '@mindstream/plugin-sdk';

try {
  batch.execute(commands);
} catch (error) {
  if (!(error instanceof HostBatchError)) throw error;
  // error.index, error.phase, error.completed, error.replies, error.kind
}
```

Results with `keep: false` are gone once `execute` returns, so keep what you
need to recover. A new batch cannot refer to an earlier batch's results: pass
them as literals, and renumber `batch.previous` indices if you reuse commands.
A retry runs in the same call, with the time it has left.

Running out of time stops the whole call, during a batch as anywhere else.
`HostBatchError` cannot report it.

## Compatibility

A component built against an older version of the batch interface has to be
rebuilt. Plugins that do not use `batch` are not affected.
