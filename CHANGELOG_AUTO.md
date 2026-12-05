# Automatic UX changelog

One entry per UI/UX cycle: what changed, why it improves the experience, and
whether it breaks anything.

## Headless `run` finally talks back

**Changed**

- `yopes run "<task>"` prints the agent's final reply on stdout. Before this,
  a headless run printed nothing at all: the interface never draws without a
  terminal, so scripts and CI got an exit code and silence.
- `yopes run --json "<task>"` prints one object instead:
  `{ok, reply, error, model, provider, session, usage}`. `usage` is `null` when
  the provider reported no tokens.
- The output is plain text: no ANSI, no terminal bell. Pings (bell + Windows
  toast) are switched off for headless runs, so the byte stream a pipe reads is
  exactly the reply — `yopes run "..." | head` and `--json | jq .reply` both work.
- A provider failure still exits `1` and explains itself on **stderr**, so
  stdout stays parseable whether or not the run succeeded.
- `run --help` and the README's command table now say where the reply goes.

**Why**

The non-TUI half of the CLI was the only surface with no output: `yopes run`
existed for scripts, yet a script had nothing to read. Reply-on-stdout keeps the
common case trivial, and `--json` adds machine fields (model, session path,
token usage) without a second flag for humans.

**Breaking**

No. Nothing printed before, so adding output cannot break a caller; `--json` is
additive.

**Skipped on purpose**

`--quiet`: the default already prints only the reply, so a flag that silences
the rest would silence everything. Add it when `run` grows progress chatter on
stderr.
