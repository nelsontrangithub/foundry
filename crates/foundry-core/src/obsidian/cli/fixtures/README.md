# Obsidian CLI fixtures

Output captured from Obsidian 1.15.1 against a throwaway scratch vault
(never a real vault). Every command ran as
`: | obsidian vault=<id> <command> …` with the working directory set to the
vault root; `vault=` comes first because the CLI ignores it after the command
name and falls back to the active vault. Paths and vault ids are scrubbed
(`/Users/me`, `0123456789abcdef`). Each file is stdout; stderr was empty for
every command.

| File | Command | Exit |
|------|---------|------|
| `help.txt` | `help` | 0 |
| `version.txt` | `version` | 0 |
| `search.json` | `search query=Idea format=json` | 0 |
| `search_context.json` | `search:context query=Idea format=json` | 0 |
| `search_context_name_match.json` | `search:context query=Idea2 format=json` (after the rename and move below; `Idea2.md` matches by name only, so its `matches` is empty) | 0 |
| `search_no_matches.txt` | `search:context query=zzqxnomatch format=json` (`search … format=json` prints the same) | 0 |
| `daily_path.txt` | `daily:path` | 0 |
| `daily_append.txt` | `daily:append content="fixture line"` (the daily note did not exist yet) | 0 |
| `append.txt` | `append path=Home.md content=fixture` | 0 |
| `rename.txt` | `rename path=Projects/Idea.md name=Idea2` | 0 |
| `move.txt` | `move path=Projects/Idea2.md to=assets` | 0 |
| `error_missing_file.txt` | `open path=nope.md` | 0 |
| `error_unknown_vault.txt` | `vault=nonexistent search query=x` | 0 |
| `rename_dotted_stem.txt` | `rename path=Projects/Idea.md name=Idea.v2` (the note is left with no extension) | 0 |
| `rename_with_extension.txt` | `rename path=Projects/Idea.md name=Idea.v2.md` (`[[Idea]]` in `Home.md` became `[[Idea.v2]]`) | 0 |
| `move_dotted_folder.txt` | `move path=Projects/Idea.md to=v2.0` (the folder `v2.0` existed) | 0 |
| `move_full_path.txt` | `move path=Projects/Idea.md to=v2.0/Idea.md` | 0 |
| `move_root_name.txt` | `move path=v2.0/Idea.md to=Idea.md` (the note lands at the vault root) | 0 |

The last five were captured later against the same scratch vault, with each
command starting from the path it names and a folder `v2.0` present for the
moves; `move_root_name.txt` ran right after `move_full_path.txt`.

Notes:
- Errors arrive on stdout with exit 0. A missing file starts with `Error:`;
  an unknown vault prints `Vault not found.` with no prefix.
- An empty search prints `No matches found.` as plain text, even with
  `format=json`.
- `search:context` line numbers are 1-based.
- `rename` and `move` print the old and new vault-relative paths; with
  "Automatically update internal links" on, `[[Idea]]` in `Home.md` became
  `[[Idea2]]`.
- `rename` adds the note's extension only when `name=` has no dot:
  `name=Idea.v2` drops `.md`, `name=Idea.v2.md` keeps it.
- `move` takes a `to=` holding a dot as the destination file path, so moving
  into the folder `v2.0` by its name fails with
  `Error: Destination file already exists!`; the full destination
  `to=v2.0/Idea.md` works, and the vault root is the bare file name
  `to=Idea.md`. An empty `to=` prints
  `Error: Missing required parameter: to` (exit 0).
- Output arrived both with stdin closed right after spawn and with stdin
  at `/dev/null`.
