# Configuration file reference

Raplace reads UTF-8 TOML. The seven top-level settings are `env`, `template`, `value`, `data`, `import`, `command`, and `shell`. Each is optional. Unknown top-level keys and unknown fields in template, import, command, and shell tables are errors. Names under `[value]`, `[data]`, `[import]`, and `[command]` become template variables.

```toml
# raplace.toml
env = [".env", ".env.local"] # Shared dotenv first, local overrides second

[[template]]
root = "template" # Scan this directory for .j2 files
output = "."     # Write directly under the render output directory

[value]
project = "ascii-chat" # Use {{ project }}

[data]
options = "config/options.json" # Parse into structured data

[import]
certificate = "cert/public.pem" # Read the entire file as one string
```

Put top-level assignments such as `env` and `template = []` before any table headers. In TOML, assignments after `[value]` belong to that table until another header begins.

## Config discovery

Raplace starts at the working directory, or at `--root` if provided, and walks upward. The nearest directory containing `raplace.toml` or `.raplace/` becomes the project root. Relative source, config, data, output, and cache paths resolve from that directory. With neither project marker nor an explicit project config selector, reaching the filesystem root is an error.

- With no `.raplace/` directory, the project file is `raplace.toml`.
- In `.raplace/`, `config.toml` is optional and loads first. Fragments can stand alone. An empty `.raplace/` is an error.
- A lone legacy `raplace.toml` next to or inside `.raplace/` triggers a prompt to move it to `.raplace/config.toml`. Answer `y` or `yes` to move it and continue. Blank input, a negative answer, or closed stdin stops the render. If two main candidates exist, move or remove one.

### User and system layers

Raplace loads the selected types in the order **system → user → parent → project**. The spelling order in `--config-types` has no effect. The default is `system,user,project`. Within a layer, it loads `config.toml` first, then the regular lowercase `*.toml` files in the neighboring `config.d/`, in the same keyed-hash order as project fragments. `config.d/` can stand alone. Missing optional files are skipped. A managed `.raplace/` directory also loads its `config.d/` after its other fragments.

1. **System** reads the platform files in the order below.
2. **User** reads `~/.config/raplace/config.toml`, then `~/.raplace/`, then the platform-specific user file.
3. **Parent** reads Raplace project configs in ancestors of the working directory or `--root`, farthest first. When the nearest project is also selected as `project`, its config loads only in that final layer.
4. **Project** reads the nearest discovered project config or the explicit project inputs. Later layers override earlier ones.

| Platform | Platform-specific user file | System files in load order |
| --- | --- | --- |
| Linux | `$XDG_CONFIG_HOME/raplace/config.toml` | `/usr/share/raplace/config.toml`, then `raplace/config.toml` in each `$XDG_CONFIG_DIRS` directory in reverse precedence order (defaults to `/etc/xdg`), then `/etc/raplace/config.toml`, then `/usr/local/etc/raplace/config.toml` |
| macOS | `~/Library/Application Support/raplace/config.toml` | `/Library/Application Support/raplace/config.toml`, then `/etc/raplace/config.toml`, then `/usr/local/etc/raplace/config.toml` |
| Windows | `%APPDATA%/raplace/config.toml` | `%PROGRAMDATA%/raplace/config.toml` |

Raplace looks for absolute paths in the platform variables. Each physical config file is read once at its highest-priority position. Paths inside these files follow the same project-root and home-relative rules as paths in project configs.

Use `raplace render --config-types=system,user` outside a project. When `project` is omitted, relative paths start at the working directory or `--root`. At least one configured value is required. A CLI `--env` file alone does not satisfy that requirement. Both explicit project config selectors require `project`. With `--config-types=project`, Raplace reads only dotenv files named by `--env` and uses the platform shell when the project has no configured shell.

`--config-file` (alias `--config`) selects a file. Selecting `raplace.toml` or a main candidate inside `.raplace/` uses the managed discovery and migration rules there. An ordinary file such as `settings.toml` loads by itself. `--config-dir` selects a directory. A directory named `.raplace` uses the managed rules. An ordinary directory loads its TOML files as fragments with no special main filename. Raplace scans up to six nested directories by default. Set `--config-dir-recur-limit 0` to read only files in the selected directory. Raplace hashes paths relative to the fragment directory, using forward slashes, and skips symlink entries. It parses the collected TOML files in parallel and merges them in the established order. With both flags, the file or its managed group loads before the directory or its group. The same path is loaded once.

Fragments are regular files ending in lowercase `.toml` within the selected recursion limit. Symlinks are skipped. Raplace normalizes each filename to Unicode NFC, sorts by keyed BLAKE3 hash bytes, and breaks hash ties by normalized filename. The key uses the bytes `raplace` and the context `zfogg/raplace deterministic file ordering v1`. Filenames that normalize to the same name are an error.

```sh
raplace --create-config              # Print a starter
raplace --create-config raplace.toml # Write a starter, prompt before overwriting
raplace render --config-dir .raplace
raplace render --config-file settings.toml --config-dir settings
raplace render --config-file '~/.raplace/config.toml'
```

Relative CLI config selectors and relative paths inside TOML start at the project root, even when the config file lives elsewhere. CLI config selectors also accept absolute paths and `~/`.

## `env`

An array of dotenv paths. Defaults to `[".env", ".env.local"]`. An explicit list replaces the default. `env = []` disables config-defined dotenv files.

```toml
# Load these in order. Later assignments to a name win.
env = ["config/shared.env", "config/local.env"]
```

Paths can be project-relative or absolute. A leading `~` in this TOML field is literal. Missing config-defined files are skipped. Repeatable CLI `--env PATH` files are required and load last in command-line order. Unreadable files and malformed dotenv syntax stop the render.

```dotenv
# config/shared.env
profile=release
retries=3
message="first line
second line"
literal='${profile}'
expanded="${profile}/assets"
```

Dotenv assignments become strings, so `retries` is `"3"`. Unquoted and double-quoted values can expand `$NAME` or `${NAME}`. Expansion checks the process environment first, then earlier assignments in the same file. Single quotes preserve the dollar expression. Each file has its own expansion scope. Process environment variables do not automatically become template variables.

## `[[template]]`

An array of source mappings.

| Field | Required | Meaning |
| --- | --- | --- |
| `root` | Yes | Project-relative directory to scan. `"."` scans from the project root. |
| `output` | No | Subdirectory under the CLI destination. Omit it or use `"."` to write directly there. |

```toml
[[template]]
# With --output build/generated, template/native/ascii/options.h.j2
# becomes build/generated/include/ascii/options.h.
root = "template/native"
output = "include"

[[template]]
# template/browser/options.ts.j2 becomes build/generated/web/options.ts.
root = "template/browser"
output = "web"
```

Without `template`, Raplace scans `template/` with no output prefix. Top-level `template = []` gives no mappings when no other config contributes any. Fragments append mappings, so an empty fragment list leaves earlier mappings in place.

Paths cannot be absolute or contain `..`. A missing `root` contributes no files. An existing root must resolve to a directory within the project. Raplace scans regular files ending in lowercase `.j2` recursively and strips that suffix from generated names. It honors repository ignore rules, includes eligible hidden files, and does not follow symlinks during the walk. It skips `.git`, the cache, and a separate destination directory below the source root. Duplicate source or destination mappings and file-versus-directory destination collisions are errors. On Windows, destination collision checks ignore case.

CLI `--output` selects the common destination and defaults to the project root.

### Cache location

The CLI puts its cache under `~/.cache/raplace/` on Unix and `<user temp>/raplace/cache/` on Windows. Raplace hashes the canonical detected project root and output directory to pick a subdirectory. Running from a nested directory reuses the detected project's cache. Linked Git worktrees and different output directories get separate caches.

Pass `--cache-dir DIR` to use an exact cache directory, or `--cache-file FILE` to set the exact uncompressed tar archive path. Raplace warns if the filename lacks a `.tar` extension and continues using the specified path. A named archive keeps its index, lock, and cached command output in the adjacent `FILE.raplace/` directory. Relative CLI paths start at the detected project root. Reserve each explicit directory or file for one project and output pair.

An explicit flag overrides both environment variables. Without a flag, set either `RAPLACE_CACHE_DIR` or `RAPLACE_CACHE_FILE`. Both flags together or both nonempty environment variables without a flag are errors.

The CMake module defaults to `<build>/raplace/`. Set the CMake variable `RAPLACE_CACHE_DIR` or `RAPLACE_CACHE_FILE` to override it. A per-call `CACHE_DIR` or `CACHE_FILE` argument to `raplace_render` or `raplace_add_target` takes precedence over CMake variables, which take precedence over the process environment. Relative CMake cache paths start at the current binary directory.

## `[value]`

Literal template variables. Use TOML strings, booleans, numbers, arrays, inline tables, nested tables, and arrays of tables.

```toml
[value]
project = "ascii-chat"       # {{ project }}
enabled = true               # {% if enabled %}...{% endif %}
port = 8080                  # Integer
ratio = 1.25                 # Floating-point number
limits = [8, 16, 32]         # {% for limit in limits %}...{% endfor %}
build_id = 'a\b'             # Literal string, keeps the backslash
banner = """
First line
Second line
"""                         # Multiline basic string
server = { host = "localhost", port = 8080 } # {{ server.host }}

[value.browser]
theme = "dark"               # {{ browser.theme }}

[[value.palettes]]
name = "standard"
help = "Standard ASCII palette"

[[value.palettes]]
name = "braille"
help = "Braille dots"
```

For JSON null, use a JSON file under `[data]`. In a template, pipe a value into `tojson` for JSON or `tocstruct` for a C initializer. See the [C examples in the guide](guide.md#use-the-same-data-in-c).

## `[data]`

A map from variable names to structured data files. Each value is a project-relative path string. Absolute paths and `..` are rejected. Lowercase `.toml` files are parsed as TOML. Other extensions are parsed as JSON.

```toml
[data]
# A JSON object with "default" gives you {{ palettes.default }}.
palettes = "config/palettes.json"

# A TOML table [primary] with a key name gives you {{ hosts.primary.name }}.
hosts = "config/hosts.toml"
```

Each file becomes one variable with its structure intact. JSON arrays and scalars are valid. A missing or invalid file stops the render. A same-named `[value]` entry is replaced as a whole.

## `[import]`

A map from names to whole-file values or inline Base64. Text imports keep line breaks and the final newline. Import paths are project-relative, with `~/` for paths relative to your home. Absolute paths and `..` are rejected.

### Path string

The short form reads the whole file as UTF-8. It is equivalent to `{ path = "...", encoding = "utf8" }`.

```toml
[import]
# {{ certificate }} is one string containing the whole PEM file.
certificate = "cert/public.pem"
```

### File table

| Field | Required | Meaning |
| --- | --- | --- |
| `path` | Yes | Input file path. |
| `decode` | No | `"base64"` decodes the file first. Omit it to use the original bytes. |
| `encoding` | No | How to interpret the bytes after decoding. Defaults to `"utf8"`. |

```toml
[import]
serial = { path = "config/serial.txt", encoding = "ascii" } # Direct ASCII file
fragment = { path = "~/.raplace/fragment.bin", encoding = "binary" } # Raw bytes
caption = { path = "config/caption.b64", decode = "base64", encoding = "utf8" }
tag = { path = "config/tag.b64", decode = "base64", encoding = "ascii" }
payload = { path = "config/payload.b64", decode = "base64", encoding = "binary" }
```

### Inline Base64 table

| Field | Required | Meaning |
| --- | --- | --- |
| `base64` | Yes | Base64 text as a TOML string. Multiline strings work. |
| `encoding` | No | How to interpret the decoded bytes. Defaults to `"binary"`. |

```toml
[import]
header = { base64 = "AP8=" }                         # Bytes 00 FF
greeting = { base64 = "aGVsbG8=", encoding = "ascii" } # Text "hello"

# The same table form written as a named TOML table, decoding to "café".
[import.label]
base64 = """
Y2Fm
w6k=
"""
encoding = "utf8"
```

Both forms use standard Base64 with padding where required. ASCII whitespace in the encoded text is ignored. Invalid Base64 is an error. Use `path` with optional `decode` for a file, or `base64` for an inline value.

### `encoding` values

| Setting | Imported value |
| --- | --- |
| `"utf8"` | Text. Invalid UTF-8 is an error. |
| `"ascii"` | Text. Bytes above `0x7F` are rejected. |
| `"binary"` | Raw bytes, including NUL and invalid UTF-8. |

Import `encoding` applies to one value. CLI `--encoding=utf8|ascii|binary` applies to template sources and their output. The CLI defaults to UTF-8. ASCII mode validates both sides. A binary import in the final context requires `--encoding=binary` even if no template references it. Use direct substitution such as `{{ payload }}` to preserve the bytes. See the [binary example and GPG round trip](guide.md#when-the-file-is-bytes).

## `[command]`

A map from variable names to subprocess definitions. The child runs from the discovered project root and inherits Raplace's process environment, with PATH selected as described below. When `project` is omitted from `--config-types`, it runs from the working directory or `--root`. Raplace uses UTF-8 stdout as the variable. A failed command stops the render and reports its exit status and stderr. Your loaded configs determine which commands run with your account's permissions.

| Field | Required | Meaning |
| --- | --- | --- |
| `run` | Yes | A shell command string, or an array with an executable followed by its arguments. An array passes arguments directly. |
| `shell` | No | Shell for this command when `run` is a string. It takes precedence over every top-level `shell` setting and the environment default. Accepts the same syntax as the top-level setting. |
| `trim` | No | `true` removes trailing CR and LF from stdout. Defaults to `false`. |
| `cache` | No | `true` reuses stdout until the command definition or its watched inputs change. Defaults to `false`. |
| `watch` | No | An ordered array of gitignore-style path patterns. Used when `cache = true`. Defaults to `[]`. |
| `watch_env` | No | Process environment variable names to include in the cache key. Used when `cache = true`. Defaults to `[]`. |

```toml
[command]
# Produces v1.2.3-4-gabcdef0 or v1.2.3-4-gabcdef0-dirty.
version = { run = ["git", "describe", "--tags", "--long", "--dirty", "--always", "--match", "v[0-9]*"], trim = true }

# Example for POSIX. From .raplace/command.toml, ../ moves to the project root.
source_listing = { run = "ls -l lib", cache = true, watch = ["../lib/**/*.c", "!../lib/**/tmp.c"] }
```

### Command cache overrides

`--refresh-commands` reruns all commands. Use `--refresh-commands=version,revision` to rerun only those names and let the others follow their usual cache rules. Commands with `cache = false` still run without saving results.

`--cached-commands` uses saved results for all commands, even when the definition or watched inputs have changed. Use `--cached-commands=source_listing` to apply this policy to one name and retain normal behavior for the rest. Raplace checks that every requested saved result exists before starting any subprocess.

You can combine the flags only with explicit, disjoint lists. A flag without a list applies to every command, so it conflicts with any use of the other flag. A command cannot both be refreshed and use only its saved result.

### Watch patterns

The base is the directory containing the TOML that defined the winning command. A leading `/` anchors at that directory. Use `../` at the beginning to watch another directory, and `/` as the separator on every platform. For example, in `raplace.toml`, `/dir/*.txt` checks files directly inside `dir/`, `**/*.txt` checks recursively, and `!tmp.json` excludes that basename anywhere below the config directory. Later matching patterns win. A directory rule can watch its descendant files. Raplace does not follow symlink directories during the walk and excludes its own archive, indexes, and lock file from the active cache directory.

For each cached command, Raplace hashes the sorted list of matching paths and records file modification time, creation time when available, and size. A touch, addition, removal, or rename invalidates the result. `--verify-content` also hashes watched regular files. The command definition and resolved executable’s path and bytes are part of the cache key. Use `watch_env = ["BUILD_FLAVOR"]` to include a process variable or `--refresh-commands` to run the commands again. Successful stdout lives in `commands.json`. Keep a cache containing sensitive output in a private directory.

For Git versions, running `git describe` on each render keeps tags, HEAD, and dirty status current across ordinary clones and linked worktrees. A cache watching only `src/` or `lib/` would miss changes to Git metadata and tracked files elsewhere. For a command that reads a CMake configuration, watch the relevant `CMakeCache.txt` or generated input. Use `../build*/**/CMakeCache.txt` from `.raplace/` if your build directories follow that naming convention. Prefer an exact build path when the command only reads one build. Raplace responds to file metadata changes rather than to CMake configure events.

## `shell`

Set the default shell for string commands at the top level of a TOML file. The last `shell` found in config load order wins. A project shell overrides a parent, user, or system shell. A user shell overrides a system shell. A `shell` on the winning `[command]` entry takes precedence over all those defaults. When no config chooses a shell, Raplace uses `SHELL` if set. Otherwise it uses the POSIX account's login shell, falling back to `/bin/sh`, or Windows `COMSPEC`, falling back to `cmd.exe`.

Use a name on PATH or a filesystem path to the executable. An explicit relative path such as `./tools/shell` is relative to the project root. A table accepts `program` and optional `args`. The `run` string is passed as the final argument. When `args` is omitted, Raplace uses `-c`, `-NoProfile -Command` for PowerShell, or `/d /s /c` for Windows `cmd.exe`.

```toml
# A user config can choose the Bash installed on this machine.
shell = "bash"

# An alternate form with an absolute executable path and specific flags.
# shell = { program = "/bin/bash", args = ["--noprofile", "-c"] }

[command]
# Uses the effective top-level shell.
project_name = { run = "printf '%s' ascii-chat" }

# Runs this one command with fish even if the user or system default is Bash.
shell_name = { run = "echo fish", shell = "fish", trim = true }
```

On POSIX, Raplace gets PATH from the account login shell in the system user database before starting a command. It uses the inherited PATH if it cannot get one from the account shell. Choosing a shell in TOML or through `SHELL` changes which shell runs the script. PATH still comes from the account login shell. On Windows, Raplace uses the inherited process PATH. Argument-array commands also use this PATH and execute directly.

## Merge and override rules

1. **TOML file merge.** Later scalars and arrays replace earlier ones. Tables merge recursively. `[[template]]` mappings append. A later definition of a named import, command, or top-level `shell` replaces that whole entry. Each file is validated independently before merging.
2. **Template values.** From lowest to highest precedence, values come from `[value]`, `[data]`, `[import]`, `[command]`, the files in `env`, then CLI `--env` files. At this stage a name replaces the whole variable, including a nested object or binary value.

```toml
# .raplace/config.toml
[import]
payload = { path = "packet.bin", encoding = "binary" }
```

```toml
# .raplace/local.toml
[import]
# Replace both the input and encoding. payload is now the text "hi".
payload = { base64 = "aGk=", encoding = "ascii" }
```

The CLI accepts `--jobs`, `--cache-dir`, `--cache-file`, `--output`, and `--encoding` for the whole render. Set the default worker count for config parsing and rendering in the process environment with `RAPLACE_JOBS` or pass `--jobs` for one invocation.
