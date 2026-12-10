# Raplace

I wanted to add a palette to ascii-chat and write down what it does once. The CLI needed to know what values the flag accepted. The browser needed the same list, and it needed the help text for its tooltips. CMake was already filling in values in C headers, which worked fine until I wanted those values in TypeScript too. Then there were config files, docs, and the occasional public key or certificate I wanted to pull in whole, line breaks and all.

At first I figured I'd template CMake too. Then I thought, why make the build system wait for somebody to generate the build system? CMake can open a fresh clone, configure the project, and run the same generator I use from my terminal. The option data can live in one place, and the CLI, WASM, and browser can each get it in a form they can actually use.

That's Raplace. The name is basically “replace,” which is what I wanted to do before I started asking for loops, conditionals, and an on-disk tarball.

The [Raplace guide](docs/guide.md) walks through the first render, binary imports, a GPG round trip, and the Git and CMake setup.

The [configuration file reference](docs/config-file-reference.md) covers every TOML key, its default, and how it merges with other files.

The [template language reference](docs/template-language-reference.md) covers MiniJinja syntax, Raplace's custom filters, and how the three encoding modes affect templates.

## Command-line quick reference

| Command | What it does |
| --- | --- |
| `raplace render` | Generate new or stale files. Raplace can find the project config from a subdirectory. |
| `raplace --create-config [FILE]` | Print a starter config to stdout, or write it to `FILE` and ask before overwriting. A relative file path starts at `--root`, which defaults to your current directory. |
| `raplace cmake [--file FILE]` | Print the embedded CMake module to stdout, or write it to `FILE`. |
| `raplace hook [--install]` | Print the Git hook script, or install hooks for commits, checkouts, merges, and rewrites. If you already have a hook, add the printed render command to it yourself. |
| `raplace help [COMMAND]` | Show command help. `-h` and `--help` also work. |
| `raplace --version` | Print the Raplace version. Short form `-V`. |

| Render option | When to use it |
| --- | --- |
| `--root DIR` | Start project discovery in another directory. Defaults to the working directory. |
| `--config-file FILE` | Select a TOML config explicitly. `--config` is an alias. |
| `--config-dir DIR` | Load TOML from a config directory. Project discovery defaults to `.raplace/`. Can be combined with `--config-file`. |
| `--config-dir-recur-limit N` | Scan up to N nested config directories. Defaults to 6. Use 0 for files in the config directory itself. |
| `--config-types TYPES` | Select comma-separated config types. Defaults to `system,user,project`. Add `parent` to load ancestor configs. |
| `--env FILE` | Add a dotenv override after the configured files. Repeat it to add more layers. |
| `--output DIR` | Write generated files under this directory. Relative paths start at the project root, which is also the default output directory. |
| `--verify-content` | Compare file bytes even when timestamps match. |
| `--refresh-commands [NAMES]` | Rerun all commands or just the named comma-separated command variables. |
| `--cached-commands [NAMES]` | Read saved stdout for all commands or the listed names. A missing result is an error. |
| `--check` | Report stale, missing, or obsolete generated files. |
| `--allow-overwrite` | Replace files the render cache does not own. |
| `--manifest FILE` | Write the known input and output paths as JSON. |
| `--cache-dir DIR` | Keep the archive and its state in this directory. `RAPLACE_CACHE_DIR` supplies the directory when neither cache flag is given. |
| `--cache-file FILE` | Use this exact tar archive path and keep state in the adjacent `FILE.raplace/` directory. `RAPLACE_CACHE_FILE` supplies the path when neither cache flag is given. |
| `--encoding utf8` | Render UTF-8 source and output. This is the default. |
| `--encoding ascii` | Reject non-ASCII bytes in sources and generated files. |
| `--encoding binary` | Render raw bytes and binary imports, including NULs. |
| `--jobs N` | Set the TOML parsing and rendering worker count for this run. Otherwise Raplace reads `RAPLACE_JOBS` or uses the available logical CPUs. |

When you print or install a hook, it carries over your render options. `--root` selects the Git checkout to install into. Pick the examples that match your checkout and config layout.

```sh
# Print a starter config to see what goes into it.
raplace --create-config

# Write the starter to a file. Raplace asks before overwriting it.
raplace --create-config raplace.toml

# Generate the files configured by this project.
raplace render

# Start from another checkout without changing directories.
raplace render --root ../ascii-chat

# Read settings.toml first, then the fragments in config/preview/.
raplace render --config-file settings.toml --config-dir config/preview

# Apply preview settings after the normal dotenv layers.
raplace render --env .env.preview --env .env.machine

# Keep generated files and the cache together for a debug build.
raplace render --output build-debug/generated --cache-dir build-debug/raplace

# Use four workers and require ASCII output in a separate build.
raplace render --jobs 4 --encoding ascii --output build-ascii/generated --cache-dir build-ascii/raplace

# Set the default worker count for all Raplace runs from this shell.
export RAPLACE_JOBS=4

# Assemble binary output in its own build directory.
raplace render --encoding binary --output build-binary/generated --cache-dir build-binary/raplace

# Render a scratch directory using only user and system config.
raplace render --config-types=system,user --root ./scratch

# Use only repository config and a release dotenv file you select.
raplace render --config-types=project --env release.env

# Include any parent configs before the nearest project config.
raplace render --config-types=system,user,parent,project

# Refresh one generated value and keep using the saved result for another.
raplace render --refresh-commands=version --cached-commands=source_listing

# Inspect the CMake module on stdout.
raplace cmake

# Export the CMake module into the project.
raplace cmake --file cmake/Raplace.cmake

# Inspect the hook script before installing it.
raplace hook

# Install the hooks with the debug build's output and cache paths.
raplace hook --install --output build-debug/generated --cache-dir build-debug/raplace

# Look up the render flags.
raplace help render

# Check the installed version.
raplace --version
```

If your repos share Bash scripts, put `shell = "bash"` at the top of your user config, such as `~/.config/raplace/config.toml`. That way each machine can find its own Bash without committing a machine-specific path to the repo. On Windows you can use the full path to Git Bash in your user config if it lives outside PATH. Projects can still set a default shell, and a `shell` on an individual command always takes precedence. [Shell settings and precedence](docs/config-file-reference.md#shell)

## Try it with two palettes

```sh
cargo install --git https://github.com/zfogg/raplace --locked
```

Put this in `raplace.toml` and drop a public certificate at `cert/public.pem`. The help strings here are the kind of thing I'd want to share between a flag and a tooltip.

```toml
env = [".env", ".env.local"]

[[template]]
root = "template"
output = "."

[value]
project = "ascii-chat"
palettes = [
  { name = "standard", help = "Standard ASCII palette" },
  { name = "braille", help = "Braille dots (UTF-8)" },
]

[import]
certificate = "cert/public.pem"

```

`template/options.ts.j2` becomes `options.ts` when you run `raplace render`.

```jinja
{% set title = project ~ " palettes" %}
export const title = {{ title | tojson }};
export const palettes = {
{% for palette in palettes %}
  {{ palette.name | tojson }}: {{ palette.help | tojson }},
{% endfor %}
};
{% if certificate %}
export const certificate = {{ certificate | tojson }};
{% endif %}

```

Raplace uses [MiniJinja](https://github.com/mitsuhiko/minijinja), so the template can do a little work on its way to becoming a file. Point more `[[template]]` entries at other directories to generate headers, styles, docs, or whatever else needs those values. You can load a JSON or TOML file as structured data under `[data]`. `[import]` can read text or raw bytes from files and decode Base64 from either a file or an inline TOML value. Choose the render encoding with `--encoding=utf8`, `--encoding=ascii`, or `--encoding=binary`.

The imported PEM is one string. `certificate | tojson` adds the quotes and escapes its line breaks so the generated TypeScript contains a valid string literal. For C output, `tocstruct` generates [designated initializers](docs/guide.md#use-the-same-data-in-c).

Commit `.env` for values everybody shares and ignore `.env.local` for your own overrides. Raplace loads the TOML value sources, then applies dotenv files in order. Add `--env path/to/file` for an extra override at the end. Those files can have quoted multiline strings, too.

Use [`[command]`](docs/config-file-reference.md#command) when a value comes from a subprocess, like a version from `git describe`. Add `cache = true` and `watch` patterns to reuse its output until the watched inputs change.

Sometimes the same string has to go into a Bash argument, a Vim command, or a C string. They all have their own ideas about backslashes. Give `escape` the replacements the destination expects. `unescape` reads the same map in reverse, with the longest match winning.

```jinja
{% set rules = {"\\": "\\\\", "\n": "\\n", '"': '\\"'} %}
"{{ certificate | escape(rules) }}"
{{ unescape("first\\nsecond", rules) }}

```

Once `raplace.toml` starts getting crowded, make a `.raplace/` directory. I can keep palette values in `palette.toml`, help strings in `help.toml`, and give the project’s main config a home at `.raplace/config.toml`. Raplace reads the project's main config before its fragments. In an ordinary project directory it’s called `raplace.toml`. Inside `.raplace/` it’s called `config.toml`. System and user configs load before project config. Opt-in parent configs load between user and project configs.

If you create `.raplace/` alongside `raplace.toml`, Raplace offers to move the main file into `.raplace/config.toml`. A `raplace.toml` already inside `.raplace/` gets the same offer. Type `y` and press Enter to move it and keep going. Enter on its own, `n`, or closed stdin stops the run. If two files could be the main config, move or remove one before running again.

The remaining `.toml` files are sorted by a keyed BLAKE3 hash of their names relative to the config directory, such as `options/palette.toml`. Raplace derives the key from the ASCII bytes `raplace` and a fixed context string. It normalizes names to Unicode NFC and breaks hash ties by normalized filename. Tables merge, later values win, and `[[template]]` entries accumulate. Paths inside every file are relative to the project root.

Use `raplace render --config-file raplace.toml` or `raplace render --config-dir .raplace/` to choose your inputs explicitly. Pass both to load the file before the directory. `raplace --create-config` prints a starter to stdout. `raplace --create-config raplace.toml` writes it and asks `[y/N]` if the file already exists.

Run `raplace render` from any subdirectory. Raplace walks up to the nearest project config. Use `raplace render --config-types=system,user` to work with user and system config only. The [configuration reference](docs/config-file-reference.md#user-and-system-layers) lists platform paths and `config.d/` rules.

## Let the build and Git run it

If you have `template/config.h.j2`, export the embedded CMake module with `raplace cmake --file cmake/Raplace.cmake` and wire it up like this in CMake 3.20 or later.

```cmake
include(cmake/Raplace.cmake)
raplace_add_target(templates
  CACHE_DIR "${CMAKE_BINARY_DIR}/raplace/cmake"
  OUTPUTS config.h)
add_executable(app main.c)
add_dependencies(app templates)
target_include_directories(app PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/generated")

```

CMake renders it at configure time and refreshes it before the targets that need it build. List the generated files those targets depend on in `OUTPUTS`. When the bytes come out the same, Raplace leaves the file alone, so Ninja has no reason to rebuild everything that includes it.

Run `raplace hook --install` to refresh generated files on commit, checkout, merge, and rewrite. The hooks leave staging up to you. If you already have hooks, `raplace hook` prints the script so you can borrow the render command. To have Git and CMake update the same files, point them at the same output and cache directories. Use an explicit `CACHE_DIR` in CMake when sharing its cache with a hook. Use `raplace hook --install --check-staged` to check tracked snapshots from the Git index.

## The tarball is because of Windows

Opening thousands of little files on NTFS gets old. I wanted to pay for opening the templates once, then get back to editing and building. The first run writes an index and an uncompressed tarball. After that, Raplace checks file metadata and opens the templates that changed. It appends their new contents to the tarball and reads the byte ranges it needs for the current render. It compacts the archive when templates are removed or old versions pile up. Raplace uses every available logical CPU by default. Set `RAPLACE_JOBS` to a positive worker count if you want to give the rest of your build some room. `--jobs` overrides it for a single invocation.

The CLI defaults to `~/.cache/raplace/` on Unix and `<user temp>/raplace/cache/` on Windows, with a separate cache for each detected project root and output directory. Linked Git worktrees get separate caches. CMake puts each source and output pair in its own cache under `<build>/raplace/`. See [cache settings](docs/config-file-reference.md#cache-location) for relative paths and override precedence.

Raplace keeps the archive reads in disk order, then sorts the render queue with the same function it uses for config fragments. Templates use repository-relative paths with `/` separators as their hash input. The queue order is repeatable across machines. Workers finish whenever they’re done.

Use `--verify-content` after restoring cached artifacts or files that may have kept their timestamps.

In one Windows run with 1,600 little templates, the debug binary took 1.96 seconds on the first run, 0.14 seconds on a warm run, and 0.17 seconds after editing one template. That edit added 1 KiB to the tarball. That's the workflow I wanted. Change a line, hit build, get back to what I was doing.

## Benchmarks

On a Ryzen 7 5800X under Arch WSL, Raplace rendered **512 text files in 168 ms** in ASCII mode and **512 raw binary files in 124 ms** in binary mode. Each file used different, seeded input data and ran a 48-row loop with nested conditionals and a file import. Every timed output matched the expected SHA-256 digest.

| Engine | ASCII-compatible text | Raw binary |
| --- | ---: | ---: |
| Raplace `--encoding=ascii` | **167.5 ms** | — |
| Raplace `--encoding=utf8` | 180.5 ms | — |
| Raplace `--encoding=binary` | 207.0 ms | **123.5 ms** |
| [CMake](https://github.com/Kitware/CMake) 4.4.5 | 320.3 ms | — |
| [Mustach](https://github.com/paul-chambers/mustach) 1.2.2 | 437.1 ms | — |
| [Tera CLI](https://github.com/chevdor/tera-cli) 0.5.1 | 637.8 ms | — |
| [Jinja2](https://github.com/pallets/jinja) 3.1.6 | 808.8 ms | — |
| [MiniJinja CLI](https://github.com/mitsuhiko/minijinja/tree/main/minijinja-cli) 2.24.0 | 827.5 ms | — |
| [gomplate](https://github.com/hairyhenderson/gomplate) 5.3.1 | 1,262.8 ms | 653.6 ms |

Times are medians of seven rounds after one warmup, with 16 logical CPUs available. The harness shuffles engine order each round. It starts each timed run with an empty output directory and measures input reads, rendering, and writing the files. Raplace reuses its warm source archive. Fixture creation and output verification happen outside the timed section. CMake, Jinja2, and gomplate get 16 parallel batches, while the single-template CLIs get up to 16 parallel processes. Mustach was built with `-O3`. The dashes mark combinations outside the measured workload.

The [benchmark script](scripts/benchmark.py) also works as a fixture generator. `generate --help` lists seven template languages, file counts, row counts, payload sizes, encodings, and seeds. Install the named CLIs on `PATH` and install Jinja2 into the Python environment running the script.

```sh
cargo build --release --locked
python scripts/benchmark.py generate /tmp/raplace-text --template-language=all
python scripts/benchmark.py run /tmp/raplace-text --raplace "$PWD/target/release/raplace" --jobs 16 --rounds 7
python scripts/benchmark.py generate /tmp/raplace-raw --template-language=all --corpus=binary
python scripts/benchmark.py run /tmp/raplace-raw --raplace "$PWD/target/release/raplace" --jobs 16 --rounds 7
```

## Tests

`cargo test --locked` covers rendering, Git hooks, and incremental CMake/Ninja builds. The escaping tests exercise real Bash, Zsh, Fish, Vim, Neovim, and GNU `getopt`. On Linux, set `RAPLACE_REQUIRE_TOOLS=1` to require the external tools. The argument tests also exercise a generic Rust CLI parser.

Run the opt-in rendering benchmark with `cargo test --release --locked --test stress -- --ignored --nocapture`. It reports median CLI render times with one worker and with all available logical CPUs, then runs a larger workload with one fewer worker. It requires at least two logical CPUs. To watch system-wide usage per logical CPU on Windows, run `typeperf '\Processor Information(*)\% Processor Time' -si 1` in a second terminal and look at the samples between `Stress start` and `Stress end`.
