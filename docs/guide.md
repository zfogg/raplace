# From one variable to a whole repo

This started with a palette flag. The CLI had a list of palette names and a few lines explaining what they did. The browser needed those same names in a dropdown and the same explanations in tooltips. CMake could fill in a C header, but that still left me copying the values into TypeScript. Then I wanted to share the same trick with WASM, config files, and docs. Once I had a certificate with line breaks that actually mattered, a pile of little search-and-replace scripts stopped looking like a good investment.

I also wanted a fresh clone to configure in CMake. So CMake stays readable as-is. It runs the same Raplace command I run at the terminal, and both get their values from the same files.

## Start with one file

Install the release build and make a starter config in the root of an existing repo.

```sh
cargo install --git https://github.com/zfogg/raplace --locked
raplace --version
raplace --create-config                 # Print a starter
raplace --create-config raplace.toml    # Write one, with a [y/N] prompt before overwrite
mkdir -p template
```

For this example, use the following `raplace.toml`.

```toml
env = [".env", ".env.local"]

[[template]]
root = "template"
output = "."

[value]
project = "ascii-chat"
default_palette = "standard"
palettes = [
  { name = "standard", help = "Standard ASCII palette" },
  { name = "braille", help = "Braille dots (UTF-8)" },
]
```

Save this as `template/options.ts.j2`. Raplace finds `.j2` files below the template roots, keeps their relative directory structure, and drops the `.j2` suffix when writing them. Add more `[[template]]` entries as you grow into separate source and output trees.

```jinja
{% set title = project ~ " palettes" %}
export const title = {{ title | tojson }};
export const defaultPalette = {{ default_palette | tojson }};
export const palettes = {
{% for palette in palettes %}
  {{ palette.name | tojson }}: {{ palette.help | tojson }},
{% endfor %}
};
{% if default_palette == "braille" %}
export const unicodePalette = true;
{% endif %}
```

```sh
raplace render                           # Writes options.ts
raplace render --output build/generated --cache-dir build/raplace/generated
raplace render --root ~/src/my-project
```

I keep values that belong to the repo in `.env` and my own values in `.env.local`, which I ignore in Git. The latter comes after the former. An extra dotenv file on the command line comes after both.

```sh
printf '%s\n' 'default_palette=braille' > .env.local
raplace render
raplace render --env .env.preview --env .env.workstation
```

The TypeScript example uses `tojson` because that's the quoting those strings need. For a different destination, give `escape` the characters or sequences you want to replace. `unescape` applies the same map in reverse. Both can be used as filters or functions.

```jinja
{% set rules = {"\\": "\\\\", "\n": "\\n", '"': '\\"'} %}
{{ project | escape(rules) }}
{{ unescape("first\\nsecond", rules) }}
```

## Use the same data in C

For C, I keep the struct declaration in the template and let `tocstruct` fill in the data. A map turns into a C99 designated initializer. Nested maps initialize nested structs, and lists initialize arrays. This example gives both fields the same string so you can see what the declaration changes.

```jinja
{% set options = {"name": "braille", "label": "braille"} %}
struct palette {
    const char *name;
    char label[16];
};

static struct palette defaults = {{ options | tocstruct }};
```

That expands to `static struct palette defaults = { .label = "braille", .name = "braille" };`. The compiler matches each designator to the field's declared type. `name` points at a string literal with static storage duration. `label` gets a copy of the bytes inside the struct, so you can change its contents when the struct is writable. Its capacity needs to cover the text in bytes plus one for `\0`. An exact fit can leave off the terminator in C, and some compilers warn about it. If the text may be just as long as the array, you can check the capacity at compile time. [C array initialization](https://en.cppreference.com/c/language/array_initialization)

```jinja
/* C11 */
_Static_assert(sizeof defaults.label >= sizeof({{ options.label | tocstruct }}),
               "palette label needs a terminating NUL");
```

For a writable `char *` that owns its storage, allocate a copy at runtime and free it when you're done. `strlen` is for NUL-terminated text. For binary data or text with embedded NULs, use the actual byte count. A plain `char *` declaration can accept a string literal in C, but writing through that pointer is undefined behavior. [CERT C on string literals](https://cmu-sei.github.io/secure-coding-standards/sei-cert-c-coding-standard/rules/characters-and-strings-str/str30-c/)

```c
#include <stdlib.h>
#include <string.h>

static char *copy_name(const struct palette *config) {
    size_t size = strlen(config->name) + 1;
    char *copy = malloc(size);
    if (copy != NULL) {
        memcpy(copy, config->name, size);
    }
    return copy;  /* Caller checks for NULL and frees the copy. */
}
```

`tocstruct` emits the initializer without a type. For an expression inside a function, put a C type in front of it to make a compound literal, as in `(struct palette){{ options | tocstruct }}`. Pass `buffers={"label": 16}` to check the space for the NUL before C compilation. For intentional byte arrays, add `nonstring=["label"]` to generate explicit byte elements. [Template language reference](template-language-reference.md#what-raplace-adds)

Strings emit C string literals with non-ASCII UTF-8 bytes escaped. Booleans emit `1` or `0`, and `none` emits `0`, which also works for null pointer fields. Use numeric lists for byte arrays whose contents or lengths you want to spell out explicitly. Member names must be ASCII C identifiers. Raplace rejects missing values, non-finite numbers, and integers outside the signed and unsigned 64-bit ranges. The C compiler checks the declared fields and any conversions to their destination types.

## Give the variables somewhere to live

As soon as I'm scrolling past palettes to find a help string, I make a `.raplace/` directory. Run `raplace render` after making it, and Raplace will ask whether to move the old `raplace.toml` to `.raplace/config.toml`. Type `y` and press Enter to move it and keep going. Enter by itself or `n` stops the run. If both possible main files already exist, move or delete one. A `raplace.toml` inside `.raplace/` gets the same migration prompt.

Keep the main file small and put related values in files like `palette.toml` and `help.toml`. The main file loads first. Raplace sorts the remaining top-level TOML files by a keyed BLAKE3 hash of their names, so the order is repeatable. Later values win, tables merge, and template roots accumulate. Each named import is replaced as a unit.

```sh
raplace render --config-dir .raplace
raplace render --config-file settings.toml
raplace render --config-file settings.toml --config-dir config
raplace render --config-file '~/.raplace/config.toml'
```

Paths in configs are relative to the project root. An import path beginning with `~/` is relative to your home directory. Raplace loads system, user, and project configs in that order by default. With `--config-types=system,user,parent,project`, ancestors load between user and project configs. The [config reference lists the paths for each platform](config-file-reference.md#user-and-system-layers).

Some values are already in the right file. Point `[data]` at JSON or TOML to use its structure in a loop or lookup. Point `[import]` at a public certificate to get all of its text, including its final newline. The dotenv layers apply after these values.

```toml
[data]
options = "config/options.json"

[import]
certificate = "cert/public.pem"
serial = { path = "config/serial.txt", encoding = "ascii" }
```

## When the file is bytes

Most of my templates are UTF-8. If a consumer expects strict ASCII, I can ask Raplace to check both the source and the finished file. A binary file needs the same sort of substitution but has bytes a UTF-8 decoder can't read. In binary mode, Raplace preserves those bytes, along with NULs and line endings.

```sh
raplace render --encoding=utf8    # Also the default
raplace render --encoding=ascii
raplace render --encoding=binary
```

I use a file for a long fragment or one I already have on disk. For a handful of bytes, Base64 is easy to keep right where the value is declared. If the file already contains Base64, add `decode = "base64"` to its import. Raplace ignores ASCII whitespace in either form, so the Base64 can span several lines. Use standard Base64 with padding where required.

The import's `encoding` tells Raplace how to treat the decoded bytes. Use `ascii` or `utf8` for text, or `binary` to preserve raw bytes. File imports default to `utf8`. Inline Base64 defaults to `binary`. To render a binary import, pass `--encoding=binary` to the render command as well.

```toml
[import]
serial = { path = "serial.b64", decode = "base64", encoding = "ascii" }
caption = { path = "caption.b64", decode = "base64", encoding = "utf8" }
payload = { path = "packet.b64", decode = "base64", encoding = "binary" }
greeting = { base64 = "aGVsbG8=", encoding = "ascii" }
```

In an **empty scratch project**, try this as `raplace.toml`.

```toml
[import]
fragment = { path = "middle.bin", encoding = "binary" }
tail = { base64 = "AP8=" }
```

```sh
mkdir -p template
python -c 'from pathlib import Path; Path("middle.bin").write_bytes(b"\xaa\x00"); Path("template/packet.bin.j2").write_bytes(b"\xfe{{ fragment }}{{ tail }}\r\n")'
raplace render --encoding=binary
python -c 'from pathlib import Path; assert Path("packet.bin").read_bytes() == bytes.fromhex("fe aa 00 00 ff 0d 0a")'
```

The template still has Jinja tags. If you have literal bytes that happen to spell `{{`, `{%`, or `{#`, wrap the surrounding literal region in `{% raw %}` and `{% endraw %}`. If the region itself contains `{% endraw %}`, bring it in as a binary import. Direct substitution preserves incoming bytes. String length and slicing in binary mode work on bytes.

### Put a key back together

The reason I wanted byte imports was to be able to keep one piece of a file on my machine and assemble the rest when I need it. For a GPG secret-key export, set up `~/.raplace/config.toml` with the pieces followed by your template roots as usual. One piece can live in a binary file and another can be Base64 in the private TOML.

```toml
[import]
fragment = { path = "~/.raplace/key-fragment.bin", encoding = "binary" }
# Put an actual Base64-encoded fragment here if the key has a second gap.
# other_fragment = { base64 = "..." }
```

Put `{{ fragment }}` at the gap in `template/key.bin.j2`, between the literal bytes on either side. For real key material, keep the fragments and generated export in a private directory outside Git. Base64 is an encoding you can decode. Treat a TOML file containing it the same way you'd treat the original fragment. The Raplace tarball contains template sources, so keep that cache private too when the templates hold pieces of a key.

Here's what the commands look like for a disposable key when the scratch project and isolated GPG home are already set up.

```sh
raplace render --encoding=binary --config-file '~/.raplace/config.toml' \
  --output "$scratch/generated" --cache-dir "$scratch/cache"
gpg --homedir "$scratch/gnupg" --import "$scratch/generated/key.bin"
gpg --homedir "$scratch/gnupg" --detach-sign "$scratch/message"
gpg --homedir "$scratch/gnupg" --verify "$scratch/message.sig" "$scratch/message"
```

To run the complete example from a Raplace checkout, use the opt-in test. It creates isolated GPG homes, generates a disposable Ed25519 key, tests both kinds of import, checks every reassembled byte, and then imports the key and signs and verifies a message. Keep `gpg` and `gpgconf` on your PATH.

```sh
cargo test --locked --test encoding -- --ignored --nocapture
```

## Make it part of a build

I want a CMake build to work right after a clone. Export the module once, commit it, and let CMake create the generated files when it configures and refresh them while it builds.

```sh
mkdir -p cmake
raplace cmake                            # Print the embedded module
raplace cmake --file cmake/Raplace.cmake   # Export it for a project
```

```cmake
include(cmake/Raplace.cmake)
raplace_add_target(templates
  CACHE_DIR "${CMAKE_BINARY_DIR}/raplace/cmake"
  CONFIG_DIR .raplace
  ENCODING utf8
  OUTPUTS options.ts)
add_dependencies(my_consumer templates)
```

```sh
cmake -S . -B build -G Ninja
cmake --build build
raplace hook                              # Inspect the generated script
raplace hook --install --config-dir .raplace --encoding=utf8 \
  --output build/generated --cache-dir build/raplace/cmake
```

Here `my_consumer` is the target in your project that reads the generated file. CMake's `OUTPUTS` are relative to `OUTPUT_DIR`, which defaults to the current binary directory's `generated/`. Point your hook at the same output and cache directories if you want both to refresh the same files. Hooks run on commit, checkout, merge, and rewrite. They leave staging up to you.

### Build or select the host tool

If Raplace is already on your build host's PATH, the module finds it there. Set
`RAPLACE_EXECUTABLE` to select a particular host binary, or pass `EXECUTABLE`
when calling a function. To build a checked-out copy of Raplace with Cargo,
pass its source directory to `raplace_prepare_host`. It builds with the lockfile
and returns the executable path. `TARGET_DIR` defaults to `raplace/cargo`
under the top-level CMake binary directory.

```cmake
include(deps/raplace/cmake/Raplace.cmake)
raplace_prepare_host(raplace_host PACKAGE_DIR "${CMAKE_SOURCE_DIR}/deps/raplace")
raplace_add_target(templates EXECUTABLE "${raplace_host}" OUTPUTS options.ts)
```

Use `raplace_render` for a one-shot render, including from a script run with
`cmake -P`. It takes the same rendering options as `raplace_add_target`. The
target name, `ALL`, and `OUTPUTS` belong to the build-target form.

When some rendered files are checked in, call `raplace_publish_snapshots`
with `GENERATED_DIR`, `DESTINATION_DIR`, and the relative paths in `FILES`.
It copies files only when the contents differ. Add `CHECK` in CI to check
for stale snapshots. Snapshot publishing requires CMake 3.21 or later.

### Declare build outputs and snapshots

A project can list its generated files in `.raplace/cmake.json`. `outputs`
lists the build target's byproducts. `configureDepends` lists project files
that should also trigger a fresh CMake configure. `snapshots` groups generated
files that should be copied into the checkout.

```json
{
  "outputs": ["options.ts"],
  "configureDepends": [".raplace/config.toml"],
  "snapshots": { "web": ["options.ts"] }
}
```

```cmake
include(deps/raplace/cmake/Raplace.cmake)
raplace_configure_templates(templates SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}"
  PACKAGE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/deps/raplace"
  OUTPUT_VARIABLE rendered_directory)
```

Call the same module as a script to refresh or check the snapshots. It needs
CMake 3.24, and relative `PACKAGE_DIR` paths start at `SOURCE_DIR`, which
defaults to your current directory. Leave out `SCOPE` to refresh every group.
`SCOPE=native` renders into the build directory without publishing snapshots.

```sh
cmake -DPACKAGE_DIR=deps/raplace -DSCOPE=web -P deps/raplace/cmake/Raplace.cmake
cmake -DPACKAGE_DIR=deps/raplace -DCHECK=ON -P deps/raplace/cmake/Raplace.cmake
```

## See where the time goes

On Windows I wanted to stop opening every template just to feed it back into a renderer. Raplace keeps a tarball and index in its [project-specific CLI cache](config-file-reference.md#cache-location). CMake keeps its cache under the build directory by default. Raplace opens changed template sources, appends their contents to the archive, and reads the archive through a buffer. The render queue uses the same file ordering as config fragments. Outputs are replaced atomically, and a file whose bytes would stay the same keeps its timestamp, so Ninja can leave its consumers alone.

The default worker count is the number of available logical CPUs. When I'm building other things at the same time, I can turn the count down for a terminal session or a single render.

```sh
export RAPLACE_JOBS=8
raplace render
raplace render --jobs 1
cargo test --locked
cargo test --release --locked --test stress -- --ignored --nocapture
```

```powershell
$env:RAPLACE_JOBS = '8'
raplace render
Measure-Command { raplace render --jobs 16 }
typeperf '\Processor Information(*)\% Processor Time' -si 1
```

In one release benchmark on a Ryzen 7 5800X, each input template expanded a few variables and a three-item loop. A dotenv edit forced every generated file to change on every timed run. The medians below include the CLI startup, checking the warm archive, rendering, and writing those outputs.

| Files | Windows NTFS before | Windows NTFS after | WSL ext4 before | WSL ext4 after |
| ---: | ---: | ---: | ---: | ---: |
| 256 | 468 ms | 425 ms | 130 ms | 140 ms |
| 1,024 | 1,553 ms | 1,396 ms | 507 ms | 396 ms |

In a separate Windows profile, evaluation and output checks took about 40 ms and publishing took about 280 ms for 256 changed files. The stress test uses a much larger input. Its 256 templates each scan 16,384 service records before it moves on to a sustained load with one fewer worker than the number of logical CPUs. That's the run I use to look at parallelism. The little templates above are closer to what happens when I edit a help string and hit build.
