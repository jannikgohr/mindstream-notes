# The local API

Other programs on your computer can work with your notes: a script, a clipper,
or an AI agent. Each one gets a token that says which folders it reaches and
what it may do there. Programs on other machines and web pages get no answer.

The API runs on Linux, macOS and Windows while a vault is open, in the app or
in [`mindstream serve`](command-line.md#keeping-a-vault-in-sync).

## Turning it on

In the app, open **Settings → Local API** and switch on **Turn on the local
API**. It is off by default. Under it you see the address, normally
`http://127.0.0.1:3736`, and whether the API answers there. If another program
uses that port, choose a different one.

`mindstream serve` always serves the API. Start it with `--no-api` if you don't
want that, or with `--port` to use another port.

## Tokens

Choose **New token** and pick what the token may do, the folders it is for and
how long it is valid. A token belongs to one vault. In its folders it reaches
everything, including folders made later. To the program, the rest of the vault
does not exist.

The token is shown once. Put it where your program keeps its secrets. The
settings list every token with when it was made, when it was last used and when
it expires. **Revoke** ends one at once.

The [command line program](command-line.md#tokens) makes tokens too. No token can
make other tokens, sign in or out, share a folder, change settings or delete
something for good.

A token limits programs that have nothing but the token. A program that runs as
your user can also open the vault's files. If you don't trust it, run it as
another user or in a container.

An AI agent needs no code to use the API: see
[Giving an AI agent access to your notes](ai-agents.md).

## Requests

Send the token with each request, and JSON in the body:

```sh
curl http://127.0.0.1:3736/v1/notes \
  -H "Authorization: Bearer $MINDSTREAM_TOKEN" \
  -d '{ "title": "Shopping", "content": "- milk", "tags": ["home"] }'
```

| Request                             | Needs       | What it does                                                                                 |
| ----------------------------------- | ----------- | -------------------------------------------------------------------------------------------- |
| `GET /v1`                           | any token   | The token's name, permissions and topmost folders                                            |
| `GET /v1/folders`                   | read        | Every folder in reach, with its path                                                         |
| `POST /v1/folders`                  | write       | Creates a folder from `name` and `parent_id`                                                 |
| `GET /v1/notes`                     | read        | Lists notes, the last changed first. Takes `folder_id`, `tag`, `title`, `limit` and `offset` |
| `POST /v1/notes`                    | write       | Creates a note from `title`, `content`, `folder_id` and `tags`                               |
| `GET /v1/notes/{id}`                | read        | One note with its text                                                                       |
| `PATCH /v1/notes/{id}`              | read, write | Changes a note, see below                                                                    |
| `DELETE /v1/notes/{id}`             | trash       | Moves a note to the trash                                                                    |
| `POST /v1/notes/{id}/images`        | read, write | Puts an image into a note, see below                                                         |
| `GET /v1/notes/{id}/images/{image}` | read        | An image in a note. Takes `max_size`                                                         |
| `GET /v1/notes/{id}/pages/{number}` | read        | A page of a PDF or a handwritten note as an image, see below. Takes `max_size`               |
| `POST /v1/pdfs`                     | write       | Makes a note from a PDF file. Takes `title`, `folder_id` and `tags`                          |
| `POST /v1/uploads`                  | any token   | Makes an address that takes one file without the token                                       |
| `GET /v1/search`                    | read        | Finds notes by the words in `q`. Takes `folder_id`, `tag` and `limit`                        |

`folder_id` includes the folders inside it, and `tag` the tags below it. When you
create something, you can leave the folder out if the token is for one folder.
A list with more to come has a `next_offset` to pass as `offset`.

### Changing a note

Text is Markdown. There are three ways to change it:

- `edits` replaces passages:
  `{ "edits": [{ "old_str": "milk", "new_str": "oat milk" }] }`. Each `old_str` has to be in
  the note exactly once.
- `append` adds a paragraph at the end.
- `content` replaces the whole text. Send the `revision` you read with it. If the
  note has changed since, the API refuses and you read it again.

Prefer the first two. They fit in with what someone else types in the same note.
The note's version history keeps the text as it was before.

`title`, `tags` and `folder_id` change the rest. `tags` replaces all tags.

Only notes with `editable` set to `true` take new text, and reading one of the others
says why in `not_editable_because`. The editable ones are Markdown notes
for the Folio editor, as every note made through the API is. To let programs
edit another Markdown note, turn on **Settings → Editor → Folio editor for new
notes** in the app, then choose **Convert to Folio note** in the note's menu.
Everything else, such as a drawing or a PDF, keeps its text, but its title, tags
and folder can change. In a shared folder you can only view, nothing can be
changed.

### Images

An image in a note's text is `![description](asset:mindstream/asset_1f0c…)`. Ask for it by
the ID at the end. The answer has its `mime_type` and the file as base64 in `data`. With
`max_size`, an image with a longer side than that many pixels comes smaller.

To add one, send the file as it is, or JSON with base64 in `data`:

```sh
curl "http://127.0.0.1:3736/v1/notes/$NOTE/images?alt=The%20beds&after=water%20the%20plants" \
  -H "Authorization: Bearer $MINDSTREAM_TOKEN" --data-binary @beds.jpg
```

It can be a PNG, JPEG, GIF or WebP file of up to 25 MB. `after` is a passage that is in
the note once. The image goes below its paragraph, or to the end of the note without
`after`.

If something else should send the file and not get your token, post
`{ "path": "/v1/notes/…/images?alt=The%20beds" }` to `/v1/uploads`. The `url` in the answer
takes that one file within ten minutes.

### PDFs and handwritten notes

To add a PDF, send the file like an image, up to 25 MB, with commas between the tags:

```sh
curl "http://127.0.0.1:3736/v1/pdfs?title=Report&tags=work,2027" \
  -H "Authorization: Bearer $MINDSTREAM_TOKEN" --data-binary @report.pdf
```

The `content` of a PDF is the text of its pages. Under each page it lists what was marked
there in the app: the words under a highlight, comments, fields that were filled in. A
scanned page without text says so.

Of a handwritten note, `content` is the text that a handwriting plugin has read from it. It
says for each page if that is missing or older than the writing.

`pages` is the number of pages. If `next_page` is not null, the text goes on: ask again with
`from_page` set to it.

`/pages/{number}` gives a page as it looks in the app, with highlights, comments, drawings
and handwriting on it. Fields filled in through the app are in `marked`, next to the image,
and not in the picture. Nothing in the API marks or writes on a page.

A search reads PDFs that it has not seen before, for up to 15 seconds. `not_searched_yet`
says how many are left. Search again to go on with them.

### Errors

A refused request has a status that fits and a body like this. `reason` stays the
same between versions; `message` is for people.

```json
{ "error": { "reason": "stale_note", "message": "the note has changed …" } }
```

| Status | `reason`                                          | What to do                                                    |
| ------ | ------------------------------------------------- | ------------------------------------------------------------- |
| 400    | `invalid`                                         | Fix the request                                               |
| 401    | `token_missing`, `token_unknown`, `token_expired` | Make a new token                                              |
| 403    | `permission_missing`                              | Make a token that may do this                                 |
| 403    | `read_only`                                       | You can only view this shared folder                          |
| 403    | `foreign_request`                                 | The request came from a web page or through another host name |
| 404    | `not_found`                                       | It does not exist, or the token does not reach it             |
| 409    | `stale_note`, `text_not_found`, `text_repeated`   | Read the note again and make the change from that             |
| 409    | `not_editable`                                    | The note's text cannot be changed here                        |
| 413    | `too_large`                                       | Send at most 25 MB in a file and 5 MB in any other request    |
| 503    | `vault_not_open`, `vault_busy`                    | Open the vault, or try again shortly                          |
