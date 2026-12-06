# Raplace

Raplace generates source, configuration, and documentation from shared values.
It uses Rust and [MiniJinja](https://github.com/mitsuhiko/minijinja) to render
templates in parallel.

## Install

```sh
cargo install --git https://github.com/zfogg/raplace --locked
```

## Set up a project

Create `raplace.toml` in your project root.

```toml
env = [".env", ".env.local"]

[[template]]
root = "template"
output = "."

[value]
project = "Example"
enabled = true

[import]
certificate = "cert/public.pem"

[data]
option = "config/option.json"
```

A file such as `template/config.ts.j2` generates `config.ts`. Add more
`[[template]]` entries to assemble templates from across a repository. Raplace
honors Git ignore rules when discovering templates. Keep the template source
and generated output as separate paths, and put ignored generated files outside
version control when they depend on local values.

Raplace loads `[value]`, then structured JSON or TOML under `[data]`, then
UTF-8 text under `[import]`. Text imports retain newlines and can contain large
PEM files. Dotenv files override these values in list order, followed by
additional files supplied with `--env`. Configured dotenv files are optional;
explicit `--env` paths are required. Dotenv supports quoted multiline strings
and supplies string values. Commit shared values and ignore local overrides.

```jinja
{% set title = project ~ " configuration" %}
export const title = {{ title | tojson }};
{% if enabled %}
export const certificate = {{ certificate | tojson }};
{% endif %}
{% for item in option.items %}
export const {{ item.name }} = {{ item.value | tojson }};
{% endfor %}
```

```sh
raplace render
raplace render --output build/generated --cache build/raplace/development --env .env.development
```

## Escape and unescape

Use `escape(text, replacements)` and `unescape(text, replacements)`, or pipe
values into the same functions as filters. Supply the original sequence as a
map key and its escaped representation as the value.

```jinja
{% set rules = {"\\": "\\\\", "\n": "\\n", '"': '\\"'} %}
"{{ certificate | escape(rules) }}"
{{ unescape("first\\nsecond", rules) }}
```

The longest matching input wins, replacement output is emitted once, and
unmatched text is preserved. Unescape reverses the map and rejects empty or
duplicate encoded sequences. To round-trip literal escape markers, include
the marker itself in the map. When generating a shell argument or editor
expression, supply any surrounding quotes required by that language.

## Git hooks

```sh
raplace hook --install
```

This installs pre-commit, post-checkout, post-merge and post-rewrite hooks in
Git's effective hooks directory. Hooks update working files and leave the Git
index alone. For an existing hook, run `raplace hook` and add its render
command to the existing script.

## CMake

Export the embedded module with `raplace cmake --file cmake/Raplace.cmake`,
or print it with `raplace cmake`. CMake 3.20 or later is required.

```cmake
include(cmake/Raplace.cmake)
raplace_add_target(templates
  CACHE_DIR "${CMAKE_BINARY_DIR}/raplace/cmake"
  OUTPUTS config.h)
add_executable(app main.c)
add_dependencies(app templates)
target_include_directories(app PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/generated")
```

CMake renders once at configure time and refreshes before dependent targets
build. Declare generated files that CMake consumes in `OUTPUTS`. New template
files are discovered on the next build. If a new generated source needs a new
entry in the CMake target, declare that source in CMake as well.

When Git hooks and CMake generate the same files, install the hook with the
same output and cache paths. For the CMake example above, run
`raplace hook --install --output build/generated --cache build/raplace/cmake`
from the project root.

## Incremental cache

The default cache lives in `build/raplace/`. CMake uses `${CMAKE_BINARY_DIR}/raplace`.
An index tracks source timestamps, output timestamps, and byte offsets in an
uncompressed tar. Warm runs discover paths and check metadata. They open only
new or modified template files, append changed contents, and retrieve the
required archived payloads. Removal or accumulated obsolete entries triggers a
compaction using cached contents. During compaction, the next tar is published
through an atomic index replacement. Raplace serializes access per cache and
retains timestamps for byte-identical output. Use one cache per source/output
pair and `--jobs` to set a CPU budget.

Normal source edits must update file timestamps. Remove the cache directory
when restoring file contents and preserving original timestamps on Windows.

## Tests

Run `cargo test --locked` for the renderer, Git hooks and CMake/Ninja fixture.
Escape tests use available shells and editors. On Linux, set
`RAPLACE_REQUIRE_TOOLS=1` to require Bash, Zsh, Fish, Vim, Neovim and a C
compiler. With a recursive checkout of libflags, set
`RAPLACE_LIBFLAGS_SOURCE=/path/to/libflags` to compile the actual libflags
parser fixture and exercise the ascii-chat argument forms.
