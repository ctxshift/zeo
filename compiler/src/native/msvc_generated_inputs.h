/* Used by the MSVC generated C input guard after pinning each selected file. */
static const char *const generated_unobserved_tokens[] = {
    "__has_embed", "__DATE__", "__TIME__", "__TIMESTAMP__", "__has_include", "__has_include_next", "include_alias", "_Pragma",
};

enum { GENERATED_TOKEN_LIMIT = 18, GENERATED_INPUT_LIMIT = 32 * 1024 * 1024, GENERATED_CANDIDATE_LIMIT = 128, GENERATED_CANDIDATE_LENGTH = 128 };

typedef struct {
    uint32_t suffixes[sizeof(generated_unobserved_tokens) / sizeof(*generated_unobserved_tokens)][GENERATED_TOKEN_LIMIT];
    char candidates[GENERATED_CANDIDATE_LIMIT][GENERATED_CANDIDATE_LENGTH];
    size_t candidate_count;
    int invalid;
    int clang_cl;
} GeneratedTokenSet;

static int generated_identifier(unsigned char byte) {
    return (byte >= 'a' && byte <= 'z') || (byte >= 'A' && byte <= 'Z') ||
           (byte >= '0' && byte <= '9') || byte == '_';
}

static int generated_token_is(const unsigned char *start, size_t length, const char *word) {
    return strlen(word) == length && !memcmp(start, word, length);
}

static void generated_note_token(GeneratedTokenSet *set, const unsigned char *start, size_t length) {
    if (length > GENERATED_TOKEN_LIMIT) return;
    // Only Clang recognizes the first builtin in the restricted C mode.
    for (size_t i = set->clang_cl ? 0 : 1; i < sizeof(generated_unobserved_tokens) / sizeof(*generated_unobserved_tokens); ++i) {
        const char *word = generated_unobserved_tokens[i];
        for (size_t offset = 0, end = strlen(word); offset + length <= end; ++offset) {
            if (!memcmp(word + offset, start, length)) set->suffixes[i][offset] |= 1u << (offset + length);
        }
    }
}

static int generated_tokens_observable(const GeneratedTokenSet *set) {
    // Token pasting can concatenate smaller source tokens into a builtin.
    // Reject any possible concatenation, including an existing whole token.
    for (size_t i = 0; i < sizeof(generated_unobserved_tokens) / sizeof(*generated_unobserved_tokens); ++i) {
        uint32_t reachable = 1;
        const size_t length = strlen(generated_unobserved_tokens[i]);
        for (size_t offset = 0; offset < length; ++offset) {
            if (reachable & (1u << offset)) reachable |= set->suffixes[i][offset];
        }
        if (reachable & (1u << length)) return 0;
    }
    return 1;
}

static int generated_include_component(const unsigned char *start, const unsigned char *end) {
    if (start == end || *start == '.' || end[-1] == '.') return 0;
    for (; start != end; ++start) {
        if (!generated_identifier(*start) && *start != '-' && *start != '.') return 0;
    }
    return 1;
}

static int generated_header_extension(const unsigned char *start, const unsigned char *end) {
    static const char *const extensions[] = {".h", ".c", ".inc", ".inl"};
    for (size_t i = 0; i < sizeof(extensions) / sizeof(*extensions); ++i) {
        const size_t length = strlen(extensions[i]);
        if ((size_t)(end - start) >= length && !_strnicmp((const char *)end - length, extensions[i], length)) return 1;
    }
    return 0;
}

static int generated_note_candidate(GeneratedTokenSet *set, const unsigned char *start, size_t length) {
    if (!length || length >= GENERATED_CANDIDATE_LENGTH) return 0;
    char candidate[GENERATED_CANDIDATE_LENGTH];
    for (size_t i = 0; i < length; ++i) candidate[i] = start[i] == '/' ? '\\' : (char)start[i];
    candidate[length] = '\0';
    for (size_t i = 0; i < set->candidate_count; ++i) {
        if (!strcmp(candidate, set->candidates[i])) return 1;
    }
    if (set->candidate_count == GENERATED_CANDIDATE_LIMIT) return 0;
    memcpy(set->candidates[set->candidate_count++], candidate, length + 1);
    return 1;
}

static int generated_literal_include(const unsigned char **cursor, const unsigned char *end, GeneratedTokenSet *tokens) {
    const unsigned char *p = *cursor;
    while (p < end && (*p == ' ' || *p == '\t')) ++p;
    if (p == end || (*p != '"' && *p != '<')) return 0;
    const unsigned char closer = *p++ == '<' ? '>' : '"';
    const unsigned char *start = p, *component = p;
    while (p < end && *p != closer) {
        if (*p == '/' || *p == '\\') {
            if (!generated_include_component(component, p) || memchr(component, '.', p - component) ||
                !generated_note_candidate(tokens, start, p - start)) return 0;
            component = p + 1;
        }
        ++p;
    }
    if (p == end || !generated_include_component(component, p) || !generated_header_extension(component, p) ||
        !generated_note_candidate(tokens, start, p - start)) return 0;
    *cursor = p + 1;
    return 1;
}

static const unsigned char *generated_skip_space(const unsigned char *p, const unsigned char *end) {
    while (p < end && (*p == ' ' || *p == '\t')) ++p;
    return p;
}

static const unsigned char *generated_identifier_end(const unsigned char *p, const unsigned char *end) {
    while (p < end && generated_identifier(*p)) ++p;
    return p;
}

static int generated_clang_include_probe(const unsigned char **cursor, const unsigned char *end, GeneratedTokenSet *tokens) {
    // An angle header inside a macro argument is expanded before Clang sees
    // the probe. Admit only complete direct conditions and the SDK guards.
    const unsigned char *p = generated_skip_space(*cursor, end);
    const unsigned char *name_end = generated_identifier_end(p, end);
    if (generated_token_is(p, name_end - p, "defined") ||
        generated_token_is(p, name_end - p, "__STDC_HOSTED__")) {
        const int defined = generated_token_is(p, name_end - p, "defined");
        p = generated_skip_space(name_end, end);
        if (defined) {
            if (p == end || *p++ != '(') return 0;
            p = generated_skip_space(p, end);
            name_end = generated_identifier_end(p, end);
            if (name_end == p) return 0;
            p = generated_skip_space(name_end, end);
            if (p == end || *p++ != ')') return 0;
            p = generated_skip_space(p, end);
        }
        if (end - p < 2 || p[0] != '&' || p[1] != '&') return 0;
        p = generated_skip_space(p + 2, end);
    }
    if (p < end && *p == '!') p = generated_skip_space(p + 1, end);
    name_end = generated_identifier_end(p, end);
    if (!generated_token_is(p, name_end - p, "__has_include") &&
        !generated_token_is(p, name_end - p, "__has_include_next")) return 0;
    p = generated_skip_space(name_end, end);
    if (p == end || *p++ != '(' || !generated_literal_include(&p, end, tokens)) return 0;
    p = generated_skip_space(p, end);
    if (p == end || *p++ != ')') return 0;
    p = generated_skip_space(p, end);
    if (p < end && *p == '\r') ++p;
    if (p < end && *p != '\n') return 0;
    *cursor = p;
    return 1;
}

static int generated_clang_diagnostic(const unsigned char **cursor, const unsigned char *end) {
    static const char push[] = "(\"clang diagnostic push\")";
    static const char pop[] = "(\"clang diagnostic pop\")";
    static const char ignored[] = "(\"clang diagnostic ignored \\\"-W";
    static const char closing[] = "\\\"\")";
    const unsigned char *p = *cursor;
    if ((size_t)(end - p) >= sizeof(push) - 1 && !memcmp(p, push, sizeof(push) - 1)) {
        *cursor = p + sizeof(push) - 1;
        return 1;
    }
    if ((size_t)(end - p) >= sizeof(pop) - 1 && !memcmp(p, pop, sizeof(pop) - 1)) {
        *cursor = p + sizeof(pop) - 1;
        return 1;
    }
    if ((size_t)(end - p) < sizeof(ignored) - 1 || memcmp(p, ignored, sizeof(ignored) - 1)) return 0;
    p += sizeof(ignored) - 1;
    while (p < end && ((*p >= 'a' && *p <= 'z') || *p == '-')) ++p;
    if ((size_t)(end - p) < sizeof(closing) - 1 || memcmp(p, closing, sizeof(closing) - 1)) return 0;
    *cursor = p + sizeof(closing) - 1;
    return 1;
}

static int generated_clang_pragma(const unsigned char *p, const unsigned char *end) {
    static const char *const allowed[] = {
        "comment", "detect_mismatch", "endregion", "fenv_access", "float_control", "fp_contract",
        "managed", "once", "pack", "pop_macro", "push_macro", "region", "warning",
    };
    while (p < end && (*p == ' ' || *p == '\t')) ++p;
    const unsigned char *name = p;
    while (p < end && generated_identifier(*p)) ++p;
    for (size_t i = 0; i < sizeof(allowed) / sizeof(*allowed); ++i) {
        if (generated_token_is(name, p - name, allowed[i])) return 1;
    }
    if (!generated_token_is(name, p - name, "clang") && !generated_token_is(name, p - name, "GCC")) return 0;
    while (p < end && (*p == ' ' || *p == '\t')) ++p;
    const unsigned char *subcommand = p;
    while (p < end && generated_identifier(*p)) ++p;
    return generated_token_is(subcommand, p - subcommand, "diagnostic") ||
           generated_token_is(subcommand, p - subcommand, "system_header");
}

static int generated_scan_inputs(unsigned char *data, size_t size, GeneratedTokenSet *tokens) {
    size_t source = size >= 3 && !memcmp(data, "\xef\xbb\xbf", 3) ? 3 : 0;
    size_t used = 0;
    while (source < size) {
        const unsigned char ch = data[source++];
        if (ch == '\\' && source < size) {
            if (data[source] == '\n') { ++source; continue; }
            if (data[source] == '\r') {
                if (source + 1 == size || data[source + 1] != '\n') return 0;
                source += 2;
                continue;
            }
            if (tokens->clang_cl && (data[source] == ' ' || data[source] == '\t')) {
                size_t next = source;
                while (next < size && (data[next] == ' ' || data[next] == '\t')) ++next;
                if (next < size && (data[next] == '\r' || data[next] == '\n')) return 0;
            }
        }
        if (!ch || (ch == '\r' && (source == size || data[source] != '\n'))) return 0;
        if (ch == '?' && source + 1 < size && data[source] == '?' && strchr("=/'()!<>-", data[source + 1])) return 0;
        data[used++] = ch;
    }
    const unsigned char *p = data, *end = data + used;
    int line_start = 1;
    while (p < end) {
        const unsigned char ch = *p++;
        if (ch == '\n') { line_start = 1; continue; }
        if (ch == ' ' || ch == '\t' || ch == '\r' || ch == '\v' || ch == '\f') continue;
        if (ch == '/' && p < end && *p == '/') {
            while (p < end && *p != '\n') ++p;
            continue;
        }
        if (ch == '/' && p < end && *p == '*') {
            ++p;
            while (end - p >= 2 && (p[0] != '*' || p[1] != '/')) {
                if (*p++ == '\n') line_start = 1;
            }
            if (end - p < 2) return 0;
            p += 2;
            continue;
        }
        if (ch == '%' && p < end && *p == ':') return 0;
        if (line_start && ch == '#') {
            while (p < end && (*p == ' ' || *p == '\t')) ++p;
            if (p < end && (*p == '\r' || *p == '\n')) continue;
            const unsigned char *directive = p;
            while (p < end && generated_identifier(*p)) ++p;
            const size_t length = (size_t)(p - directive);
            if (tokens->clang_cl && generated_token_is(directive, length, "pragma") &&
                !generated_clang_pragma(p, end)) return 0;
            if (tokens->clang_cl) {
                if (generated_token_is(directive, length, "if") || generated_token_is(directive, length, "elif"))
                    (void)generated_clang_include_probe(&p, end, tokens);
                if (generated_token_is(directive, length, "define") || generated_token_is(directive, length, "undef")) {
                    const unsigned char *name = generated_skip_space(p, end);
                    if (generated_token_is(name, generated_identifier_end(name, end) - name, "__STDC_HOSTED__")) return 0;
                }
            }
            if (generated_token_is(directive, length, "include") ||
                (tokens->clang_cl && generated_token_is(directive, length, "include_next"))) {
                if (!generated_literal_include(&p, end, tokens)) return 0;
            } else if (!(generated_token_is(directive, length, "define") || generated_token_is(directive, length, "undef") ||
                         generated_token_is(directive, length, "if") || generated_token_is(directive, length, "ifdef") ||
                         generated_token_is(directive, length, "ifndef") || generated_token_is(directive, length, "elif") ||
                         generated_token_is(directive, length, "else") || generated_token_is(directive, length, "endif") ||
                         generated_token_is(directive, length, "line") || generated_token_is(directive, length, "pragma") ||
                         generated_token_is(directive, length, "error"))) {
                return 0;
            }
        } else if (ch == '"' || ch == '\'') {
            while (p < end && *p != ch) {
                if (*p == '\n' || *p == '\r') return 0;
                if (*p++ == '\\' && p < end) ++p;
            }
            if (p == end) return 0;
            ++p;
        } else if (generated_identifier(ch)) {
            const unsigned char *start = p - 1;
            while (p < end && generated_identifier(*p)) ++p;
            const size_t length = (size_t)(p - start);
            if (!generated_token_is(start, length, "_Pragma") || !generated_clang_diagnostic(&p, end))
                generated_note_token(tokens, start, length);
        } else if (ch >= 127 || ch == '\\' || ch == '$') {
            return 0;
        }
        line_start = 0;
    }
    return 1;
}
