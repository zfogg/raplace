#include <libflags/flags.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct values {
    char *chars;
    char *url;
    size_t palette;
    int speakers;
    float volume;
    int zalgo;
    int port;
    bool flip;
};

#define FIELD(member) .storage_offset = offsetof(struct values, member), \
                      .storage_size = sizeof(((struct values *)0)->member)

static bool intensity(flags_context_t *context, const char *text, flags_value_t *value, void *data) {
    (void)context;
    (void)data;
    if (!text) {
        value->integer = 7;
        return true;
    }
    if (!strcmp(text, "10")) {
        value->integer = 10;
        return true;
    }
    if (text[0] < '1' || text[0] > '9' || text[1])
        return false;
    value->integer = text[0] - '0';
    return true;
}

int main(int argc, char **argv) {
    static const char *const palette[] = {
        "standard", "blocks", "digital", "minimal", "cool", "custom", "braille",
    };
    const flags_option_spec_t options[] = {
        {.name = "palette-chars", .short_name = 'C', .type = FLAGS_TYPE_STRING,
         .argument_requirement = FLAGS_ARGUMENT_REQUIRED, .dynamic_string = true, FIELD(chars)},
        {.name = "url", .type = FLAGS_TYPE_STRING, .argument_requirement = FLAGS_ARGUMENT_REQUIRED,
         .dynamic_string = true, FIELD(url)},
        {.name = "palette", .short_name = 'P', .type = FLAGS_TYPE_ENUM,
         .argument_requirement = FLAGS_ARGUMENT_REQUIRED, .enum_values = palette,
         .enum_value_count = sizeof(palette) / sizeof(palette[0]), FIELD(palette)},
        {.name = "speakers-index", .type = FLAGS_TYPE_INT64, .argument_requirement = FLAGS_ARGUMENT_REQUIRED, FIELD(speakers)},
        {.name = "volume", .type = FLAGS_TYPE_DOUBLE, .argument_requirement = FLAGS_ARGUMENT_REQUIRED, FIELD(volume)},
        {.name = "port", .short_name = 'p', .type = FLAGS_TYPE_INT64,
         .argument_requirement = FLAGS_ARGUMENT_REQUIRED, FIELD(port)},
        {.name = "zalgo", .type = FLAGS_TYPE_INT64, .argument_requirement = FLAGS_ARGUMENT_OPTIONAL,
         .parse = intensity, FIELD(zalgo)},
        {.name = "flip-x", .type = FLAGS_TYPE_BOOL, FIELD(flip)},
    };
    const flags_positional_spec_t rest[] = {{.name = "rest", .arity = FLAGS_POSITIONAL_ZERO_OR_MORE}};
    const flags_schema_t schema = {
        .options = options, .option_count = sizeof(options) / sizeof(options[0]),
        .positionals = rest, .positional_count = 1,
        .argument_order = FLAGS_POSITIONAL_STOP,
    };
    struct values values = {0};
    flags_context_t *context = flags_create(&schema, &values, sizeof(values));
    if (!context)
        return 1;
    flags_parse_result_t result;
    if (!flags_parse(context, argc, argv, &result)) {
        flags_destroy(context);
        return 2;
    }
    const char *chars = values.chars ? values.chars : "";
    const char *url = values.url ? values.url : "";
    fwrite(chars, 1, strlen(chars) + 1, stdout);
    fwrite(url, 1, strlen(url) + 1, stdout);
    printf("%zu,%d,%d,%d,%d,%d,%.3f\n", values.palette, values.speakers, values.zalgo, values.port, values.flip, result.options_ended, values.volume);
    for (int i = 0; i < result.positional_argc; ++i)
        fwrite(result.positional_argv[i], 1, strlen(result.positional_argv[i]) + 1, stdout);
    flags_destroy(context);
    return 0;
}
