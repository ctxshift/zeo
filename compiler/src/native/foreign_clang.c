/* Stable libclang C ABI. The bootstrap requires neither its headers nor a
 * link-time dependency. Only header imports open the shared library. */
#ifndef _WIN32
#define _XOPEN_SOURCE 700
#endif
#include <ctype.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#include <wchar.h>
typedef HMODULE Library;
#define SYMBOL GetProcAddress
#define CLOSE FreeLibrary
#else
#include <dlfcn.h>
typedef void *Library;
#define SYMBOL dlsym
#define CLOSE dlclose
#endif

typedef void *Index;
typedef void *Unit;
typedef void *Diagnostic;
typedef struct { const void *data; unsigned flags; } String;
typedef struct { unsigned kind; int xdata; const void *data[3]; } Cursor;
typedef struct { unsigned kind; void *data[2]; } Type;
typedef unsigned (*Visitor)(Cursor, Cursor, void *);
typedef struct { const void *data[2]; unsigned offset; } SourceLocation;
typedef void (*InclusionVisitor)(void *, SourceLocation *, unsigned, void *);

extern uint32_t zdev_source_identity(uint8_t *path, uintptr_t length, uint8_t *output);

#define CLANG_FUNCTIONS(X) \
    X(Index, createIndex, (int, int)) \
    X(void, disposeIndex, (Index)) \
    X(int, parseTranslationUnit2, (Index, const char *, const char *const *, int, void *, unsigned, unsigned, Unit *)) \
    X(void, disposeTranslationUnit, (Unit)) \
    X(unsigned, getNumDiagnostics, (Unit)) \
    X(Diagnostic, getDiagnostic, (Unit, unsigned)) \
    X(unsigned, getDiagnosticSeverity, (Diagnostic)) \
    X(void, disposeDiagnostic, (Diagnostic)) \
    X(Cursor, getTranslationUnitCursor, (Unit)) \
    X(void, getInclusions, (Unit, InclusionVisitor, void *)) \
    X(String, getFileName, (void *)) \
    X(unsigned, visitChildren, (Cursor, Visitor, void *)) \
    X(String, getCursorSpelling, (Cursor)) \
    X(Cursor, getCursorSemanticParent, (Cursor)) \
    X(Cursor, getCanonicalCursor, (Cursor)) \
    X(unsigned, equalCursors, (Cursor, Cursor)) \
    X(unsigned, getCursorLinkage, (Cursor)) \
    X(unsigned, getCursorAvailability, (Cursor)) \
    X(Type, getCursorType, (Cursor)) \
    X(Type, getCanonicalType, (Type)) \
    X(Type, getResultType, (Type)) \
    X(int, getNumArgTypes, (Type)) \
    X(Type, getArgType, (Type, unsigned)) \
    X(Type, getPointeeType, (Type)) \
    X(Type, Type_getNamedType, (Type)) \
    X(Cursor, getTypeDeclaration, (Type)) \
    X(Type, getEnumDeclIntegerType, (Cursor)) \
    X(Type, getTypedefDeclUnderlyingType, (Cursor)) \
    X(unsigned, isFunctionTypeVariadic, (Type)) \
    X(unsigned, getFunctionTypeCallingConv, (Type)) \
    X(int, getExceptionSpecificationType, (Type)) \
    X(long long, Type_getSizeOf, (Type)) \
    X(String, getTypeSpelling, (Type)) \
    X(const char *, getCString, (String)) \
    X(void, disposeString, (String))

typedef struct {
#define DECLARE(result, name, args) result (*name) args;
    CLANG_FUNCTIONS(DECLARE)
#undef DECLARE
} Api;

enum Status { OK = 1, LIBRARY, HEADER, MISSING, AMBIGUOUS, TYPE, THROWING, ALLOCATION, UNAVAILABLE };
enum Abi { ABI_VOID = 1, ABI_BOOL, ABI_I8, ABI_I16, ABI_I32, ABI_I64, ABI_U8, ABI_U16, ABI_U32, ABI_U64, ABI_F32, ABI_F64, ABI_POINTER, ABI_ISIZE, ABI_USIZE, ABI_CALLBACK };
/* Public CXCursorKind, CXTypeKind and CXCursor_ExceptionSpecificationKind values. */
enum {
    DECL_UNEXPOSED = 1, DECL_FUNCTION = 8, DECL_NAMESPACE = 22, DECL_LINKAGE = 23, DECL_UNIT = 350,
    ERROR_DIAGNOSTIC = 3, AVAILABILITY_UNAVAILABLE = 2, EXTERNAL_LINKAGE = 4, CALL_C = 1, CALL_WIN64 = 10,
    BREAK = 0, NEXT = 1, CHILDREN = 2,
    EXCEPTION_EMPTY = 1, EXCEPTION_NOEXCEPT = 4, EXCEPTION_NOTHROW = 9,
    CLANG_VOID = 2, CLANG_BOOL = 3, CLANG_CHAR_U = 4, CLANG_UCHAR = 5,
    CLANG_CHAR32 = 7, CLANG_ULONG_LONG = 11, CLANG_CHAR_S = 13, CLANG_WCHAR = 15,
    CLANG_LONG_LONG = 19, CLANG_FLOAT = 21, CLANG_DOUBLE = 22, CLANG_POINTER = 101,
    CLANG_ENUM = 106, CLANG_TYPEDEF = 107, CLANG_ELABORATED = 119,
    CLANG_FUNCTION_NOPROTO = 110, CLANG_FUNCTION_PROTO = 111
};

typedef struct {
    Library library;
    Api api;
    Index index;
    Unit unit;
    char *path;
    Type selected;
    Cursor declaration;
    int cpp;
} Header;

#ifdef _WIN32
static char *absolute_path(const char *text) {
    int size = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, -1, NULL, 0);
    wchar_t *path = size ? malloc((size_t)size * sizeof *path) : NULL;
    if (!path) return NULL;
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, -1, path, size)) {
        free(path);
        return NULL;
    }
    DWORD capacity = GetFullPathNameW(path, 0, NULL, NULL);
    wchar_t *full = capacity ? malloc((size_t)capacity * sizeof *full) : NULL;
    DWORD written = full ? GetFullPathNameW(path, capacity, full, NULL) : 0;
    free(path);
    char *utf8 = NULL;
    DWORD attributes = written && written < capacity ? GetFileAttributesW(full) : INVALID_FILE_ATTRIBUTES;
    if (attributes != INVALID_FILE_ATTRIBUTES && !(attributes & FILE_ATTRIBUTE_DIRECTORY)) {
        int count = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, full, -1, NULL, 0, NULL, NULL);
        utf8 = count ? malloc((size_t)count) : NULL;
        if (utf8 && !WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, full, -1, utf8, count, NULL, NULL)) {
            free(utf8);
            utf8 = NULL;
        }
    }
    free(full);
    if (utf8) {
        for (char *byte = utf8; *byte; ++byte)
            if (*byte == '\\') *byte = '/';
        if (!strncmp(utf8, "//?/UNC/", 8)) {
            memmove(utf8 + 2, utf8 + 8, strlen(utf8 + 8) + 1);
        } else if (!strncmp(utf8, "//?/", 4)) {
            memmove(utf8, utf8 + 4, strlen(utf8 + 4) + 1);
        }
    }
    return utf8;
}

static Library open_library(void) {
    DWORD length = GetEnvironmentVariableW(L"LIBCLANG_PATH", NULL, 0);
    if (!length) return LoadLibraryExW(L"libclang.dll", NULL, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    static const wchar_t suffix[] = L"\\libclang.dll";
    wchar_t *path = malloc(((size_t)length + sizeof suffix / sizeof *suffix) * sizeof *path);
    if (!path) return NULL;
    DWORD written = GetEnvironmentVariableW(L"LIBCLANG_PATH", path, length);
    Library library = NULL;
    if (written && written < length) {
        DWORD attributes = GetFileAttributesW(path);
        if (attributes != INVALID_FILE_ATTRIBUTES && (attributes & FILE_ATTRIBUTE_DIRECTORY))
            memcpy(path + written, suffix, sizeof suffix);
        library = LoadLibraryExW(path, NULL, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    }
    free(path);
    return library;
}
#else
static char *absolute_path(const char *text) {
    return realpath(text, NULL);
}

static Library open_library(void) {
#ifdef __APPLE__
    const char *const names[] = {"libclang.dylib", "/Library/Developer/CommandLineTools/usr/lib/libclang.dylib"};
#else
    const char *const names[] = {
        "libclang.so", "libclang.so.1", "libclang-22.so.1", "libclang-21.so.1", "libclang-20.so.1",
        "libclang-19.so.1", "libclang-18.so.1", "libclang-17.so.1", "libclang-16.so.1", "libclang-15.so.1",
        "libclang-14.so.1"
    };
#endif
    const char *path = getenv("LIBCLANG_PATH");
    if (path && *path) {
        Library library = dlopen(path, RTLD_NOW | RTLD_LOCAL);
        if (library) return library;
        for (size_t i = 0; i < sizeof names / sizeof *names; ++i) {
            if (strchr(names[i], '/')) continue;
            size_t length = strlen(path) + 1 + strlen(names[i]) + 1;
            char *candidate = malloc(length);
            if (!candidate) return NULL;
            snprintf(candidate, length, "%s/%s", path, names[i]);
            library = dlopen(candidate, RTLD_NOW | RTLD_LOCAL);
            free(candidate);
            if (library) return library;
        }
        return NULL;
    }
    for (size_t i = 0; i < sizeof names / sizeof *names; ++i) {
        Library library = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
        if (library) return library;
    }
    return NULL;
}
#endif

static int load_api(Header *header) {
    header->library = open_library();
    if (!header->library) return 0;
#define LOAD(result, name, args) do { \
        result (*symbol) args; \
        void (*address)(void) = (void (*)(void))SYMBOL(header->library, "clang_" #name); \
        if (!address) return 0; \
        memcpy(&symbol, &address, sizeof symbol); \
        header->api.name = symbol; \
    } while (0);
    CLANG_FUNCTIONS(LOAD)
#undef LOAD
    return 1;
}

void zdev_foreign_close(uint8_t *opaque) {
    Header *header = (Header *)opaque;
    if (header->unit) header->api.disposeTranslationUnit(header->unit);
    if (header->index) header->api.disposeIndex(header->index);
    if (header->library) CLOSE(header->library);
    free(header->path);
    free(header);
}

static int path_separator(uint8_t byte) {
#ifdef _WIN32
    if (byte == '\\') return 1;
#endif
    return byte == '/';
}

static int relative_header(const uint8_t *name, size_t length) {
    if (!length || path_separator(name[0]) || memchr(name, 0, length)) return 0;
#ifdef _WIN32
    if (memchr(name, ':', length)) return 0;
#endif
    size_t start = 0;
    for (size_t end = 0; end < length; ++end) {
        if (!path_separator(name[end])) continue;
        if (end - start == 2 && !memcmp(name + start, "..", 2)) return 0;
        start = end + 1;
    }
    return length - start != 2 || memcmp(name + start, "..", 2);
}

static char *resolve_header(const uint8_t *directory, size_t length, const uint8_t *name, size_t name_len) {
    if (name_len > SIZE_MAX - 2 || length > SIZE_MAX - name_len - 2) return NULL;
    char *path = malloc(length + name_len + 2);
    if (!path) return NULL;
    if (length) {
        memcpy(path, directory, length);
        if (!path_separator(directory[length - 1])) path[length++] = '/';
    }
    memcpy(path + length, name, name_len);
    path[length + name_len] = 0;
    char *resolved = absolute_path(path);
    free(path);
    return resolved;
}

static int parse_header(Header *header, const uint8_t *origin, size_t origin_len,
                        const uint8_t *name, size_t name_len, const uint8_t *includes, size_t includes_len,
                        const uint8_t *standard, size_t standard_len) {
    if (!relative_header(name, name_len)) return HEADER;
    char standard_arg[16];
    if (!standard_len || standard_len >= sizeof standard_arg) return HEADER;
    memcpy(standard_arg, standard, standard_len);
    standard_arg[standard_len] = 0;
    size_t image_dir = 0;
    for (size_t i = 0; i < origin_len; ++i)
        if (path_separator(origin[i])) image_dir = i + 1;
    header->path = resolve_header(origin, image_dir, name, name_len);

    /* Each include directory supplies a separate -I argument. No shell parses them. */
    size_t count = 0;
    for (size_t i = 0; i < includes_len; ++i)
        if (includes[i] == '\n') ++count;
    if (count > (INT32_MAX - 3) / 2 || includes_len == SIZE_MAX) return ALLOCATION;
    char *directories = malloc(includes_len + 1);
    const char **args = calloc(3 + count * 2, sizeof *args);
    if (!directories || !args) {
        free(directories);
        free(args);
        return ALLOCATION;
    }
    if (includes_len) memcpy(directories, includes, includes_len);
    args[0] = "-x";
    args[1] = header->cpp ? "c++" : "c";
    args[2] = standard_arg;
    int argc = 3;
    size_t start = 0;
    for (size_t i = 0; i < includes_len; ++i) {
        if (directories[i] != '\n') continue;
        directories[i] = 0;
        if (!header->path)
            header->path = resolve_header((uint8_t *)directories + start, i - start, name, name_len);
        args[argc++] = "-I";
        args[argc++] = directories + start;
        start = i + 1;
    }

    int status = HEADER;
    if (header->path) {
        status = LIBRARY;
        if (load_api(header)) {
            status = HEADER;
            header->index = header->api.createIndex(0, 0);
            if (header->index && !header->api.parseTranslationUnit2(header->index, header->path,
                args, argc, NULL, 0, 0, &header->unit)) status = OK;
        }
    }
    free(directories);
    free(args);
    return status;
}

uint8_t *zdev_foreign_open(uint8_t *source, uintptr_t source_len, uint8_t *name, uintptr_t name_len,
                          uint32_t cpp, uint8_t *includes, uintptr_t includes_len,
                          uint8_t *standard, uintptr_t standard_len, uint8_t *status) {
    *status = ALLOCATION;
    Header *header = calloc(1, sizeof(*header));
    if (!header) return NULL;
    header->cpp = cpp != 0;
    *status = (uint8_t)parse_header(header, source, source_len, name, name_len, includes, includes_len, standard, standard_len);
    if (*status != OK) goto fail;
    *status = HEADER;
    unsigned diagnostics = header->api.getNumDiagnostics(header->unit);
    for (unsigned i = 0; i < diagnostics; ++i) {
        Diagnostic diagnostic = header->api.getDiagnostic(header->unit, i);
        unsigned severity = header->api.getDiagnosticSeverity(diagnostic);
        header->api.disposeDiagnostic(diagnostic);
        if (severity >= ERROR_DIAGNOSTIC) goto fail;
    }
    *status = OK;
    return (uint8_t *)header;
fail:
    zdev_foreign_close((uint8_t *)header);
    return NULL;
}

typedef struct {
    const Api *api;
    uint64_t destination[2];
    int conflict;
} OutputCheck;

static int same_file(const char *path, const uint64_t destination[2]) {
    uint64_t actual[2];
    return path && zdev_source_identity((uint8_t *)path, strlen(path), (uint8_t *)actual) == 1
        && actual[0] == destination[0] && actual[1] == destination[1];
}

static void check_inclusion(void *file, SourceLocation *stack, unsigned count, void *opaque) {
    (void)stack;
    (void)count;
    OutputCheck *check = opaque;
    if (check->conflict) return;
    String path = check->api->getFileName(file);
    check->conflict = same_file(check->api->getCString(path), check->destination);
    check->api->disposeString(path);
}

uint32_t zdev_foreign_output_conflict(uint8_t *opaque, uint8_t *output, uintptr_t length) {
    Header *header = (Header *)opaque;
    OutputCheck check = {0};
    check.api = &header->api;
    if (zdev_source_identity(output, length, (uint8_t *)check.destination) != 1) return 0;
    if (same_file(header->path, check.destination)) return 1;
    check.api->getInclusions(header->unit, check_inclusion, &check);
    return (uint32_t)check.conflict;
}

typedef struct {
    const Api *api;
    uint8_t *out;
    size_t capacity;
    size_t length;
} IncludePaths;

static void append_include_path(void *file, SourceLocation *stack, unsigned count, void *opaque) {
    (void)stack;
    (void)count;
    IncludePaths *paths = opaque;
    if (paths->length == SIZE_MAX) return;
    String location = paths->api->getFileName(file);
    const char *name = paths->api->getCString(location);
    if (name && *name) {
        size_t length = strlen(name);
        if (memchr(name, '\n', length) || length >= SIZE_MAX - paths->length) {
            paths->length = SIZE_MAX;
        } else {
            size_t end = paths->length + length;
            if (end < paths->capacity) {
                memcpy(paths->out + paths->length, name, length);
                paths->out[end] = '\n';
            }
            paths->length = end + 1;
        }
    }
    paths->api->disposeString(location);
}

uintptr_t zdev_foreign_include_paths(uint8_t *opaque, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    IncludePaths paths = {&header->api, out, capacity, 0};
    header->api.getInclusions(header->unit, append_include_path, &paths);
    return paths.length;
}

typedef struct {
    Header *header;
    const uint8_t *name;
    uintptr_t name_len;
    const uint8_t *signature;
    uintptr_t signature_len;
    Cursor cursor;
    int infer_name;
    enum Status status;
} Lookup;

typedef struct { const char *data; size_t length; } Spelling;

static Spelling trim(Spelling text) {
    while (text.length && isspace((unsigned char)text.data[0])) {
        ++text.data;
        --text.length;
    }
    while (text.length && isspace((unsigned char)text.data[text.length - 1])) --text.length;
    return text;
}

static int word_byte(char byte) {
    return isalnum((unsigned char)byte) || byte == '_';
}

static int same_tokens(Spelling first, Spelling second) {
    int after_word = 0;
    while (first.length && second.length) {
        Spelling a = trim(first);
        Spelling b = trim(second);
        if (!a.length || !b.length) return a.length == b.length;
        char byte = a.data[0];
        if (byte != b.data[0]) return 0;
        if (after_word && word_byte(byte) && ((a.data != first.data) != (b.data != second.data))) return 0;
        after_word = word_byte(byte);
        first = (Spelling){a.data + 1, a.length - 1};
        second = (Spelling){b.data + 1, b.length - 1};
    }
    return !trim(first).length && !trim(second).length;
}

static int word_is(Spelling word, const char *expected) {
    return word.length == strlen(expected) && !memcmp(word.data, expected, word.length);
}

static int qualifier(Spelling word) {
    return word_is(word, "const") || word_is(word, "volatile");
}

static Spelling without_parameter_cv(Spelling text) {
    text = trim(text);
    int pointer = 0;
    unsigned depth = 0;
    for (size_t i = 0; i < text.length; ++i) {
        char c = text.data[i];
        if (c == '<' || c == '(' || c == '[') ++depth;
        if ((c == '>' || c == ')' || c == ']') && depth) --depth;
        if (depth) continue;
        if (c == '&' || c == ')' || c == ']') return text;
        if (c == '*') pointer = 1;
    }
    while (text.length) {
        size_t start = text.length;
        while (start && word_byte(text.data[start - 1])) --start;
        if (!qualifier((Spelling){text.data + start, text.length - start})) break;
        text = trim((Spelling){text.data, start});
    }
    if (!pointer) {
        while (text.length) {
            size_t end = 0;
            while (end < text.length && word_byte(text.data[end])) ++end;
            if (!qualifier((Spelling){text.data, end})) break;
            text = trim((Spelling){text.data + end, text.length - end});
        }
    }
    return text;
}

/* Fundamental integer specifiers can omit "int" and appear in any order.
 * Zero means the spelling was something else, such as a typedef or pointer. */
static unsigned integer_specifiers(Spelling text) {
    unsigned sign = 0, short_count = 0, long_count = 0, int_count = 0, char_count = 0;
    text = trim(text);
    if (!text.length) return 0;
    while (text.length) {
        size_t end = 0;
        while (end < text.length && word_byte(text.data[end])) ++end;
        Spelling word = {text.data, end};
        if (word_is(word, "signed") && !sign) sign = 1;
        else if (word_is(word, "unsigned") && !sign) sign = 2;
        else if (word_is(word, "short") && !short_count) ++short_count;
        else if (word_is(word, "long") && long_count < 2) ++long_count;
        else if (word_is(word, "int") && !int_count) ++int_count;
        else if (word_is(word, "char") && !char_count) ++char_count;
        else return 0;
        if (end < text.length && !isspace((unsigned char)text.data[end])) return 0;
        text = trim((Spelling){text.data + end, text.length - end});
    }
    if (char_count) return short_count || long_count || int_count ? 0 : 16 + sign;
    if (short_count && long_count) return 0;
    return 1 + (sign == 2) + 2 * (short_count ? 1 : long_count ? long_count + 1 : 0);
}

static int parameter_matches(const char *actual, Spelling expected) {
    if (!actual) return 0;
    Spelling spelling = without_parameter_cv((Spelling){actual, strlen(actual)});
    expected = without_parameter_cv(expected);
    if (same_tokens(spelling, expected)) return 1;
    unsigned integer = integer_specifiers(spelling);
    return integer && integer == integer_specifiers(expected);
}

static int qualified_equal(const Api *api, Cursor cursor, const uint8_t *text, size_t length) {
    if (cursor.kind == DECL_UNIT) return length == 0;
    if (cursor.kind != DECL_FUNCTION && cursor.kind != DECL_NAMESPACE) return 0;
    size_t start = length;
    while (start && text[start - 1] != ':') --start;
    String spelling = api->getCursorSpelling(cursor);
    const char *value = api->getCString(spelling);
    int matches = value && strlen(value) == length - start && !memcmp(text + start, value, length - start);
    api->disposeString(spelling);
    size_t prefix = start >= 2 ? start - 2 : 0;
    return matches && qualified_equal(api, api->getCursorSemanticParent(cursor), text, prefix);
}

static int signature_matches(const Api *api, Type function, const uint8_t *signature, size_t length) {
    if (!length) return 1;
    if (length < 2 || signature[0] != '(' || signature[length - 1] != ')') return 0;
    size_t start = 1;
    int count = api->getNumArgTypes(function);
    if (count < 0) return 0;
    if (count == 0)
        return !trim((Spelling){(const char *)signature + 1, length - 2}).length
            || word_is(trim((Spelling){(const char *)signature + 1, length - 2}), "void");
    for (int index = 0; index < count; ++index) {
        size_t end = start;
        unsigned depth = 0;
        for (; end < length; ++end) {
            uint8_t byte = signature[end];
            if ((byte == ',' || byte == ')') && !depth) break;
            if (byte == '<' || byte == '(' || byte == '[') ++depth;
            if (byte == '>' || byte == ')' || byte == ']') {
                if (!depth) break;
                --depth;
            }
        }
        if (end >= length || signature[end] != (index + 1 == count ? ')' : ',')) return 0;
        Type type = api->getArgType(function, (unsigned)index);
        String spelling = api->getTypeSpelling(type);
        String canonical = api->getTypeSpelling(api->getCanonicalType(type));
        Spelling expected = {(const char *)signature + start, end - start};
        int matches = parameter_matches(api->getCString(spelling), expected)
            || parameter_matches(api->getCString(canonical), expected);
        api->disposeString(spelling);
        api->disposeString(canonical);
        if (!matches) return 0;
        start = end + (index + 1 < count);
    }
    return start == length - 1;
}

static int match_function_name(const Lookup *lookup, Cursor cursor) {
    const Api *api = &lookup->header->api;
    if (!lookup->infer_name) return qualified_equal(api, cursor, lookup->name, lookup->name_len);
    String name = api->getCursorSpelling(cursor);
    const char *spelling = api->getCString(name);
    int matches = spelling && strlen(spelling) == lookup->name_len
        && !memcmp(spelling, lookup->name, lookup->name_len);
    api->disposeString(name);
    return matches;
}

static unsigned find_function(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    Lookup *lookup = opaque;
    const Api *api = &lookup->header->api;
    if (cursor.kind != DECL_FUNCTION) {
        if (lookup->header->cpp && (cursor.kind == DECL_NAMESPACE || cursor.kind == DECL_UNEXPOSED
            || cursor.kind == DECL_LINKAGE)) return CHILDREN;
        return NEXT;
    }
    if (!match_function_name(lookup, cursor)
        || !signature_matches(api, api->getCursorType(cursor), lookup->signature, lookup->signature_len)) return NEXT;
    Cursor canonical = api->getCanonicalCursor(cursor);
    if (lookup->status == OK && !api->equalCursors(canonical, lookup->cursor)) {
        lookup->status = AMBIGUOUS;
        return BREAK;
    }
    lookup->cursor = canonical;
    lookup->status = OK;
    return NEXT;
}

static uint32_t scalar_type(const Api *api, Type original) {
    Type type = api->getCanonicalType(original);
    for (Type alias = original; alias.kind == CLANG_TYPEDEF || alias.kind == CLANG_ELABORATED;) {
        if (alias.kind == CLANG_ELABORATED) {
            alias = api->Type_getNamedType(alias);
            continue;
        }
        Cursor declaration = api->getTypeDeclaration(alias);
        String spelling = api->getCursorSpelling(declaration);
        const char *name = api->getCString(spelling);
        uint32_t word = 0;
        if (name && (!strcmp(name, "intptr_t") || !strcmp(name, "ptrdiff_t"))) word = ABI_ISIZE;
        if (name && (!strcmp(name, "uintptr_t") || !strcmp(name, "size_t"))) word = ABI_USIZE;
        api->disposeString(spelling);
        if (word && api->Type_getSizeOf(type) == (long long)sizeof(uintptr_t)) return word;
        alias = api->getTypedefDeclUnderlyingType(declaration);
    }
    if (type.kind == CLANG_ENUM)
        type = api->getCanonicalType(api->getEnumDeclIntegerType(api->getTypeDeclaration(type)));
    if (type.kind == CLANG_VOID) return ABI_VOID;
    if (type.kind == CLANG_BOOL) return ABI_BOOL;
    if (type.kind == CLANG_FLOAT) return ABI_F32;
    if (type.kind == CLANG_DOUBLE) return ABI_F64;
    if (type.kind == CLANG_POINTER) {
        unsigned inner = api->getPointeeType(type).kind;
        return inner == CLANG_FUNCTION_PROTO || inner == CLANG_FUNCTION_NOPROTO ? 0 : ABI_POINTER;
    }
    int is_unsigned = type.kind == CLANG_CHAR_U || type.kind == CLANG_UCHAR
        || (type.kind > CLANG_CHAR32 && type.kind <= CLANG_ULONG_LONG);
    int is_signed = type.kind >= CLANG_CHAR_S && type.kind <= CLANG_LONG_LONG && type.kind != CLANG_WCHAR;
    if (!is_unsigned && !is_signed) return 0;
    uint32_t base = is_unsigned ? ABI_U8 : ABI_I8;
    switch (api->Type_getSizeOf(type)) {
    case 1: return base;
    case 2: return base + 1;
    case 4: return base + 2;
    case 8: return base + 3;
    default: return 0;
    }
}

static Type callback_function(const Api *api, Type original) {
    Type type = original;
    while (type.kind == CLANG_TYPEDEF || type.kind == CLANG_ELABORATED) {
        type = type.kind == CLANG_TYPEDEF ? api->getTypedefDeclUnderlyingType(api->getTypeDeclaration(type))
                                        : api->Type_getNamedType(type);
    }
    if (type.kind == CLANG_POINTER) {
        /* Canonicalizing the pointer erases the prototype's parameter typedefs. */
        Type function = api->getPointeeType(type);
        while (function.kind == CLANG_TYPEDEF || function.kind == CLANG_ELABORATED) {
            function = function.kind == CLANG_TYPEDEF ? api->getTypedefDeclUnderlyingType(api->getTypeDeclaration(function))
                                                     : api->Type_getNamedType(function);
        }
        if (function.kind == CLANG_FUNCTION_PROTO || function.kind == CLANG_FUNCTION_NOPROTO) return function;
    }
    type = api->getCanonicalType(original);
    return type.kind == CLANG_POINTER ? api->getPointeeType(type) : type;
}

static int callback_arity(const Api *api, Type function) {
    if (function.kind != CLANG_FUNCTION_PROTO || api->isFunctionTypeVariadic(function)) return -1;
    unsigned convention = api->getFunctionTypeCallingConv(function);
    if (convention != CALL_C && convention != CALL_WIN64) return -1;
    int count = api->getNumArgTypes(function);
    if (!scalar_type(api, api->getResultType(function))) return -1;
    for (int i = 0; i < count; ++i)
        if (scalar_type(api, api->getArgType(function, (unsigned)i)) <= ABI_VOID) return -1;
    return count;
}

static uint32_t abi_type(const Header *header, Type original) {
    const Api *api = &header->api;
    uint32_t scalar = scalar_type(api, original);
    if (scalar || header->cpp) return scalar;
    Type function = callback_function(api, original);
    if (api->getCanonicalType(original).kind != CLANG_POINTER) return 0;
    if (function.kind == CLANG_FUNCTION_PROTO || function.kind == CLANG_FUNCTION_NOPROTO)
        return callback_arity(api, function) >= 0 ? ABI_CALLBACK : ABI_POINTER;
    return 0;
}

uint32_t zdev_foreign_select(uint8_t *opaque, uint8_t *name, uintptr_t length,
                            uint8_t *signature, uintptr_t signature_len, uint32_t infer_name) {
    Header *header = (Header *)opaque;
    Lookup lookup = {0};
    lookup.header = header;
    lookup.name = name;
    lookup.name_len = length;
    if (length >= 2 && name[0] == ':' && name[1] == ':') {
        lookup.name += 2;
        lookup.name_len -= 2;
    }
    lookup.signature = signature;
    lookup.signature_len = signature_len;
    lookup.infer_name = infer_name != 0;
    lookup.status = MISSING;
    Api *api = &header->api;
    api->visitChildren(api->getTranslationUnitCursor(header->unit), find_function, &lookup);
    if (lookup.status != OK) return lookup.status;
    if (!header->cpp && api->getCursorLinkage(lookup.cursor) != EXTERNAL_LINKAGE) return TYPE;
    Type function = api->getCursorType(lookup.cursor);
    unsigned convention = api->getFunctionTypeCallingConv(function);
    int count = api->getNumArgTypes(function);
    if (count < 0 || function.kind == CLANG_FUNCTION_NOPROTO || api->isFunctionTypeVariadic(function)
        || (convention != CALL_C && convention != CALL_WIN64))
        return TYPE;
    if (header->cpp) {
        if (api->getCursorAvailability(lookup.cursor) >= AVAILABILITY_UNAVAILABLE) return UNAVAILABLE;
        int exception = api->getExceptionSpecificationType(function);
        if (exception != EXCEPTION_EMPTY && exception != EXCEPTION_NOEXCEPT && exception != EXCEPTION_NOTHROW)
            return THROWING;
    }
    if (!abi_type(header, api->getResultType(function))) return TYPE;
    for (int i = 0; i < count; ++i)
        if (abi_type(header, api->getArgType(function, (unsigned)i)) <= ABI_VOID) return TYPE;
    header->selected = function;
    header->declaration = lookup.cursor;
    return OK;
}

uintptr_t zdev_foreign_arity(uint8_t *opaque) {
    Header *header = (Header *)opaque;
    return (uintptr_t)header->api.getNumArgTypes(header->selected);
}

static Type selected_type(const Header *header, uintptr_t slot) {
    return slot ? header->api.getArgType(header->selected, (unsigned)(slot - 1))
                : header->api.getResultType(header->selected);
}

uint32_t zdev_foreign_type(uint8_t *opaque, uintptr_t slot) {
    Header *header = (Header *)opaque;
    return abi_type(header, selected_type(header, slot));
}

uintptr_t zdev_foreign_callback_arity(uint8_t *opaque, uintptr_t slot) {
    Header *header = (Header *)opaque;
    Type function = callback_function(&header->api, selected_type(header, slot));
    return (uintptr_t)callback_arity(&header->api, function);
}

uint32_t zdev_foreign_callback_type(uint8_t *opaque, uintptr_t slot, uintptr_t argument) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Type function = callback_function(api, selected_type(header, slot));
    Type type = argument ? api->getArgType(function, (unsigned)(argument - 1)) : api->getResultType(function);
    return scalar_type(api, type);
}

static uintptr_t copy_output(const char *text, uint8_t *out, uintptr_t capacity) {
    if (!text) return 0;
    size_t length = strlen(text);
    if (length > capacity) return 0;
    memcpy(out, text, length);
    return length;
}

static size_t qualified_name(const Api *api, Cursor cursor, uint8_t *out, size_t capacity) {
    if (cursor.kind == DECL_UNIT) return 0;
    if (cursor.kind != DECL_FUNCTION && cursor.kind != DECL_NAMESPACE) return SIZE_MAX;
    size_t prefix = qualified_name(api, api->getCursorSemanticParent(cursor), out, capacity);
    if (prefix == SIZE_MAX || (prefix && capacity - prefix < 2)) return SIZE_MAX;
    if (prefix) {
        out[prefix++] = ':';
        out[prefix++] = ':';
    }
    String spelling = api->getCursorSpelling(cursor);
    size_t length = copy_output(api->getCString(spelling), out + prefix, capacity - prefix);
    api->disposeString(spelling);
    return length ? prefix + length : SIZE_MAX;
}

uintptr_t zdev_foreign_name(uint8_t *opaque, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    size_t length = qualified_name(&header->api, header->declaration, out, capacity);
    return length == SIZE_MAX ? 0 : length;
}

uintptr_t zdev_foreign_path(uint8_t *opaque, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    return copy_output(header->path, out, capacity);
}

uintptr_t zdev_foreign_spelling(uint8_t *opaque, uintptr_t slot, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    String text = api->getTypeSpelling(api->getCanonicalType(selected_type(header, slot)));
    uintptr_t length = copy_output(api->getCString(text), out, capacity);
    api->disposeString(text);
    return length;
}
