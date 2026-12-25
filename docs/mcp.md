# Let an agent use OSKV

An AI agent sends OSKV a command in plain words, such as “Open TextEdit and write a two-line welcome note”. OSKV carries it out like a command typed in the bar, then returns its reply and a journal of the gestures. The agent connects through [MCP](https://modelcontextprotocol.io/), over standard input and output.

This feature is experimental and off by default.

## Turn it on

1. Set up a provider and desktop access in OSKV.
2. Open **Settings → Experimental** and turn on **Control from an agent (MCP)**.
3. Choose **Copy** next to **Connect an agent** and add the configuration to your agent, as below. You do this once. It holds an access code, and OSKV refuses an agent without it.
4. Choose **Done** to return to the bar. OSKV refuses commands while its settings are open.

You have no command to run. The agent starts a small OSKV process by itself, and that process passes each command to the OSKV you have open. If OSKV is closed, the first command opens it in a window of its own:

- It closes with the agent, unless you have used it. Once you type or say a command, take a call or open its settings, it is yours and stays open.
- You can quit it. The agent stays connected, and its next command opens OSKV again.

Turn the option off to refuse every command. The agent can stay connected, and its code works again when you turn the option back on.

To turn away every agent, for example after a code leaked, choose **New code**. Then copy the configuration again into the agents that you want to keep.

## Add it to your agent

The configuration that you copy looks like this, with the path of your own copy of OSKV and your own code:

```json
{
  "mcpServers": {
    "oskv": {
      "command": "/Applications/OSKV.app/Contents/MacOS/OSKV",
      "args": ["mcp"],
      "env": { "OSKV_MCP_CODE": "your code" }
    }
  }
}
```

If the file of your agent already has `mcpServers`, add only the `oskv` entry to it. Restart the agent, or reconnect its MCP servers. Do not put this code in a file that you share or commit, such as the `.mcp.json` of a project.

**Claude Desktop.** Paste it into `~/Library/Application Support/Claude/claude_desktop_config.json` on macOS, or `%APPDATA%\Claude\claude_desktop_config.json` on Windows.

**Claude Code.** Add OSKV to all your projects from a terminal:

```sh
claude mcp add --env OSKV_MCP_CODE="your code" --scope user oskv -- /Applications/OSKV.app/Contents/MacOS/OSKV mcp
```

**Codex CLI.** Add this to `~/.codex/config.toml`. Its default limit is one minute, which is short for a command:

```toml
[mcp_servers.oskv]
command = "/Applications/OSKV.app/Contents/MacOS/OSKV"
args = ["mcp"]
env = { OSKV_MCP_CODE = "your code" }
tool_timeout_sec = 600
```

Another client needs the same three values: the path of OSKV as the command, `mcp` as its only argument and the code in the environment variable `OSKV_MCP_CODE`. From a source checkout, the path is the one of the `oskv` launcher.

## What the agent receives

- `control_desktop` takes one command. It returns the reply of OSKV and the journal, also when it stops before the end. If OSKV crashes during a command, the journal is lost, and the agent is told to look at the screen first. The journal names the application in front and the control under each click, when the system gives their names. It gives the length of a typed text, not the text.
- `screen_capture` returns a picture of the window in front. It exists only if you add `--screenshots` after `mcp` in the arguments. The agent can then take a picture at any time, and that picture goes to its model provider with everything the window shows. On Linux with Wayland, it covers the whole main display.

## While it works

- The bar shows **Controlled by MCP** while a command runs. The stop button ends the command and tells the agent.
- **Review every gesture** and the approval of sensitive actions apply as usual. Only you can approve, on screen.
- The microphone of the computer is closed during a command, so nothing said near it reaches OSKV, and its shortcut does not open it. If OSKV was listening, it listens again after the command. The stop button also ends the listening.
- OSKV runs one command at a time. It refuses another while it works, while you speak, during a WhatsApp call or while its settings are open. Each command stands alone, without memory of the previous ones.
- A command can take minutes. If your client has a short tool timeout, raise it. A cancelled command stops.
- On macOS, the open OSKV uses its own permissions. If the agent opens OSKV, macOS applies those of the application that runs the agent, such as your terminal. `screen_capture` always needs Screen Recording for that application.

## Risks

Whoever has the access code and runs under your account can send commands, and OSKV carries them out with its own permissions. The code keeps out programs that you did not connect. It does not stop malicious software on your account, which can read the configuration of your agent. An agent can also be misled by what it reads. Keep **Review every gesture** on. See [Security](../SECURITY.md).
