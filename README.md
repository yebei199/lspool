# lspool

Share one language server between every editor window, terminal and AI agent
that works on the same project.

Opening a project in three places normally starts three `rust-analyzer`s, each
indexing from scratch and each holding its own gigabytes. With `lspool` the
first client starts the server and the others join it: they are ready at once
and cost next to nothing.

It is used every day to share rust-analyzer and pyrefly between several neovim
windows and [Serena](https://github.com/oraios/serena) sessions.


## Install

```sh
$ cargo install --git https://github.com/yebei199/lspool
```

or with nix:

```sh
$ nix profile install github:yebei199/lspool
```


## Use

1. Keep `lspool server` running. There are examples for
   [systemd](lspool.service) and [launchd](lspool.plist).
2. Use `lspool` wherever a language server command is expected. It starts
   `rust-analyzer` unless told otherwise:

   ```sh
   lspool                                                   # rust-analyzer
   lspool client --server-path /usr/bin/pyrefly lsp         # any other server
   LSPOOL_SERVER=/path/to/rust-analyzer lspool              # when only the path can be set
   ```

   Neovim:

   ```lua
   vim.lsp.config("rust_analyzer", { cmd = { "lspool" } })
   ```

   [Helix](examples/helix/languages.toml), and
   [neovim connecting to the socket directly](examples/neovim/init.lua).

| Command         | What it does                                             |
| --------------- | -------------------------------------------------------- |
| `lspool status` | running servers and their clients, `--json` for scripts  |
| `lspool reload` | ask the project's rust-analyzer to reload the workspace  |
| `lspool sync`   | make the server read its open files from disk again      |
| `lspool config` | the configuration in effect                              |


## How it works

`lspool client` looks like a language server to the editor, but only forwards
its input and output to `lspool server`. The server keeps one language server
for each combination of

- server path and arguments,
- workspace root, and
- the environment variables listed in `pass_environment`,

and stops it once it has had no clients for `instance_timeout`. Request IDs are
rewritten so that each response reaches the client that asked.

A client joining a server that is already running gets what it missed: the
registered capabilities, the last `experimental/serverStatus`, which is how
rust-analyzer says it has finished loading, and the progress that is running or
ended last, which is how others do.

Limits:

- The settings of the client that came first apply to everyone.
- Requests from the server which need a client to act, such as applying an edit,
  are dropped.
- One workspace root per server. Subfolders listed next to their root are fine,
  separate roots are answered with an error.
- When two clients edit the same file without saving, the server can lose track
  of its contents; `lspool sync` repairs that.


## Configuration

`config.toml` in the configuration directory, `~/.config/lspool` on Linux. Every
option is optional, these are the defaults:

```toml
# Seconds a language server is kept without clients, `false` for ever.
instance_timeout = 300
# Seconds between checks for that.
gc_interval = 10

# Address and port, or the path of a unix socket. There is no authentication,
# so stay on localhost.
listen = ["127.0.0.1", 27631]
connect = ["127.0.0.1", 27631]

# Overridden by RUST_LOG, same syntax.
log_filters = "info"

# Names of environment variables handed from the client to the language server,
# as globs, `!` excludes. Clients share a server only when these have the same
# values, so list what the server needs rather than everything: a variable that
# differs between terminals, such as WINDOWID, gives each its own server.
# For example ["PATH", "LD_LIBRARY_PATH"], or ["*", "!WINDOWID"].
pass_environment = []
```


## Credits

`lspool` is a modified version of [lspmux](https://codeberg.org/p2502/lspmux) by
p2502 and contributors, forked on 2026-12-19. Like the original it is licensed
under the [EUPL-1.2](LICENSE). The [changelog](CHANGELOG.md) lists the changes.
