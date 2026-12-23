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
    X(String, getTypedefName, (Type)) \
    X(unsigned, Cursor_isInlineNamespace, (Cursor)) \
    X(unsigned, Cursor_isAnonymous, (Cursor)) \
    X(Cursor, getCursorLexicalParent, (Cursor)) \
    X(Cursor, getCursorReferenced, (Cursor)) \
    X(unsigned, getNumOverloadedDecls, (Cursor)) \
    X(Cursor, getOverloadedDecl, (Cursor, unsigned)) \
    X(Cursor, getCursorDefinition, (Cursor)) \
    X(Cursor, Cursor_getArgument, (Cursor, unsigned)) \
    X(SourceLocation, getCursorLocation, (Cursor)) \
    X(void, getSpellingLocation, (SourceLocation, void **, unsigned *, unsigned *, unsigned *)) \
    X(int, Cursor_isNull, (Cursor)) \
    X(Cursor, getNullCursor, (void)) \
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
    DECL_UNEXPOSED = 1, DECL_FUNCTION = 8, DECL_TYPEDEF = 20, DECL_NAMESPACE = 22, DECL_LINKAGE = 23,
    DECL_NAMESPACE_ALIAS = 33, DECL_USING_DIRECTIVE = 34, DECL_USING_DECL = 35, DECL_TYPE_ALIAS = 36,
    REF_TYPE = 43, REF_BASE_SPEC = 44, REF_NAMESPACE = 46, REF_OVERLOADED_DECL = 49,
    DECL_UNIT = 350,
    ERROR_DIAGNOSTIC = 3, AVAILABILITY_UNAVAILABLE = 2, EXTERNAL_LINKAGE = 4, CALL_C = 1, CALL_WIN64 = 10,
    BREAK = 0, NEXT = 1, CHILDREN = 2,
    EXCEPTION_EMPTY = 1, EXCEPTION_NOEXCEPT = 4, EXCEPTION_NOTHROW = 9,
    CLANG_VOID = 2, CLANG_BOOL = 3, CLANG_CHAR_U = 4, CLANG_UCHAR = 5,
    CLANG_CHAR32 = 7, CLANG_USHORT = 8, CLANG_UINT = 9, CLANG_ULONG = 10, CLANG_ULONG_LONG = 11,
    CLANG_CHAR_S = 13, CLANG_SCHAR = 14, CLANG_WCHAR = 15, CLANG_SHORT = 16, CLANG_INT = 17,
    CLANG_LONG = 18, CLANG_LONG_LONG = 19, CLANG_FLOAT = 21, CLANG_DOUBLE = 22, CLANG_POINTER = 101,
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

typedef struct { Cursor *items; size_t len; size_t cap; } CursorVec;
typedef struct { size_t *items; size_t len; size_t cap; } AstPath;
typedef struct { Cursor key; CursorVec values; } AttachedEntry;
typedef struct { AttachedEntry *items; size_t len; size_t cap; } AttachedMap;

static int cursor_missing(const Api *api, Cursor c) {
    return api->Cursor_isNull(c) || (c.kind >= 70 && c.kind <= 73);
}

static int cursor_vec_push(CursorVec *vec, Cursor item) {
    if (vec->len == vec->cap) {
        size_t next = vec->cap ? vec->cap * 2 : 8;
        Cursor *buf = realloc(vec->items, next * sizeof *buf);
        if (!buf) return 0;
        vec->items = buf;
        vec->cap = next;
    }
    vec->items[vec->len++] = item;
    return 1;
}

static int cursor_vec_contains(const Api *api, const CursorVec *vec, Cursor item) {
    for (size_t i = 0; i < vec->len; ++i)
        if (api->equalCursors(vec->items[i], item)) return 1;
    return 0;
}

static int ast_path_push(AstPath *path, size_t item) {
    if (path->len == path->cap) {
        size_t next = path->cap ? path->cap * 2 : 8;
        size_t *buf = realloc(path->items, next * sizeof *buf);
        if (!buf) return 0;
        path->items = buf;
        path->cap = next;
    }
    path->items[path->len++] = item;
    return 1;
}

static int ast_path_le(const AstPath *a, const AstPath *b) {
    size_t n = a->len < b->len ? a->len : b->len;
    for (size_t i = 0; i < n; ++i) {
        if (a->items[i] < b->items[i]) return 1;
        if (a->items[i] > b->items[i]) return 0;
    }
    return a->len <= b->len;
}

static void attached_map_free(AttachedMap *map) {
    for (size_t i = 0; i < map->len; ++i) free(map->items[i].values.items);
    free(map->items);
}

static CursorVec *attached_map_find(const Api *api, AttachedMap *map, Cursor key) {
    for (size_t i = 0; i < map->len; ++i)
        if (api->equalCursors(map->items[i].key, key)) return &map->items[i].values;
    return NULL;
}

static int attached_map_push(const Api *api, AttachedMap *map, Cursor key, Cursor value) {
    CursorVec *existing = attached_map_find(api, map, key);
    if (existing) return cursor_vec_push(existing, value);
    if (map->len == map->cap) {
        size_t next = map->cap ? map->cap * 2 : 8;
        AttachedEntry *buf = realloc(map->items, next * sizeof *buf);
        if (!buf) return 0;
        map->items = buf;
        map->cap = next;
    }
    map->items[map->len].key = key;
    map->items[map->len].values = (CursorVec){0};
    if (!cursor_vec_push(&map->items[map->len].values, value)) return 0;
    ++map->len;
    return 1;
}

static int cursor_name_is(const Api *api, Cursor cursor, const char *expected) {
    String text = api->getCursorSpelling(cursor);
    const char *spelling = api->getCString(text);
    int matches = spelling && !strcmp(spelling, expected);
    api->disposeString(text);
    return matches;
}

static int cursor_name_eq(const Api *api, Cursor cursor, const char *expected, size_t length) {
    String text = api->getCursorSpelling(cursor);
    const char *spelling = api->getCString(text);
    int matches = spelling && strlen(spelling) == length && !memcmp(spelling, expected, length);
    api->disposeString(text);
    return matches;
}

static int typedef_decl_kind(unsigned kind) {
    return kind == DECL_TYPEDEF || kind == DECL_TYPE_ALIAS || kind == DECL_USING_DECL;
}

static unsigned collect_children_visitor(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    CursorVec *vec = opaque;
    return cursor_vec_push(vec, cursor) ? NEXT : BREAK;
}

static void collect_children(const Api *api, Cursor parent, CursorVec *out) {
    api->visitChildren(parent, collect_children_visitor, out);
}

static Cursor semantic_scope(const Api *api, Cursor entity) {
    for (;;) {
        entity = api->getCursorSemanticParent(entity);
        if (cursor_missing(api, entity)) return api->getNullCursor();
        if (entity.kind != DECL_LINKAGE) return entity;
    }
}

static int is_std_namespace(const Api *api, Cursor tu, Cursor entity) {
    if (entity.kind != DECL_NAMESPACE || !cursor_name_is(api, entity, "std")) return 0;
    Cursor parent = semantic_scope(api, entity);
    return !cursor_missing(api, parent) && api->equalCursors(parent, tu);
}

static int standard_typedef_scope(const Api *api, Cursor tu, Cursor declaration) {
    if (declaration.kind != DECL_TYPEDEF && declaration.kind != DECL_TYPE_ALIAS) return 0;
    Cursor scope = semantic_scope(api, declaration);
    if (cursor_missing(api, scope)) return 0;
    if (api->equalCursors(scope, tu)) return 1;
    while (scope.kind == DECL_NAMESPACE && api->Cursor_isInlineNamespace(scope) && !api->Cursor_isAnonymous(scope)) {
        scope = api->getCursorSemanticParent(scope);
        if (cursor_missing(api, scope)) return 0;
    }
    return is_std_namespace(api, tu, scope);
}

static Cursor follow_using_declarations(const Api *api, Cursor declaration, const char *name) {
    CursorVec visited = {0};
    Cursor result = api->getNullCursor();
    while (declaration.kind == DECL_USING_DECL) {
        if (cursor_vec_contains(api, &visited, declaration)) goto done;
        if (!cursor_vec_push(&visited, declaration)) goto done;
        Cursor reference = api->getCursorReferenced(declaration);
        if (cursor_missing(api, reference)) goto done;
        if (reference.kind == REF_OVERLOADED_DECL) {
            unsigned count = api->getNumOverloadedDecls(reference);
            Cursor found = api->getNullCursor();
            for (unsigned i = 0; i < count; ++i) {
                Cursor cand = api->getOverloadedDecl(reference, i);
                if (typedef_decl_kind(cand.kind) && cursor_name_is(api, cand, name)) {
                    found = cand;
                    break;
                }
            }
            if (cursor_missing(api, found)) goto done;
            declaration = found;
        } else {
            declaration = reference;
        }
    }
    result = declaration;
done:
    free(visited.items);
    return result;
}

typedef struct {
    const Api *api;
    Cursor target;
    size_t index;
    int found;
} ChildIndexSearch;

static unsigned find_child_index_visitor(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    ChildIndexSearch *search = opaque;
    if (search->api->equalCursors(cursor, search->target)) {
        search->found = 1;
        return BREAK;
    }
    ++search->index;
    return NEXT;
}

static int compute_ast_path(const Api *api, Cursor tu, Cursor entity, AstPath *path) {
    path->len = 0;
    for (unsigned depth = 0; !api->equalCursors(entity, tu); ++depth) {
        if (depth >= 256 || cursor_missing(api, entity)) return 0;
        Cursor parent = api->getCursorLexicalParent(entity);
        if (cursor_missing(api, parent)) return 0;
        ChildIndexSearch search = {api, entity, 0, 0};
        api->visitChildren(parent, find_child_index_visitor, &search);
        if (!search.found || !ast_path_push(path, search.index)) return 0;
        entity = parent;
    }
    for (size_t i = 0; i < path->len / 2; ++i) {
        size_t tmp = path->items[i];
        path->items[i] = path->items[path->len - 1 - i];
        path->items[path->len - 1 - i] = tmp;
    }
    return 1;
}

static Cursor namespace_target(const Api *api, Cursor entity) {
    for (unsigned depth = 0; entity.kind == DECL_NAMESPACE_ALIAS; ++depth) {
        if (depth >= 64) return api->getNullCursor();
        CursorVec children = {0};
        collect_children(api, entity, &children);
        Cursor next = api->getNullCursor();
        for (size_t i = children.len; i > 0; --i) {
            if (children.items[i - 1].kind == REF_NAMESPACE) {
                next = api->getCursorReferenced(children.items[i - 1]);
                break;
            }
        }
        free(children.items);
        if (cursor_missing(api, next)) return api->getNullCursor();
        entity = next;
    }
    return entity.kind == DECL_NAMESPACE ? entity : api->getNullCursor();
}

static void collect_declarations(const Api *api, Cursor scope, CursorVec *out) {
    CursorVec children = {0};
    collect_children(api, scope, &children);
    for (size_t i = 0; i < children.len; ++i) {
        Cursor child = children.items[i];
        if (child.kind == DECL_LINKAGE) {
            collect_declarations(api, child, out);
        } else {
            cursor_vec_push(out, child);
        }
    }
    free(children.items);
}

static void scope_members(const Api *api, Cursor tu, Cursor scope, CursorVec *out) {
    if (cursor_missing(api, scope)) return;
    if (scope.kind != DECL_NAMESPACE) {
        collect_declarations(api, scope, out);
        return;
    }
    Cursor canonical = api->getCanonicalCursor(scope);
    Cursor parent = semantic_scope(api, scope);
    if (cursor_missing(api, parent)) return;
    CursorVec parent_members = {0};
    if (api->equalCursors(parent, tu)) {
        collect_declarations(api, parent, &parent_members);
    } else {
        scope_members(api, tu, parent, &parent_members);
    }
    for (size_t i = 0; i < parent_members.len; ++i) {
        Cursor entity = parent_members.items[i];
        if (entity.kind == DECL_NAMESPACE && api->equalCursors(api->getCanonicalCursor(entity), canonical)) {
            collect_declarations(api, entity, out);
        }
    }
    free(parent_members.items);
}

static void transparent_members(const Api *api, Cursor tu, const AstPath *origin_path, Cursor root_scope, const char *name, CursorVec *out) {
    CursorVec pending = {0};
    CursorVec visited = {0};
    AstPath member_path = {0};
    cursor_vec_push(&pending, root_scope);
    while (pending.len) {
        Cursor scope = pending.items[--pending.len];
        Cursor canonical = api->getCanonicalCursor(scope);
        if (cursor_vec_contains(api, &visited, canonical)) continue;
        cursor_vec_push(&visited, canonical);
        CursorVec members = {0};
        scope_members(api, tu, scope, &members);
        for (size_t i = 0; i < members.len; ++i) {
            Cursor member = members.items[i];
            int is_inline_ns = member.kind == DECL_NAMESPACE && api->Cursor_isInlineNamespace(member);
            int relevant = (member.kind == DECL_NAMESPACE && (is_inline_ns || api->Cursor_isAnonymous(member)))
                || member.kind == REF_BASE_SPEC
                || member.kind == DECL_USING_DIRECTIVE
                || (typedef_decl_kind(member.kind) && cursor_name_is(api, member, name));
            if (!relevant) continue;
            if (!compute_ast_path(api, tu, member, &member_path) || !ast_path_le(&member_path, origin_path)) continue;
            if (is_inline_ns) {
                cursor_vec_push(&pending, member);
            } else {
                cursor_vec_push(out, member);
            }
        }
        free(members.items);
    }
    free(pending.items);
    free(visited.items);
    free(member_path.items);
}

static void collect_directive_targets(const Api *api, const CursorVec *members, CursorVec *out) {
    for (size_t i = 0; i < members->len; ++i) {
        Cursor member = members->items[i];
        if (member.kind == DECL_NAMESPACE && api->Cursor_isAnonymous(member)) {
            cursor_vec_push(out, member);
        } else if (member.kind == DECL_USING_DIRECTIVE) {
            CursorVec children = {0};
            collect_children(api, member, &children);
            for (size_t j = children.len; j > 0; --j) {
                if (children.items[j - 1].kind == REF_NAMESPACE) {
                    Cursor target = namespace_target(api, api->getCursorReferenced(children.items[j - 1]));
                    if (!cursor_missing(api, target)) cursor_vec_push(out, target);
                    break;
                }
            }
            free(children.items);
        }
    }
}

static void direct_candidates(const Api *api, Cursor tu, const AstPath *origin_path, const CursorVec *members, const char *name, CursorVec *bases, CursorVec *out) {
    CursorVec local = {0};
    for (size_t i = 0; i < members->len; ++i) {
        Cursor entity = members->items[i];
        if (typedef_decl_kind(entity.kind) && cursor_name_is(api, entity, name)) {
            cursor_vec_push(&local, entity);
        }
    }
    if (local.len) {
        for (size_t i = 0; i < local.len; ++i) cursor_vec_push(out, local.items[i]);
        free(local.items);
        return;
    }
    free(local.items);
    for (size_t i = 0; i < members->len; ++i) {
        Cursor entity = members->items[i];
        if (entity.kind != REF_BASE_SPEC) continue;
        Cursor decl = api->getTypeDeclaration(api->getCanonicalType(api->getCursorType(entity)));
        if (cursor_missing(api, decl)) continue;
        Cursor base = api->getCursorDefinition(decl);
        if (cursor_missing(api, base)) continue;
        Cursor canonical = api->getCanonicalCursor(base);
        if (cursor_vec_contains(api, bases, canonical)) continue;
        cursor_vec_push(bases, canonical);
        CursorVec base_members = {0};
        transparent_members(api, tu, origin_path, base, name, &base_members);
        direct_candidates(api, tu, origin_path, &base_members, name, bases, out);
        free(base_members.items);
    }
}

static void qualified_candidates(const Api *api, Cursor tu, const AstPath *origin_path, Cursor scope, const char *name, CursorVec *visited, CursorVec *out) {
    Cursor canonical = api->getCanonicalCursor(scope);
    if (cursor_vec_contains(api, visited, canonical)) return;
    cursor_vec_push(visited, canonical);
    CursorVec members = {0};
    transparent_members(api, tu, origin_path, scope, name, &members);
    CursorVec bases = {0};
    CursorVec direct = {0};
    direct_candidates(api, tu, origin_path, &members, name, &bases, &direct);
    free(bases.items);
    if (direct.len) {
        for (size_t i = 0; i < direct.len; ++i) cursor_vec_push(out, direct.items[i]);
        free(direct.items);
        free(members.items);
        return;
    }
    free(direct.items);
    CursorVec targets = {0};
    collect_directive_targets(api, &members, &targets);
    free(members.items);
    for (size_t i = 0; i < targets.len; ++i) {
        qualified_candidates(api, tu, origin_path, targets.items[i], name, visited, out);
    }
    free(targets.items);
}

static Cursor common_enclosing_scope(const Api *api, Cursor source, Cursor target) {
    CursorVec target_scopes = {0};
    for (Cursor cur = target; !cursor_missing(api, cur); cur = semantic_scope(api, cur)) {
        cursor_vec_push(&target_scopes, api->getCanonicalCursor(cur));
    }
    Cursor found = api->getNullCursor();
    for (Cursor cur = source; !cursor_missing(api, cur); cur = semantic_scope(api, cur)) {
        Cursor canonical = api->getCanonicalCursor(cur);
        if (cursor_vec_contains(api, &target_scopes, canonical)) {
            found = canonical;
            break;
        }
    }
    free(target_scopes.items);
    return found;
}

static Cursor resolve_candidates(const Api *api, const CursorVec *candidates, const char *name) {
    if (!candidates->len) return api->getNullCursor();
    Cursor first = follow_using_declarations(api, candidates->items[0], name);
    if (cursor_missing(api, first)) return api->getNullCursor();
    first = api->getCanonicalCursor(first);
    for (size_t i = 1; i < candidates->len; ++i) {
        Cursor next = follow_using_declarations(api, candidates->items[i], name);
        if (cursor_missing(api, next)) return api->getNullCursor();
        next = api->getCanonicalCursor(next);
        if (!api->equalCursors(first, next)) return api->getNullCursor();
    }
    return first;
}

static Cursor unqualified_using_lookup(const Api *api, Cursor tu, const AstPath *origin_path, Cursor origin, const char *name) {
    AttachedMap attached = {0};
    Cursor result = api->getNullCursor();
    for (Cursor scope = semantic_scope(api, origin); !cursor_missing(api, scope); scope = semantic_scope(api, scope)) {
        CursorVec members = {0};
        transparent_members(api, tu, origin_path, scope, name, &members);
        CursorVec pending = {0};
        CursorVec visited = {0};
        collect_directive_targets(api, &members, &pending);
        while (pending.len) {
            Cursor nominated = api->getCanonicalCursor(pending.items[--pending.len]);
            if (cursor_vec_contains(api, &visited, nominated)) continue;
            cursor_vec_push(&visited, nominated);
            Cursor common = common_enclosing_scope(api, scope, nominated);
            if (!cursor_missing(api, common)) attached_map_push(api, &attached, common, nominated);
            CursorVec nom_members = {0};
            transparent_members(api, tu, origin_path, nominated, name, &nom_members);
            collect_directive_targets(api, &nom_members, &pending);
            free(nom_members.items);
        }
        free(pending.items);
        free(visited.items);
        CursorVec bases = {0};
        CursorVec candidates = {0};
        direct_candidates(api, tu, origin_path, &members, name, &bases, &candidates);
        free(bases.items);
        free(members.items);
        CursorVec *nominated_list = attached_map_find(api, &attached, api->getCanonicalCursor(scope));
        if (nominated_list) {
            for (size_t i = 0; i < nominated_list->len; ++i) {
                CursorVec nom_members = {0};
                CursorVec nom_bases = {0};
                transparent_members(api, tu, origin_path, nominated_list->items[i], name, &nom_members);
                direct_candidates(api, tu, origin_path, &nom_members, name, &nom_bases, &candidates);
                free(nom_bases.items);
                free(nom_members.items);
            }
            nominated_list->len = 0;
        }
        if (candidates.len) {
            result = resolve_candidates(api, &candidates, name);
            free(candidates.items);
            break;
        }
        free(candidates.items);
    }
    attached_map_free(&attached);
    return result;
}

static Cursor lookup_using_type(const Api *api, Cursor tu, Type ty, Cursor origin, const char *name) {
    String display = api->getTypeSpelling(ty);
    const char *text = api->getCString(display);
    Spelling qualified = {NULL, 0};
    if (text) {
        Spelling rest = {text, strlen(text)};
        while (rest.length) {
            rest = trim(rest);
            if (!rest.length) break;
            size_t end = 0;
            while (end < rest.length && !isspace((unsigned char)rest.data[end])) ++end;
            Spelling word = {rest.data, end};
            if (!qualifier(word)) {
                qualified = word;
                break;
            }
            rest = (Spelling){rest.data + end, rest.length - end};
        }
    }
    Cursor result = api->getNullCursor();
    if (!qualified.length) goto done;
    int is_plain = word_is(qualified, name);
    if (is_plain) {
        CursorVec children = {0};
        collect_children(api, origin, &children);
        for (size_t i = 0; i < children.len; ++i) {
            if (children.items[i].kind != REF_TYPE) continue;
            Cursor ref = api->getCursorReferenced(children.items[i]);
            if (!cursor_missing(api, ref) && cursor_name_is(api, ref, name)) {
                result = ref;
                break;
            }
        }
        free(children.items);
        if (!cursor_missing(api, result)) goto done;
    }
    AstPath origin_path = {0};
    if (!compute_ast_path(api, tu, origin, &origin_path)) goto done;
    size_t split = qualified.length;
    for (size_t i = qualified.length; i >= 2; --i) {
        if (qualified.data[i - 2] == ':' && qualified.data[i - 1] == ':') {
            split = i - 2;
            break;
        }
    }
    if (split != qualified.length) {
        Spelling selected = {qualified.data + split + 2, qualified.length - split - 2};
        if (!word_is(selected, name)) {
            free(origin_path.items);
            goto done;
        }
        Cursor scope = api->getNullCursor();
        if (split == 0) {
            scope = tu;
        } else {
            size_t seg_start = split;
            while (seg_start > 0 && qualified.data[seg_start - 1] != ':') --seg_start;
            const char *qual = qualified.data + seg_start;
            size_t qual_len = split - seg_start;
            CursorVec children = {0};
            collect_children(api, origin, &children);
            for (size_t i = children.len; i > 0; --i) {
                if (children.items[i - 1].kind == REF_NAMESPACE && cursor_name_eq(api, children.items[i - 1], qual, qual_len)) {
                    scope = namespace_target(api, api->getCursorReferenced(children.items[i - 1]));
                    break;
                }
            }
            free(children.items);
        }
        if (!cursor_missing(api, scope)) {
            CursorVec visited = {0};
            CursorVec candidates = {0};
            qualified_candidates(api, tu, &origin_path, scope, name, &visited, &candidates);
            result = resolve_candidates(api, &candidates, name);
            free(candidates.items);
            free(visited.items);
        }
    } else if (is_plain) {
        result = unqualified_using_lookup(api, tu, &origin_path, origin, name);
    }
    free(origin_path.items);
done:
    api->disposeString(display);
    return result;
}

static uint32_t pointer_sized_typedef(const Api *api, Cursor tu, Type ty, Cursor origin) {
    String name_str = api->getTypedefName(ty);
    const char *name = api->getCString(name_str);
    uint32_t word = 0;
    if (!name || (strcmp(name, "size_t") && strcmp(name, "ptrdiff_t"))) goto done;
    Type named = ty.kind == CLANG_ELABORATED ? api->Type_getNamedType(ty) : ty;
    Cursor declaration = api->getTypeDeclaration(named);
    if (cursor_missing(api, declaration) && !cursor_missing(api, origin)) {
        declaration = lookup_using_type(api, tu, ty, origin, name);
    }
    if (cursor_missing(api, declaration)) goto done;
    declaration = follow_using_declarations(api, declaration, name);
    if (cursor_missing(api, declaration) || !cursor_name_is(api, declaration, name)) goto done;
    if (!standard_typedef_scope(api, tu, declaration)) goto done;
    Type canonical = api->getCanonicalType(ty);
    uint32_t candidate = 0;
    if (!strcmp(name, "ptrdiff_t")) {
        if (canonical.kind == CLANG_SCHAR || canonical.kind == CLANG_SHORT || canonical.kind == CLANG_INT
            || canonical.kind == CLANG_LONG || canonical.kind == CLANG_LONG_LONG) {
            candidate = ABI_ISIZE;
        }
    } else {
        if (canonical.kind == CLANG_UCHAR || canonical.kind == CLANG_USHORT || canonical.kind == CLANG_UINT
            || canonical.kind == CLANG_ULONG || canonical.kind == CLANG_ULONG_LONG) {
            candidate = ABI_USIZE;
        }
    }
    if (!candidate) goto done;
    Type underlying = api->getCanonicalType(api->getTypedefDeclUnderlyingType(declaration));
    if (underlying.kind != canonical.kind) goto done;
    if (api->Type_getSizeOf(canonical) == (long long)sizeof(uintptr_t)) word = candidate;
done:
    api->disposeString(name_str);
    return word;
}

static uint32_t scalar_type(const Header *header, Type original, Cursor origin) {
    const Api *api = &header->api;
    uint32_t word = pointer_sized_typedef(api, api->getTranslationUnitCursor(header->unit), original, origin);
    if (word) return word;
    Type type = api->getCanonicalType(original);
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

static int callback_arity(const Header *header, Type function) {
    const Api *api = &header->api;
    if (function.kind != CLANG_FUNCTION_PROTO || api->isFunctionTypeVariadic(function)) return -1;
    unsigned convention = api->getFunctionTypeCallingConv(function);
    if (convention != CALL_C && convention != CALL_WIN64) return -1;
    int count = api->getNumArgTypes(function);
    Cursor null_cursor = api->getNullCursor();
    if (!scalar_type(header, api->getResultType(function), null_cursor)) return -1;
    for (int i = 0; i < count; ++i)
        if (scalar_type(header, api->getArgType(function, (unsigned)i), null_cursor) <= ABI_VOID) return -1;
    return count;
}

static uint32_t abi_type(const Header *header, Type original, Cursor origin) {
    const Api *api = &header->api;
    uint32_t scalar = scalar_type(header, original, origin);
    if (scalar || header->cpp) return scalar;
    Type function = callback_function(api, original);
    if (api->getCanonicalType(original).kind != CLANG_POINTER) return 0;
    if (function.kind == CLANG_FUNCTION_PROTO || function.kind == CLANG_FUNCTION_NOPROTO)
        return callback_arity(header, function) >= 0 ? ABI_CALLBACK : ABI_POINTER;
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
    if (!abi_type(header, api->getResultType(function), lookup.cursor)) return TYPE;
    for (int i = 0; i < count; ++i)
        if (abi_type(header, api->getArgType(function, (unsigned)i), api->Cursor_getArgument(lookup.cursor, (unsigned)i)) <= ABI_VOID) return TYPE;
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
    Cursor origin = slot ? header->api.Cursor_getArgument(header->declaration, (unsigned)(slot - 1)) : header->declaration;
    return abi_type(header, selected_type(header, slot), origin);
}

uintptr_t zdev_foreign_callback_arity(uint8_t *opaque, uintptr_t slot) {
    Header *header = (Header *)opaque;
    Type function = callback_function(&header->api, selected_type(header, slot));
    return (uintptr_t)callback_arity(header, function);
}

uint32_t zdev_foreign_callback_type(uint8_t *opaque, uintptr_t slot, uintptr_t argument) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Type function = callback_function(api, selected_type(header, slot));
    Type type = argument ? api->getArgType(function, (unsigned)(argument - 1)) : api->getResultType(function);
    return scalar_type(header, type, api->getNullCursor());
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

uintptr_t zdev_foreign_decl_file(uint8_t *opaque, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    void *file = NULL;
    unsigned line = 0, col = 0, offset = 0;
    api->getSpellingLocation(api->getCursorLocation(header->declaration), &file, &line, &col, &offset);
    if (!file) return copy_output(header->path, out, capacity);
    String name_str = api->getFileName(file);
    const char *name = api->getCString(name_str);
    uintptr_t length = 0;
    if (name && *name) {
        char *resolved = absolute_path(name);
        if (resolved) {
            length = copy_output(resolved, out, capacity);
            free(resolved);
        } else {
            length = copy_output(name, out, capacity);
        }
    } else {
        length = copy_output(header->path, out, capacity);
    }
    api->disposeString(name_str);
    return length;
}

uint32_t zdev_foreign_decl_location(uint8_t *opaque, uint32_t *line_out, uint32_t *col_out, uint32_t *offset_out) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    void *file = NULL;
    unsigned line = 0, col = 0, offset = 0;
    api->getSpellingLocation(api->getCursorLocation(header->declaration), &file, &line, &col, &offset);
    if (line_out) *line_out = (uint32_t)line;
    if (col_out) *col_out = (uint32_t)col;
    if (offset_out) *offset_out = (uint32_t)offset;
    return file != NULL ? 1u : 0u;
}

uintptr_t zdev_foreign_param_name(uint8_t *opaque, uintptr_t index, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Cursor arg = api->Cursor_getArgument(header->declaration, (unsigned)index);
    if (cursor_missing(api, arg)) return 0;
    String spelling = api->getCursorSpelling(arg);
    uintptr_t length = copy_output(api->getCString(spelling), out, capacity);
    api->disposeString(spelling);
    return length;
}

uintptr_t zdev_foreign_spelling(uint8_t *opaque, uintptr_t slot, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    String text = api->getTypeSpelling(api->getCanonicalType(selected_type(header, slot)));
    uintptr_t length = copy_output(api->getCString(text), out, capacity);
    api->disposeString(text);
    return length;
}
