# Template language reference

Raplace renders templates with [MiniJinja](https://github.com/mitsuhiko/minijinja), a Rust implementation of the Jinja template language. The [MiniJinja syntax reference](https://docs.rs/minijinja/2.24.0/minijinja/syntax/) defines the language, and the [built-in filters](https://docs.rs/minijinja/2.24.0/minijinja/filters/) and [functions](https://docs.rs/minijinja/2.24.0/minijinja/functions/) describe features such as `tojson`, `range`, and `items`. The pinned engine version is in [Cargo.lock](../Cargo.lock).

## Writing a template

| Syntax | Use |
| --- | --- |
| `{{ expression }}` | Evaluate and write a value. |
| `{% statement %}` | Control flow and assignments, such as `if`, `for`, and `set`. |
| `{# comment #}` | A comment omitted from the output. |
| `value \| filter(arguments)` | Transform a value. Filters can be chained. |
| `object.field` or `object["field"]` | Read a mapping entry. Lists can be indexed with `list[0]`. |
| `{%- ... -%}` or `{{- ... -}}` | Trim whitespace beside a tag. |
| `{% raw %}...{% endraw %}` | Write a region literally, including apparent template tags. |

```jinja
{% set title = project ~ " options" %}
{{ title }}
{% for option in options if option.enabled %}
{% if option.name == default_option %}*{% endif %}{{ option.name }}
{% endfor %}
```

The usual MiniJinja expression rules apply to arithmetic, comparisons, logic, tests such as `value is defined`, and concatenation with `~`. Values come from the [configuration and dotenv layers](config-file-reference.md#merge-and-override-rules). A missing value is an error when used. Use `is defined` or `default` to handle optional values deliberately.

Raplace uses standard Jinja delimiters, preserves a trailing newline, and leaves output unescaped by default. For JSON and TypeScript string literals, choose `tojson` explicitly. Use `include`, `extends`, and `import` with `.jinja` partials inside configured template roots. Use project-relative names such as `{% include "template/shared/banner.jinja" %}`. Partials do not produce output files. Editing or removing a partial invalidates renders. Load data through the [data and import tables](config-file-reference.md#data).

## What Raplace adds

1. **`escape(value, rules)` and `value | escape(rules)`** replace selected sequences in a string. Pass a mapping of strings to strings. Source sequences must be nonempty. At each position the longest matching source wins. Matching is case-sensitive, unmatched text is copied, and replacements are never scanned a second time.
2. **`unescape(value, rules)` and `value | unescape(rules)`** apply the same mapping backward. Replacement strings become the sequences to match, so they must be nonempty and unique. The same longest-match and no-rescan rules apply. Use this with an unambiguous encoding if you need an exact round trip.
3. **`value | tocstruct`** produces C initializers. A map becomes designated members, a list becomes a positional initializer, and an empty map or list becomes `{0}`. Strings become C string literals with quotes, newlines, NULs, and non-ASCII bytes escaped. Booleans and `none` become C integer constants, with `none` rendered as `0`. Members must be ASCII C identifiers and cannot be C keywords. Non-finite floating-point values and integers outside the signed and unsigned 64-bit ranges are errors.
   - **`buffers={"member": N}`** declares the byte capacity of selected top-level character-array members. Raplace checks the UTF-8 or binary byte length plus one for the terminating NUL. It rejects a declared size that is too small, an embedded NUL in a C string, and a declaration for an absent member.
   - **`nonstring=["member"]`** marks a member in `buffers` as an intentional byte array. Raplace checks the byte length without reserving a terminator and emits explicit C character elements. Exact fits are allowed. These initializers work with plain `char[N]` and need no compiler attribute or pragma.
   - **`guard_nonstring=true`** emits a wrapper initializer for every member listed in `nonstring`. Declare each such member as `struct { unsigned char bytes[N]; }` so passing the member itself to a string function fails at compile time. Use `.bytes` with an explicit length for byte operations.

```jinja
{% set rules = {"\\": "\\\\", "\n": "\\n", '"': '\\"'} %}
{{ message | escape(rules) }}
{{ unescape("first\\nsecond", rules) }}
```

### Fixed-size `char[N]` fields

This template stores `label` as `{'h', 'i', '\0'}` and `tag` as `{'r', 'a', 'w'}`. The same capacity that fits a three-byte tag would be too small for a three-byte C string. Raplace reports the field name and the required and available sizes in that case.

```jinja
{% set value = {"label": "hi", "tag": "raw"} %}
struct settings {
    char label[3]; /* Two text bytes plus a terminating NUL. */
    char tag[3];   /* Three bytes, no terminating NUL. */
};
static struct settings option = {{ value | tocstruct(buffers={"label": 3, "tag": 3}, nonstring=["tag"]) }};
```

### Catching accidental use as a string

Use a wrapper where a raw byte field should fail loudly if handed to a string function. `strlen(option.tag)` is a type error because `option.tag` is a struct. Compare or copy `option.tag.bytes` with `memcmp` or `memcpy` and an explicit length. Passing `.bytes` directly to `strlen` triggers a pointer-signedness diagnostic, and `printf("%s", option.tag)` triggers a format diagnostic. Use `-Wall -Wextra -Werror` on Clang and GCC or `/W4 /WX` on MSVC to make those warnings fail the build. An explicit cast can bypass these diagnostics.

```jinja
{% set value = {"label": "hi", "tag": "raw"} %}
struct settings {
    char label[3];
    struct { unsigned char bytes[3]; } tag;
};
static struct settings option = {{ value | tocstruct(buffers={"label": 3, "tag": 3}, nonstring=["tag"], guard_nonstring=true) }};
```

The filter emits an initializer, so the C declaration still determines types and storage. `const char *` may point at a literal. `char[N]` stores its own bytes. A writable pointer that owns a copy needs runtime allocation and cleanup. Make the capacity passed to `buffers` agree with the actual C declaration. For an independent compiler check, use `sizeof` and a static assertion. [C examples and storage rules](guide.md#use-the-same-data-in-c)

Recent Clang and GCC support `[[gnu::nonstring]]` on character arrays and pointers in C23 mode. Use `__has_attribute(nonstring)` before using it in a portable header. GCC can diagnose string calls on annotated buffers. Clang documents the attribute as suppressing the initializer warning, so use the wrapper when a string call must fail on Clang, GCC, and MSVC. [Clang attribute reference](https://clang.llvm.org/docs/AttributeReference.html#nonstring) · [GCC warning options](https://gcc.gnu.org/onlinedocs/gcc/Warning-Options.html#index-Wstringop-overread)

## Render encoding

The CLI selects source and output encoding with `--encoding=utf8`, `--encoding=ascii`, or `--encoding=binary`. UTF-8 is the default. ASCII mode validates sources and generated outputs as bytes below `0x80`. Binary mode preserves arbitrary source and imported bytes, including NULs, while ASCII Jinja tags still select substitutions. String lengths and slicing in binary mode count bytes. Use raw blocks for literal source regions that contain delimiters, or import the bytes and interpolate them directly. [Import syntax](config-file-reference.md#import)
