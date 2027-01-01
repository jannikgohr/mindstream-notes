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

In the dashboard, open **MCP** and choose **Add Server**:

| Field          | Value                       |
| -------------- | --------------------------- |
| Name           | `mindstream`                |
| Transport      | HTTP/SSE                    |
| URL            | `http://127.0.0.1:3736/mcp` |
| Authentication | Bearer token                |
| Bearer token   | The token                   |

Then press the button for testing the connection, which lists the tools. In
Hermes Desktop you can paste the whole entry instead: **Copy the entry**, next
to the address in the app, copies it.

Hermes has to run on the same machine as the vault. In a container it needs the
machine's own network, as `docker run --network host` gives it.

### Programs that start their tools

Some programs take a command instead of an address. For them there is
`mindstream mcp`, from [the command line download](command-line.md):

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

On the agent's machine, create a vault and an account:

```sh
mindstream vault create Agent
mindstream --vault Agent signup --server https://notes.example.com \
  --username my-agent --email agent@example.com
```

Write down the recovery key it shows. If the machine has no keystore, add
`--key-file`, as [Signing in](command-line.md#signing-in) explains.

In your app, make a folder for the agent and share it with `my-agent` as **Can
edit**. Then accept it on the agent's machine, after comparing the digits
`share list` shows with the ones in your app:

```sh
mindstream --vault Agent share list
mindstream --vault Agent share accept <id>
```

Keep the vault open with
[`mindstream --vault Agent serve`](command-line.md#keeping-a-vault-in-sync), make
a token for the folder and give it to the agent as above:

```sh
mindstream --vault Agent token create Agent --folder "For my agent"
```

Share the folder from your account to the agent's, rather than the other way
round. Then you own the notes, and you can end the agent's access at any time by
taking it off the folder's list of people.

Every change the agent makes syncs to you, and what you write in the folder
syncs to the agent.

## What the agent can do

| Tool                       | Permission     |
| -------------------------- | -------------- |
| List folders and notes     | read           |
| Search and read notes      | read           |
| Create notes and folders   | write          |
| Change notes and move them | read and write |
| Move notes to the trash    | trash          |

The agent sees only the tools its token allows. Before it changes a text that
someone else wrote, the note's version history keeps the old text. It cannot
delete anything for good, share folders or change settings.

It can read every kind of note, but change the text only of
[notes for the Folio editor](local-api.md#changing-a-note). The notes it creates
are such notes. Convert the ones of yours that it should edit.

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
