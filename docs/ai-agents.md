# Giving an AI agent access to your notes

An AI agent can read, search and write notes over the Model Context Protocol
(MCP), which most agent programs speak. An open vault serves it as part of the
[local API](local-api.md). The agent reaches the folders its token is for and
nothing else.

There are two ways to set it up. Either the agent uses a vault on your own
computer, or it has an account of its own on another machine and you share a
folder with it.

## On your own computer

1. In the app, turn on **Settings → Local API** and create a token for the
   folders the agent may use. Under the token you see the address for agents,
   normally `http://127.0.0.1:3736/mcp`.
2. In the agent's program, add an MCP server of the type HTTP with that address
   and the token as its bearer token.

The agent can use your notes while the vault is open.

### Hermes

1. Under the new token in Mindstream, press **Copy the entry**.
2. In the Hermes app or its Webapp, open **Connections** and press **+**.
3. Paste the entry into the field at the top, which fills in the others, and save.

Hermes then lists the tools. It keeps the token in its `config.yaml`. To have it
in its `.env` instead, fill in the form yourself: **Streamable HTTP**, the
address, and the token under **Bearer token**. Hermes may then report once that
the connection failed, and connect within a minute.

Hermes has to run on the same machine as the vault. In a container it needs the
machine's own network, as `docker run --network host` gives it.

### Programs that start their tools

Some programs take a command instead of an address. For them there is
`mindstream mcp`, from [the command line program](command-line.md). Its download is
for Linux, and on macOS and Windows you build it yourself:

```json
{
  "mcpServers": {
    "mindstream": {
      "command": "mindstream",
      "args": ["mcp", "--token-file", "/home/you/.config/mindstream/token"]
    }
  }
}
```

Save the token in a file that only you can read, or pass it in the environment
variable `MINDSTREAM_TOKEN`. Use `--port` if the API is not on port 3736.

An agent that works in a terminal can also use
[the commands for notes](command-line.md#notes-and-folders) with the same
variable.

## With an account of its own

The agent runs on a machine without a screen and its notes sync to you. It
never has your password, your recovery key or the notes outside the folder you
share.

1. On the agent's machine, create a vault and an account for it, and make the
   vault the one that the commands use. Write down the recovery key. If the
   machine has no keystore, add `--key-file`, as
   [Signing in](command-line.md#signing-in) explains.

   ```sh
   mindstream vault create Agent
   mindstream vault use Agent
   mindstream signup --server https://notes.example.com \
     --username my-agent --email agent@example.com
   ```

2. In your app, make a folder for the agent and share it with `my-agent` as **Can
   edit**.

3. On the agent's machine, compare the digits that `share list` shows with the
   ones in your app. Then accept, and make a token for the folder:

   ```sh
   mindstream share list
   mindstream share accept <id>
   mindstream token create Agent --folder "For my agent"
   ```

4. Keep the vault open. The guide to the command line has
   [a service for systemd](command-line.md#keeping-a-vault-in-sync) that does.

   ```sh
   mindstream serve
   ```

5. `token create` printed an entry with the address and the token. Paste it into the
   agent's program, as [above](#on-your-own-computer).

Share the folder from your account to the agent's, rather than the other way
round. Then you own the notes, and you can end the agent's access at any time by
taking it off the folder's list of people.

Every change the agent makes syncs to you, and what you write in the folder
syncs to the agent.

## What the agent can do

| Tool                                       | Permission     |
| ------------------------------------------ | -------------- |
| List folders and notes                     | read           |
| Search and read notes                      | read           |
| Look at images, drawings and pages of PDFs | read           |
| Create notes and folders                   | write          |
| Change notes and move them                 | read and write |
| Put images into notes                      | read and write |
| Add PDFs                                   | write          |
| Draw diagrams                              | write          |
| Change drawings                            | read and write |
| Move notes to the trash                    | trash          |

The agent sees only the tools its token allows. Before it changes a text that
someone else wrote, the note's version history keeps the old text. It cannot
delete anything for good, share folders or change settings.

To add an image or a PDF, the agent runs a command that Mindstream gives it, which
sends the file from the disk. An agent that cannot run commands cannot add files. To see
an image or a page, its model has to be one that reads images.

Of a PDF the agent gets the text and your marks: what you highlighted, your comments and
the fields you filled in. It can also look at a page as you see it in the app, with
your handwriting on it. Of handwritten notes it gets the text that a handwriting plugin
has read, and the same kind of picture. It cannot mark a PDF or write in a handwritten note.

For a diagram, the agent names the boxes and the arrows between them, and Mindstream
places them in a drawing that you can go on with in the app. This suits flowcharts, state
machines, entity diagrams and architectures. The agent can also read drawings you made and
add to them. What it does not name stays where you put it. It cannot draw freehand.

It can read every kind of note, but change the text only of
[notes for the Folio editor](local-api.md#changing-a-note). The notes it creates
are such notes. The ones you write in the app are not, unless you turn on
**Settings → Editor → Folio editor for new notes**. That also adds **Convert to
Folio note** to the menu of a note you already have.

## What to watch for

An agent reads notes as it reads any text, and a note can contain text that tries to
give it orders. Mindstream tells the agent to treat notes as content, but
that is no guarantee. So give the agent a folder of its own instead of the
whole vault, leave out the trash permission unless it needs it, and be careful
with folders that other people write in.

What the agent reads goes to the company that runs its AI model. End-to-end
encryption protects the notes between your devices and not from a program that
you let read them.

If the agent runs commands on its machine as the same user as `mindstream serve`, it
can open the vault's files without a token. Run the two as different users, or
give the agent's account only what it may see in the first place. An account of
its own does that.
