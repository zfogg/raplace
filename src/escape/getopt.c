#include <getopt.h>
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
    const struct option options[] = {
        {"flag", required_argument, NULL, 'f'},
        {NULL, 0, NULL, 0},
    };
    if (getopt_long(argc, argv, "f:", options, NULL) != 'f')
        return 2;
    const char *value = optarg;
    if (getopt_long(argc, argv, "f:", options, NULL) != -1 ||
        argc - optind != 1 || strcmp(argv[optind], "--literal"))
        return 3;
    fwrite(value, 1, strlen(value) + 1, stdout);
    fwrite(argv[optind], 1, strlen(argv[optind]) + 1, stdout);
    return 0;
}
