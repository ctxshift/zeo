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
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <sys/stat.h>
#include <time.h>
typedef void *Library;
#define SYMBOL dlsym
#define CLOSE dlclose
#endif

typedef void *Index;
typedef void *Unit;
typedef void *Diagnostic;
typedef void *Evaluation;
typedef struct { const char *filename; const char *contents; unsigned long length; } UnsavedFile;
typedef struct { const void *data; unsigned flags; } String;
typedef struct { unsigned kind; int xdata; const void *data[3]; } Cursor;
typedef struct { unsigned kind; void *data[2]; } Type;
typedef unsigned (*Visitor)(Cursor, Cursor, void *);
typedef unsigned (*FieldVisitor)(Cursor, void *);
typedef struct { const void *data[2]; unsigned offset; } SourceLocation;
typedef struct { const void *data[2]; unsigned begin, end; } SourceRange;
typedef struct { unsigned data[4]; void *ptr; } Token;
typedef void (*InclusionVisitor)(void *, SourceLocation *, unsigned, void *);

extern uint32_t zdev_source_identity(uint8_t *path, uintptr_t length, uint8_t *output);

#define CLANG_FUNCTIONS(X) \
    X(Index, createIndex, (int, int)) \
    X(void, disposeIndex, (Index)) \
    X(int, parseTranslationUnit2, (Index, const char *, const char *const *, int, UnsavedFile *, unsigned, unsigned, Unit *)) \
    X(int, reparseTranslationUnit, (Unit, unsigned, UnsavedFile *, unsigned)) \
    X(void, disposeTranslationUnit, (Unit)) \
    X(unsigned, getNumDiagnostics, (Unit)) \
    X(Diagnostic, getDiagnostic, (Unit, unsigned)) \
    X(unsigned, getDiagnosticSeverity, (Diagnostic)) \
    X(String, getDiagnosticSpelling, (Diagnostic)) \
    X(void, disposeDiagnostic, (Diagnostic)) \
    X(Cursor, getTranslationUnitCursor, (Unit)) \
    X(void, getInclusions, (Unit, InclusionVisitor, void *)) \
    X(void *, getFile, (Unit, const char *)) \
    X(String, getFileName, (void *)) \
    X(unsigned, visitChildren, (Cursor, Visitor, void *)) \
    X(String, getCursorSpelling, (Cursor)) \
    X(String, getCursorUSR, (Cursor)) \
    X(unsigned, Cursor_isMacroFunctionLike, (Cursor)) \
    X(Evaluation, Cursor_Evaluate, (Cursor)) \
    X(unsigned, EvalResult_getKind, (Evaluation)) \
    X(unsigned, EvalResult_isUnsignedInt, (Evaluation)) \
    X(long long, EvalResult_getAsLongLong, (Evaluation)) \
    X(unsigned long long, EvalResult_getAsUnsigned, (Evaluation)) \
    X(double, EvalResult_getAsDouble, (Evaluation)) \
    X(const char *, EvalResult_getAsStr, (Evaluation)) \
    X(void, EvalResult_dispose, (Evaluation)) \
    X(long long, getEnumConstantDeclValue, (Cursor)) \
    X(unsigned long long, getEnumConstantDeclUnsignedValue, (Cursor)) \
    X(Cursor, getCursorSemanticParent, (Cursor)) \
    X(Cursor, getCanonicalCursor, (Cursor)) \
    X(unsigned, equalCursors, (Cursor, Cursor)) \
    X(unsigned, getCursorLinkage, (Cursor)) \
    X(unsigned, getCursorAvailability, (Cursor)) \
    X(unsigned, isExpression, (unsigned)) \
    X(Type, getCursorType, (Cursor)) \
    X(Type, getCanonicalType, (Type)) \
    X(unsigned, isConstQualifiedType, (Type)) \
    X(unsigned, isVolatileQualifiedType, (Type)) \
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
    X(Cursor, getSpecializedCursorTemplate, (Cursor)) \
    X(unsigned, getNumOverloadedDecls, (Cursor)) \
    X(Cursor, getOverloadedDecl, (Cursor, unsigned)) \
    X(Cursor, getCursorDefinition, (Cursor)) \
    X(Cursor, Cursor_getArgument, (Cursor, unsigned)) \
    X(SourceLocation, getCursorLocation, (Cursor)) \
    X(SourceRange, getCursorExtent, (Cursor)) \
    X(void, tokenize, (Unit, SourceRange, Token **, unsigned *)) \
    X(void, disposeTokens, (Unit, Token *, unsigned)) \
    X(unsigned, getTokenKind, (Token)) \
    X(String, getTokenSpelling, (Unit, Token)) \
    X(void, getSpellingLocation, (SourceLocation, void **, unsigned *, unsigned *, unsigned *)) \
    X(int, Cursor_isNull, (Cursor)) \
    X(Cursor, getNullCursor, (void)) \
    X(unsigned, isFunctionTypeVariadic, (Type)) \
    X(unsigned, getFunctionTypeCallingConv, (Type)) \
    X(int, getExceptionSpecificationType, (Type)) \
    X(unsigned, Type_getCXXRefQualifier, (Type)) \
    X(unsigned, CXXMethod_isConst, (Cursor)) \
    X(unsigned, CXXMethod_isStatic, (Cursor)) \
    X(unsigned, CXXConstructor_isCopyConstructor, (Cursor)) \
    X(unsigned, CXXConstructor_isMoveConstructor, (Cursor)) \
    X(unsigned, CXXRecord_isAbstract, (Cursor)) \
    X(long long, Type_getSizeOf, (Type)) \
    X(long long, Type_getAlignOf, (Type)) \
    X(long long, Cursor_getOffsetOfField, (Cursor)) \
    X(unsigned, Cursor_isBitField, (Cursor)) \
    X(unsigned, Cursor_isAnonymousRecordDecl, (Cursor)) \
    X(unsigned, getCXXAccessSpecifier, (Cursor)) \
    X(Type, getArrayElementType, (Type)) \
    X(Type, Type_getTemplateArgumentAsType, (Type, unsigned)) \
    X(long long, getArraySize, (Type)) \
    X(unsigned, Type_visitFields, (Type, FieldVisitor, void *)) \
    X(String, getTypeSpelling, (Type)) \
    X(const char *, getCString, (String)) \
    X(void, disposeString, (String))

typedef struct {
#define DECLARE(result, name, args) result (*name) args;
    CLANG_FUNCTIONS(DECLARE)
#undef DECLARE
    unsigned (*visitCXXMethods)(Type, FieldVisitor, void *);
    unsigned (*CXXMethod_isDeleted)(Cursor);
} Api;

enum Status {
    OK = 1, LIBRARY, HEADER, MISSING, AMBIGUOUS, TYPE, THROWING, ALLOCATION, UNAVAILABLE,
    FUNCTION_MACRO, MACRO_CONTEXT, CONSTANT_VALUE, POINTER_ADDRESS, CALLBACK_TYPE, CONSTANT_STRING, MACRO_UNDEFINED,
    RECORD_INVALID, RECORD_SELECTION_REQUIRED
};
enum Abi { ABI_VOID = 1, ABI_BOOL, ABI_I8, ABI_I16, ABI_I32, ABI_I64, ABI_U8, ABI_U16, ABI_U32, ABI_U64, ABI_F32, ABI_F64, ABI_POINTER, ABI_ISIZE, ABI_USIZE, ABI_CALLBACK, ABI_TEXT, ABI_RECORD, ABI_ARRAY, ABI_CPP_HANDLE, ABI_CPP_VIEW, ABI_CPP_STRING, ABI_CPP_STRING_ARG };
enum CppOperation { CPP_FREE, CPP_METHOD, CPP_STATIC, CPP_CONSTRUCTOR, CPP_GET, CPP_SET, CPP_RELEASE };
/* Public CXCursorKind, CXTypeKind and CXCursor_ExceptionSpecificationKind values. */
enum {
    DECL_UNEXPOSED = 1, DECL_STRUCT = 2, DECL_UNION = 3, DECL_CLASS = 4, DECL_ENUM = 5, DECL_FIELD = 6, DECL_ENUM_CONSTANT = 7,
    DECL_FUNCTION = 8, DECL_VARIABLE = 9, DECL_PARAMETER = 10, DECL_TYPEDEF = 20, DECL_METHOD = 21, DECL_NAMESPACE = 22, DECL_LINKAGE = 23,
    DECL_CONSTRUCTOR = 24, DECL_DESTRUCTOR = 25, DECL_CONVERSION = 26,
    DECL_TEMPLATE_TYPE_PARAM = 27, DECL_TEMPLATE_NON_TYPE_PARAM = 28,
    DECL_FUNCTION_TEMPLATE = 30, DECL_CLASS_TEMPLATE = 31, DECL_NAMESPACE_ALIAS = 33, DECL_USING_DIRECTIVE = 34, DECL_USING_DECL = 35, DECL_TYPE_ALIAS = 36,
    REF_TYPE = 43, REF_BASE_SPEC = 44, REF_NAMESPACE = 46, REF_OVERLOADED_DECL = 49,
    EXPR_UNEXPOSED = 100, EXPR_DECL_REF = 101, EXPR_PAREN = 111,
    DECL_UNIT = 350, DECL_UNIT_LEGACY = 300, ATTR_PACKED = 408, ATTR_ALIGNED = 441,
    MACRO_DEFINITION = 501, MACRO_EXPANSION = 502, DETAILED_PREPROCESSING = 1,
    TOKEN_IDENTIFIER = 2,
    EVAL_INT = 1, EVAL_FLOAT = 2, EVAL_STRING = 4,
    ERROR_DIAGNOSTIC = 3, AVAILABILITY_UNAVAILABLE = 2, EXTERNAL_LINKAGE = 4, CALL_C = 1, CALL_WIN64 = 10,
    BREAK = 0, NEXT = 1, CHILDREN = 2, ACCESS_PUBLIC = 1,
    EXCEPTION_EMPTY = 1, EXCEPTION_NOEXCEPT = 4, EXCEPTION_NOTHROW = 9,
    CLANG_UNEXPOSED = 1, CLANG_VOID = 2, CLANG_BOOL = 3, CLANG_CHAR_U = 4, CLANG_UCHAR = 5,
    CLANG_CHAR32 = 7, CLANG_USHORT = 8, CLANG_UINT = 9, CLANG_ULONG = 10, CLANG_ULONG_LONG = 11,
    CLANG_CHAR_S = 13, CLANG_SCHAR = 14, CLANG_WCHAR = 15, CLANG_SHORT = 16, CLANG_INT = 17,
    CLANG_LONG = 18, CLANG_LONG_LONG = 19, CLANG_FLOAT = 21, CLANG_DOUBLE = 22, CLANG_POINTER = 101,
    CLANG_LVALUE_REF = 103, CLANG_RECORD = 105, CLANG_ENUM = 106, CLANG_TYPEDEF = 107, CLANG_ELABORATED = 119,
    CLANG_FUNCTION_NOPROTO = 110, CLANG_FUNCTION_PROTO = 111, CLANG_CONSTANT_ARRAY = 112,
    CLANG_INCOMPLETE_ARRAY = 114
};

typedef struct {
    Cursor cursor;
    Unit specialization;
    char *name;
    Cursor *fields;
    size_t field_count;
    int selected;
} ValueRecord;

typedef struct {
    Cursor declaration;
    Unit specialization;
    char *name;
    int owned;
    Unit method_probe;
    char *method_requests;
} CppClass;

typedef struct {
    Library library;
    Api api;
    Index index;
    Unit unit;
    Unit probe;
    Unit validation;
    Unit catch_validation;
    char *path;
    char *constant_string;
    char *specialization_name;
    char *directories;
    const char **args;
    int argc;
    char standard[16];
    Type selected;
    int selected_arity;
    enum CppOperation cpp_operation;
    CppClass *classes;
    size_t class_count;
    Type constant_type;
    Cursor declaration;
    ValueRecord *records;
    size_t record_count;
    size_t record_capacity;
    char record_error[1024];
    Unit completion_unit;
    Cursor *completion_items;
    size_t completion_count;
    char **catch_types;
    size_t catch_count;
    uint64_t cache_epoch;
    int cpp;
} Header;

/* Process-wide libclang handle and read-only TU, preamble, and validation caches. */
#define TU_CACHE_CAPACITY 64
#define PREAMBLE_CACHE_CAPACITY 16
#define RESULT_CACHE_CAPACITY 64
#define MAX_CACHE_SEARCH_DIRS 4096
#define MAX_CACHE_SEARCH_ENTRIES 131072
#define SMALL_DEP_HASH_LIMIT (256u * 1024u)
#define RECENT_DEP_WINDOW_NS (5000000000ULL)
#define PREAMBLE_VALIDATION 1
#define PREAMBLE_CATCH 2
#define RESULT_CATCH 1
#define RESULT_OWNER 2
#define RESULT_VALUE_TRAITS 3

typedef struct {
    uint64_t lo;
    uint64_t hi;
} Hash128;

typedef struct {
    char *path;
    uint64_t size;
    uint64_t mtime_ns;
    int has_hash;
    uint64_t content_hash;
} DepStamp;

typedef struct {
    int active;
    int detached;
    int is_primary;
    uint64_t epoch;
    uint64_t last_used;
    unsigned pin_count;
    char *key;
    size_t key_len;
    Unit unit;
    DepStamp *deps;
    size_t dep_count;
    Hash128 dir_hash;
    char **search_roots;
    size_t search_root_count;
} TuCacheEntry;

typedef struct {
    int active;
    uint64_t epoch;
    uint64_t last_used;
    int kind;
    Unit unit;
} PreambleCacheEntry;

typedef struct {
    int active;
    uint64_t epoch;
    uint64_t last_used;
    int kind;
    char *key;
    size_t key_len;
    int value;
} ResultCacheEntry;

typedef struct {
    int loaded;
    char *libclang_path;
    Library library;
    Api api;
    Index index;
} GlobalClang;

static GlobalClang g_clang;
static TuCacheEntry g_tu_cache[TU_CACHE_CAPACITY];
static PreambleCacheEntry g_preamble_cache[PREAMBLE_CACHE_CAPACITY];
static ResultCacheEntry g_result_cache[RESULT_CACHE_CAPACITY];
static uint64_t g_next_epoch = 1;
static uint64_t g_cache_clock = 1;

static uint64_t fnv1a_init(uint64_t seed) {
    return seed;
}

static uint64_t fnv1a_update(uint64_t hash, const void *data, size_t len) {
    const unsigned char *bytes = (const unsigned char *)data;
    for (size_t i = 0; i < len; ++i) {
        hash ^= (uint64_t)bytes[i];
        hash *= 1099511628211ULL;
    }
    return hash;
}

static Hash128 hash128_init(void) {
    Hash128 h = { 14695981039346656037ULL, 1099511628211ULL ^ 0x9e3779b97f4a7c15ULL };
    return h;
}

static void hash128_update(Hash128 *h, const void *data, size_t len) {
    h->lo = fnv1a_update(h->lo, data, len);
    const unsigned char *bytes = (const unsigned char *)data;
    for (size_t i = 0; i < len; ++i) {
        h->hi ^= (uint64_t)bytes[i] + 0x9e3779b97f4a7c15ULL + (h->hi << 6) + (h->hi >> 2);
        h->hi *= 14029467366897019727ULL;
    }
}

static void hash128_byte(Hash128 *h, unsigned char b) {
    hash128_update(h, &b, 1);
}

static void hash128_str(Hash128 *h, const char *s) {
    size_t len = s ? strlen(s) : 0;
    hash128_update(h, &len, sizeof len);
    if (len) hash128_update(h, s, len);
}

static void hash128_u64(Hash128 *h, uint64_t v) {
    hash128_update(h, &v, sizeof v);
}

static char *dup_bytes(const char *data, size_t len) {
    char *copy = malloc(len + 1);
    if (!copy) return NULL;
    if (len) memcpy(copy, data, len);
    copy[len] = 0;
    return copy;
}

static void free_deps(DepStamp *deps, size_t count) {
    for (size_t i = 0; i < count; ++i) free(deps[i].path);
    free(deps);
}

static void free_str_list(char **items, size_t count) {
    for (size_t i = 0; i < count; ++i) free(items[i]);
    free(items);
}

static void free_tu_slot(TuCacheEntry *entry) {
    if (entry->unit && g_clang.loaded && g_clang.api.disposeTranslationUnit)
        g_clang.api.disposeTranslationUnit(entry->unit);
    free(entry->key);
    free_deps(entry->deps, entry->dep_count);
    free_str_list(entry->search_roots, entry->search_root_count);
    memset(entry, 0, sizeof *entry);
}

static void evict_epoch(uint64_t epoch) {
    if (!epoch) return;
    for (size_t i = 0; i < TU_CACHE_CAPACITY; ++i) {
        if (g_tu_cache[i].active && g_tu_cache[i].epoch == epoch) {
            if (g_tu_cache[i].pin_count == 0) free_tu_slot(&g_tu_cache[i]);
            else g_tu_cache[i].detached = 1;
        }
    }
    for (size_t i = 0; i < PREAMBLE_CACHE_CAPACITY; ++i) {
        if (g_preamble_cache[i].active && g_preamble_cache[i].epoch == epoch) {
            if (g_preamble_cache[i].unit && g_clang.loaded && g_clang.api.disposeTranslationUnit)
                g_clang.api.disposeTranslationUnit(g_preamble_cache[i].unit);
            memset(&g_preamble_cache[i], 0, sizeof g_preamble_cache[i]);
        }
    }
    for (size_t i = 0; i < RESULT_CACHE_CAPACITY; ++i) {
        if (g_result_cache[i].active && g_result_cache[i].epoch == epoch) {
            free(g_result_cache[i].key);
            memset(&g_result_cache[i], 0, sizeof g_result_cache[i]);
        }
    }
}

void zdev_foreign_clear_cache(void) {
    for (size_t i = 0; i < TU_CACHE_CAPACITY; ++i) {
        if (!g_tu_cache[i].active) continue;
        if (g_tu_cache[i].pin_count == 0) free_tu_slot(&g_tu_cache[i]);
        else g_tu_cache[i].detached = 1;
    }
    for (size_t i = 0; i < PREAMBLE_CACHE_CAPACITY; ++i) {
        if (!g_preamble_cache[i].active) continue;
        if (g_preamble_cache[i].unit && g_clang.loaded && g_clang.api.disposeTranslationUnit)
            g_clang.api.disposeTranslationUnit(g_preamble_cache[i].unit);
        memset(&g_preamble_cache[i], 0, sizeof g_preamble_cache[i]);
    }
    for (size_t i = 0; i < RESULT_CACHE_CAPACITY; ++i) {
        if (!g_result_cache[i].active) continue;
        free(g_result_cache[i].key);
        memset(&g_result_cache[i], 0, sizeof g_result_cache[i]);
    }
    ++g_next_epoch;
}

static void release_unit(const Api *api, Unit unit) {
    if (!unit) return;
    for (size_t i = 0; i < TU_CACHE_CAPACITY; ++i) {
        if (g_tu_cache[i].active && g_tu_cache[i].unit == unit) {
            if (g_tu_cache[i].pin_count > 0) --g_tu_cache[i].pin_count;
            if (g_tu_cache[i].detached && g_tu_cache[i].pin_count == 0)
                free_tu_slot(&g_tu_cache[i]);
            return;
        }
    }
    api->disposeTranslationUnit(unit);
}

static int path_eq_ci(const char *a, const char *b) {
#ifdef _WIN32
    return _stricmp(a, b) == 0;
#else
    return strcmp(a, b) == 0;
#endif
}

static int cmp_str_ptr(const void *a, const void *b) {
    const char *sa = *(const char *const *)a;
    const char *sb = *(const char *const *)b;
    return strcmp(sa, sb);
}

static char *parent_dir_copy(const char *path) {
    if (!path || !*path) return dup_bytes(".", 1);
    size_t len = strlen(path);
    size_t cut = len;
    while (cut > 0 && path[cut - 1] != '/' && path[cut - 1] != '\\') --cut;
    if (cut == 0) return dup_bytes(".", 1);
    if (cut == 1) return dup_bytes(path, 1);
#ifdef _WIN32
    if (cut == 3 && path[1] == ':') return dup_bytes(path, 3);
#endif
    while (cut > 1 && (path[cut - 1] == '/' || path[cut - 1] == '\\')) --cut;
    return dup_bytes(path, cut);
}

static uint64_t current_time_ns(void) {
#ifdef _WIN32
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    ULARGE_INTEGER ui;
    ui.LowPart = ft.dwLowDateTime;
    ui.HighPart = ft.dwHighDateTime;
    return ui.QuadPart * 100ULL;
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_REALTIME, &ts) == 0)
        return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
    return (uint64_t)time(NULL) * 1000000000ULL;
#endif
}

static int stat_file_stamp(const char *path, uint64_t *size_out, uint64_t *mtime_out) {
#ifdef _WIN32
    int wlen = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, NULL, 0);
    if (wlen <= 0) return 0;
    wchar_t *wpath = malloc((size_t)wlen * sizeof *wpath);
    if (!wpath) return 0;
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, wpath, wlen)) {
        free(wpath);
        return 0;
    }
    WIN32_FILE_ATTRIBUTE_DATA data;
    int ok = GetFileAttributesExW(wpath, GetFileExInfoStandard, &data) != 0
        && !(data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY);
    free(wpath);
    if (!ok) return 0;
    ULARGE_INTEGER sz, mt;
    sz.LowPart = data.nFileSizeLow;
    sz.HighPart = data.nFileSizeHigh;
    mt.LowPart = data.ftLastWriteTime.dwLowDateTime;
    mt.HighPart = data.ftLastWriteTime.dwHighDateTime;
    *size_out = sz.QuadPart;
    *mtime_out = mt.QuadPart * 100ULL;
    return 1;
#else
    struct stat st;
    if (stat(path, &st) != 0 || S_ISDIR(st.st_mode)) return 0;
    *size_out = (uint64_t)st.st_size;
#ifdef __APPLE__
    *mtime_out = (uint64_t)st.st_mtimespec.tv_sec * 1000000000ULL + (uint64_t)st.st_mtimespec.tv_nsec;
#else
    *mtime_out = (uint64_t)st.st_mtim.tv_sec * 1000000000ULL + (uint64_t)st.st_mtim.tv_nsec;
#endif
    return 1;
#endif
}

static int hash_file_contents(const char *path, uint64_t *hash_out) {
#ifdef _WIN32
    int wlen = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, NULL, 0);
    if (wlen <= 0) return 0;
    wchar_t *wpath = malloc((size_t)wlen * sizeof *wpath);
    if (!wpath) return 0;
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, wpath, wlen)) {
        free(wpath);
        return 0;
    }
    HANDLE h = CreateFileW(wpath, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                           NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    free(wpath);
    if (h == INVALID_HANDLE_VALUE) return 0;
    unsigned char buf[16384];
    uint64_t hash = fnv1a_init(14695981039346656037ULL);
    DWORD read = 0;
    int ok = 1;
    for (;;) {
        if (!ReadFile(h, buf, sizeof buf, &read, NULL)) { ok = 0; break; }
        if (read == 0) break;
        hash = fnv1a_update(hash, buf, (size_t)read);
    }
    CloseHandle(h);
    if (ok) *hash_out = hash;
    return ok;
#else
    FILE *f = fopen(path, "rb");
    if (!f) return 0;
    unsigned char buf[16384];
    uint64_t hash = fnv1a_init(14695981039346656037ULL);
    size_t n;
    while ((n = fread(buf, 1, sizeof buf, f)) > 0)
        hash = fnv1a_update(hash, buf, n);
    int ok = !ferror(f);
    fclose(f);
    if (ok) *hash_out = hash;
    return ok;
#endif
}

static int capture_dep_stamp(const char *path, uint64_t now_ns, DepStamp *out) {
    uint64_t size = 0, mtime_ns = 0;
    if (!stat_file_stamp(path, &size, &mtime_ns)) return 0;
    char *copy = dup_bytes(path, strlen(path));
    if (!copy) return 0;
    int need_hash = (size <= SMALL_DEP_HASH_LIMIT) || (now_ns >= mtime_ns && now_ns - mtime_ns <= RECENT_DEP_WINDOW_NS) || (mtime_ns > now_ns);
    uint64_t hash = 0;
    if (need_hash && !hash_file_contents(path, &hash)) {
        free(copy);
        return 0;
    }
    out->path = copy;
    out->size = size;
    out->mtime_ns = mtime_ns;
    out->has_hash = need_hash;
    out->content_hash = hash;
    return 1;
}

static int dep_stamp_valid(const DepStamp *dep, uint64_t now_ns) {
    uint64_t size = 0, mtime_ns = 0;
    if (!stat_file_stamp(dep->path, &size, &mtime_ns)) return 0;
    if (size != dep->size || mtime_ns != dep->mtime_ns) return 0;
    if (dep->has_hash || (now_ns >= mtime_ns && now_ns - mtime_ns <= RECENT_DEP_WINDOW_NS) || (mtime_ns > now_ns)) {
        if (!dep->has_hash) return 0;
        uint64_t hash = 0;
        if (!hash_file_contents(dep->path, &hash) || hash != dep->content_hash) return 0;
    }
    return 1;
}

static int str_list_contains_ci(char *const *list, size_t count, const char *value) {
    for (size_t i = 0; i < count; ++i)
        if (path_eq_ci(list[i], value)) return 1;
    return 0;
}

static int str_list_push(char ***list, size_t *count, size_t *cap, char *owned) {
    if (*count == *cap) {
        size_t ncap = *cap ? *cap * 2 : 16;
        char **next = realloc(*list, ncap * sizeof *next);
        if (!next) { free(owned); return 0; }
        *list = next;
        *cap = ncap;
    }
    (*list)[(*count)++] = owned;
    return 1;
}

typedef struct {
    char *line;
    char *child_dir;
} DirEntryRec;

static int cmp_dir_entry_rec(const void *a, const void *b) {
    return strcmp(((const DirEntryRec *)a)->line, ((const DirEntryRec *)b)->line);
}

#ifdef _WIN32
static wchar_t *utf8_to_wide(const char *text) {
    int size = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, -1, NULL, 0);
    if (size <= 0) return NULL;
    wchar_t *out = malloc((size_t)size * sizeof *out);
    if (!out) return NULL;
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, -1, out, size)) {
        free(out);
        return NULL;
    }
    return out;
}

static char *wide_to_utf8(const wchar_t *text) {
    int size = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, text, -1, NULL, 0, NULL, NULL);
    if (size <= 0) return NULL;
    char *out = malloc((size_t)size);
    if (!out) return NULL;
    if (!WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, text, -1, out, size, NULL, NULL)) {
        free(out);
        return NULL;
    }
    for (char *p = out; *p; ++p) if (*p == '\\') *p = '/';
    if (!strncmp(out, "//?/UNC/", 8)) memmove(out + 2, out + 8, strlen(out + 8) + 1);
    else if (!strncmp(out, "//?/", 4)) memmove(out, out + 4, strlen(out + 4) + 1);
    return out;
}

static char *resolve_dir_or_link_win(const wchar_t *wpath, int *is_dir_out) {
    HANDLE h = CreateFileW(wpath, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                           NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (h == INVALID_HANDLE_VALUE) return NULL;
    DWORD attr = GetFileAttributesW(wpath);
    DWORD len = GetFinalPathNameByHandleW(h, NULL, 0, FILE_NAME_NORMALIZED);
    wchar_t *buf = len ? malloc((size_t)len * sizeof *buf) : NULL;
    DWORD written = buf ? GetFinalPathNameByHandleW(h, buf, len, FILE_NAME_NORMALIZED) : 0;
    BY_HANDLE_FILE_INFORMATION info;
    int got_info = GetFileInformationByHandle(h, &info) != 0;
    CloseHandle(h);
    if (!buf || !written || written >= len) { free(buf); return NULL; }
    *is_dir_out = got_info ? ((info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0)
                           : (attr != INVALID_FILE_ATTRIBUTES && (attr & FILE_ATTRIBUTE_DIRECTORY) != 0);
    char *utf8 = wide_to_utf8(buf);
    free(buf);
    return utf8;
}
#endif

static int compute_search_dirs_hash(char *const *roots, size_t root_count, Hash128 *out_hash) {
    char **pending = NULL, **visited = NULL, **traversed = NULL;
    size_t pending_len = 0, pending_cap = 0, visited_len = 0, visited_cap = 0, traversed_len = 0, traversed_cap = 0;
    size_t entries_seen = 0;
    int ok = 1;
    Hash128 h = hash128_init();

    char **sorted_roots = root_count ? malloc(root_count * sizeof *sorted_roots) : NULL;
    if (root_count && !sorted_roots) return 0;
    for (size_t i = 0; i < root_count; ++i) sorted_roots[i] = roots[i];
    if (root_count > 1) qsort(sorted_roots, root_count, sizeof *sorted_roots, cmp_str_ptr);
    for (size_t i = 0; i < root_count; ++i) {
        if (!str_list_contains_ci(pending, pending_len, sorted_roots[i])) {
            char *copy = dup_bytes(sorted_roots[i], strlen(sorted_roots[i]));
            if (!copy || !str_list_push(&pending, &pending_len, &pending_cap, copy)) { ok = 0; break; }
        }
    }
    free(sorted_roots);

    while (ok && pending_len > 0) {
        char *dir = pending[--pending_len];
        if (str_list_contains_ci(visited, visited_len, dir)) { free(dir); continue; }
        if (visited_len >= MAX_CACHE_SEARCH_DIRS) { free(dir); ok = 0; break; }
        if (!str_list_push(&visited, &visited_len, &visited_cap, dir)) { ok = 0; break; }
        hash128_byte(&h, 'D');
        hash128_str(&h, dir);

#ifdef _WIN32
        wchar_t *wdir = utf8_to_wide(dir);
        if (!wdir) { ok = 0; break; }
        DWORD attr = GetFileAttributesW(wdir);
        if (attr == INVALID_FILE_ATTRIBUTES || !(attr & FILE_ATTRIBUTE_DIRECTORY)) {
            free(wdir);
            hash128_byte(&h, 'N');
            continue;
        }
        int resolved_is_dir = 1;
        char *resolved = resolve_dir_or_link_win(wdir, &resolved_is_dir);
        if (!resolved || !resolved_is_dir) { free(wdir); free(resolved); hash128_byte(&h, 'N'); continue; }
        hash128_byte(&h, 'R');
        hash128_str(&h, resolved);
        int descend = !str_list_contains_ci(traversed, traversed_len, resolved);
        if (descend) {
            if (!str_list_push(&traversed, &traversed_len, &traversed_cap, resolved)) { free(wdir); ok = 0; break; }
        } else {
            free(resolved);
        }
        size_t wlen = wcslen(wdir);
        wchar_t *pattern = malloc((wlen + 3) * sizeof *pattern);
        if (!pattern) { free(wdir); ok = 0; break; }
        wcscpy(pattern, wdir);
        if (wlen && pattern[wlen - 1] != L'\\' && pattern[wlen - 1] != L'/') pattern[wlen++] = L'\\';
        pattern[wlen++] = L'*';
        pattern[wlen] = 0;
        WIN32_FIND_DATAW fd;
        HANDLE find = FindFirstFileW(pattern, &fd);
        free(pattern);
        free(wdir);
        if (find == INVALID_HANDLE_VALUE) {
            DWORD err = GetLastError();
            if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND) { hash128_byte(&h, 'E'); continue; }
            ok = 0; break;
        }
        DirEntryRec *recs = NULL;
        size_t rec_len = 0, rec_cap = 0;
        do {
            if (!wcscmp(fd.cFileName, L".") || !wcscmp(fd.cFileName, L"..")) continue;
            if (++entries_seen > MAX_CACHE_SEARCH_ENTRIES) { ok = 0; break; }
            char *name = wide_to_utf8(fd.cFileName);
            if (!name) { ok = 0; break; }
            size_t dlen = strlen(dir), nlen = strlen(name);
            char *child = malloc(dlen + nlen + 2);
            if (!child) { free(name); ok = 0; break; }
            memcpy(child, dir, dlen);
            size_t pos = dlen;
            if (pos && child[pos - 1] != '/' && child[pos - 1] != '\\') child[pos++] = '/';
            memcpy(child + pos, name, nlen + 1);
            char kind = 'O';
            char *target = NULL;
            char *child_dir = NULL;
            if (fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) {
                wchar_t *wchild = utf8_to_wide(child);
                int tdir = 0;
                target = wchild ? resolve_dir_or_link_win(wchild, &tdir) : NULL;
                free(wchild);
                if (!target) kind = 'X';
                else if (tdir) { kind = 'l'; if (descend) child_dir = dup_bytes(child, strlen(child)); }
                else kind = 'L';
            } else if (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) {
                kind = 'd';
                if (descend) child_dir = dup_bytes(child, strlen(child));
            } else {
                kind = 'f';
            }
            free(child);
            size_t llen = nlen + (target ? strlen(target) : 0) + 4;
            char *line = malloc(llen);
            if (!line) { free(name); free(target); free(child_dir); ok = 0; break; }
            snprintf(line, llen, "%c:%s%s%s", kind, name, target ? ">" : "", target ? target : "");
            free(name);
            free(target);
            if (rec_len == rec_cap) {
                size_t ncap = rec_cap ? rec_cap * 2 : 32;
                DirEntryRec *next = realloc(recs, ncap * sizeof *next);
                if (!next) { free(line); free(child_dir); ok = 0; break; }
                recs = next; rec_cap = ncap;
            }
            recs[rec_len++] = (DirEntryRec){ line, child_dir };
        } while (FindNextFileW(find, &fd));
        FindClose(find);
        if (ok && rec_len > 1) qsort(recs, rec_len, sizeof *recs, cmp_dir_entry_rec);
        for (size_t i = 0; i < rec_len; ++i) {
            if (ok) {
                hash128_str(&h, recs[i].line);
                if (recs[i].child_dir) {
                    if (!str_list_push(&pending, &pending_len, &pending_cap, recs[i].child_dir)) ok = 0;
                    recs[i].child_dir = NULL;
                }
            }
            free(recs[i].line);
            free(recs[i].child_dir);
        }
        free(recs);
#else
        struct stat dst;
        if (stat(dir, &dst) != 0 || !S_ISDIR(dst.st_mode)) {
            if (errno == ENOENT || errno == ENOTDIR || (stat(dir, &dst) == 0 && !S_ISDIR(dst.st_mode))) {
                hash128_byte(&h, 'N');
                continue;
            }
            ok = 0; break;
        }
        char *resolved = realpath(dir, NULL);
        if (!resolved) { hash128_byte(&h, 'N'); continue; }
        hash128_byte(&h, 'R');
        hash128_str(&h, resolved);
        int descend = !str_list_contains_ci(traversed, traversed_len, resolved);
        if (descend) {
            if (!str_list_push(&traversed, &traversed_len, &traversed_cap, resolved)) { ok = 0; break; }
        } else {
            free(resolved);
        }
        DIR *dp = opendir(dir);
        if (!dp) {
            if (errno == ENOENT || errno == ENOTDIR) { hash128_byte(&h, 'N'); continue; }
            ok = 0; break;
        }
        DirEntryRec *recs = NULL;
        size_t rec_len = 0, rec_cap = 0;
        struct dirent *de;
        while ((de = readdir(dp)) != NULL) {
            if (!strcmp(de->d_name, ".") || !strcmp(de->d_name, "..")) continue;
            if (++entries_seen > MAX_CACHE_SEARCH_ENTRIES) { ok = 0; break; }
            size_t dlen = strlen(dir), nlen = strlen(de->d_name);
            char *child = malloc(dlen + nlen + 2);
            if (!child) { ok = 0; break; }
            snprintf(child, dlen + nlen + 2, "%s/%s", dir, de->d_name);
            struct stat lst;
            if (lstat(child, &lst) != 0) { free(child); ok = 0; break; }
            char kind = 'O';
            char *target = NULL;
            char *child_dir = NULL;
            if (S_ISLNK(lst.st_mode)) {
                target = realpath(child, NULL);
                struct stat tst;
                if (!target || stat(target, &tst) != 0) { free(target); target = NULL; kind = 'X'; }
                else if (S_ISDIR(tst.st_mode)) { kind = 'l'; if (descend) child_dir = dup_bytes(child, strlen(child)); }
                else kind = 'L';
            } else if (S_ISDIR(lst.st_mode)) {
                kind = 'd';
                if (descend) child_dir = dup_bytes(child, strlen(child));
            } else if (S_ISREG(lst.st_mode)) {
                kind = 'f';
            }
            free(child);
            size_t llen = nlen + (target ? strlen(target) : 0) + 4;
            char *line = malloc(llen);
            if (!line) { free(target); free(child_dir); ok = 0; break; }
            snprintf(line, llen, "%c:%s%s%s", kind, de->d_name, target ? ">" : "", target ? target : "");
            free(target);
            if (rec_len == rec_cap) {
                size_t ncap = rec_cap ? rec_cap * 2 : 32;
                DirEntryRec *next = realloc(recs, ncap * sizeof *next);
                if (!next) { free(line); free(child_dir); ok = 0; break; }
                recs = next; rec_cap = ncap;
            }
            recs[rec_len++] = (DirEntryRec){ line, child_dir };
        }
        closedir(dp);
        if (ok && rec_len > 1) qsort(recs, rec_len, sizeof *recs, cmp_dir_entry_rec);
        for (size_t i = 0; i < rec_len; ++i) {
            if (ok) {
                hash128_str(&h, recs[i].line);
                if (recs[i].child_dir) {
                    if (!str_list_push(&pending, &pending_len, &pending_cap, recs[i].child_dir)) ok = 0;
                    recs[i].child_dir = NULL;
                }
            }
            free(recs[i].line);
            free(recs[i].child_dir);
        }
        free(recs);
#endif
    }

    free_str_list(pending, pending_len);
    free_str_list(visited, visited_len);
    free_str_list(traversed, traversed_len);
    if (ok) *out_hash = h;
    return ok;
}

typedef struct {
    const Api *api;
    char **paths;
    size_t count;
    size_t cap;
    int failed;
} CacheDepList;

static char *absolute_path(const char *text);

static void collect_cache_dep(void *file, SourceLocation *stack, unsigned count, void *opaque) {
    (void)stack; (void)count;
    CacheDepList *list = opaque;
    if (list->failed) return;
    String s = list->api->getFileName(file);
    const char *raw = list->api->getCString(s);
    if (raw && *raw) {
        char *abs = absolute_path(raw);
        if (abs) {
            if (!str_list_contains_ci(list->paths, list->count, abs)) {
                if (!str_list_push(&list->paths, &list->count, &list->cap, abs)) list->failed = 1;
            } else {
                free(abs);
            }
        }
    }
    list->api->disposeString(s);
}

static char *build_primary_key(const char *path, const char *const *args, int argc, size_t *len_out) {
    size_t cap = strlen(path) + 32;
    for (int i = 0; i < argc; ++i) cap += strlen(args[i] ? args[i] : "") + 2;
    char *buf = malloc(cap);
    if (!buf) return NULL;
    size_t pos = 0;
    buf[pos++] = 'P';
    size_t plen = strlen(path);
    memcpy(buf + pos, path, plen + 1);
    pos += plen + 1;
    for (int i = 0; i < argc; ++i) {
        const char *a = args[i] ? args[i] : "";
        size_t alen = strlen(a);
        memcpy(buf + pos, a, alen + 1);
        pos += alen + 1;
    }
    *len_out = pos;
    return buf;
}

static char *build_probe_key(uint64_t epoch, unsigned flags, const char *filename, const char *contents, size_t contents_len, size_t *len_out) {
    size_t flen = strlen(filename ? filename : "");
    size_t total = 1 + sizeof epoch + sizeof flags + flen + 1 + contents_len;
    char *buf = malloc(total + 1);
    if (!buf) return NULL;
    size_t pos = 0;
    buf[pos++] = 'U';
    memcpy(buf + pos, &epoch, sizeof epoch); pos += sizeof epoch;
    memcpy(buf + pos, &flags, sizeof flags); pos += sizeof flags;
    if (flen) memcpy(buf + pos, filename, flen);
    pos += flen;
    buf[pos++] = 0;
    if (contents_len) memcpy(buf + pos, contents, contents_len);
    pos += contents_len;
    buf[pos] = 0;
    *len_out = pos;
    return buf;
}

static size_t pick_tu_slot(void) {
    for (size_t i = 0; i < TU_CACHE_CAPACITY; ++i)
        if (!g_tu_cache[i].active) return i;
    size_t best = TU_CACHE_CAPACITY;
    for (size_t i = 0; i < TU_CACHE_CAPACITY; ++i) {
        if (g_tu_cache[i].pin_count != 0) continue;
        if (best == TU_CACHE_CAPACITY || g_tu_cache[i].last_used < g_tu_cache[best].last_used)
            best = i;
    }
    if (best != TU_CACHE_CAPACITY) {
        uint64_t epoch = g_tu_cache[best].is_primary ? g_tu_cache[best].epoch : 0;
        free_tu_slot(&g_tu_cache[best]);
        if (epoch) evict_epoch(epoch);
    }
    return best;
}

static TuCacheEntry *find_tu_slot(const char *key, size_t key_len) {
    for (size_t i = 0; i < TU_CACHE_CAPACITY; ++i) {
        if (g_tu_cache[i].active && !g_tu_cache[i].detached &&
            g_tu_cache[i].key_len == key_len && !memcmp(g_tu_cache[i].key, key, key_len))
            return &g_tu_cache[i];
    }
    return NULL;
}

static int primary_entry_valid(const TuCacheEntry *entry) {
    uint64_t now_ns = current_time_ns();
    for (size_t i = 0; i < entry->dep_count; ++i)
        if (!dep_stamp_valid(&entry->deps[i], now_ns)) return 0;
    Hash128 dir_hash;
    if (!compute_search_dirs_hash(entry->search_roots, entry->search_root_count, &dir_hash)) return 0;
    return dir_hash.lo == entry->dir_hash.lo && dir_hash.hi == entry->dir_hash.hi;
}

static uint64_t cache_primary_tu(Header *header, char *key, size_t key_len) {
    size_t slot = pick_tu_slot();
    if (slot == TU_CACHE_CAPACITY) { free(key); return 0; }
    CacheDepList dep_paths = { &header->api, NULL, 0, 0, 0 };
    char *self = dup_bytes(header->path, strlen(header->path));
    if (!self || !str_list_push(&dep_paths.paths, &dep_paths.count, &dep_paths.cap, self)) {
        free_str_list(dep_paths.paths, dep_paths.count);
        free(key);
        return 0;
    }
    header->api.getInclusions(header->unit, collect_cache_dep, &dep_paths);
    if (dep_paths.failed) {
        free_str_list(dep_paths.paths, dep_paths.count);
        free(key);
        return 0;
    }
    DepStamp *deps = dep_paths.count ? calloc(dep_paths.count, sizeof *deps) : NULL;
    char **roots = NULL;
    size_t root_count = 0, root_cap = 0;
    uint64_t now_ns = current_time_ns();
    int ok = deps != NULL || dep_paths.count == 0;
    for (size_t i = 0; ok && i < dep_paths.count; ++i) {
        if (!capture_dep_stamp(dep_paths.paths[i], now_ns, &deps[i])) { ok = 0; break; }
        char *parent = parent_dir_copy(dep_paths.paths[i]);
        if (!parent) { ok = 0; break; }
        if (!str_list_contains_ci(roots, root_count, parent)) {
            if (!str_list_push(&roots, &root_count, &root_cap, parent)) ok = 0;
        } else {
            free(parent);
        }
    }
    for (int i = 0; ok && i + 1 < header->argc; ++i) {
        if (!strcmp(header->args[i], "-I")) {
            const char *inc = header->args[i + 1];
            char *copy = dup_bytes((inc && *inc) ? inc : ".", (inc && *inc) ? strlen(inc) : 1);
            if (!copy) { ok = 0; break; }
            if (!str_list_contains_ci(roots, root_count, copy)) {
                if (!str_list_push(&roots, &root_count, &root_cap, copy)) ok = 0;
            } else {
                free(copy);
            }
            ++i;
        }
    }
    Hash128 dir_hash = {0, 0};
    if (ok && !compute_search_dirs_hash(roots, root_count, &dir_hash)) ok = 0;
    free_str_list(dep_paths.paths, dep_paths.count);
    if (!ok) {
        free_deps(deps, dep_paths.count);
        free_str_list(roots, root_count);
        free(key);
        return 0;
    }
    uint64_t epoch = ++g_next_epoch;
    g_tu_cache[slot] = (TuCacheEntry){
        .active = 1, .detached = 0, .is_primary = 1, .epoch = epoch, .last_used = ++g_cache_clock,
        .pin_count = 1, .key = key, .key_len = key_len, .unit = header->unit,
        .deps = deps, .dep_count = dep_paths.count, .dir_hash = dir_hash,
        .search_roots = roots, .search_root_count = root_count,
    };
    return epoch;
}

static Unit take_preamble_unit(uint64_t epoch, int kind) {
    if (!epoch) return NULL;
    for (size_t i = 0; i < PREAMBLE_CACHE_CAPACITY; ++i) {
        if (g_preamble_cache[i].active && g_preamble_cache[i].epoch == epoch && g_preamble_cache[i].kind == kind) {
            Unit u = g_preamble_cache[i].unit;
            memset(&g_preamble_cache[i], 0, sizeof g_preamble_cache[i]);
            return u;
        }
    }
    return NULL;
}

static void return_preamble_unit(const Api *api, uint64_t epoch, int kind, Unit unit) {
    if (!unit) return;
    if (!epoch) { api->disposeTranslationUnit(unit); return; }
    size_t slot = PREAMBLE_CACHE_CAPACITY;
    for (size_t i = 0; i < PREAMBLE_CACHE_CAPACITY; ++i) {
        if (!g_preamble_cache[i].active) { slot = i; break; }
    }
    if (slot == PREAMBLE_CACHE_CAPACITY) {
        slot = 0;
        for (size_t i = 1; i < PREAMBLE_CACHE_CAPACITY; ++i)
            if (g_preamble_cache[i].last_used < g_preamble_cache[slot].last_used) slot = i;
        if (g_preamble_cache[slot].unit) api->disposeTranslationUnit(g_preamble_cache[slot].unit);
    }
    g_preamble_cache[slot] = (PreambleCacheEntry){ 1, epoch, ++g_cache_clock, kind, unit };
}

static int lookup_result_cache(uint64_t epoch, int kind, const char *key, size_t key_len, int *out_value) {
    if (!epoch) return 0;
    for (size_t i = 0; i < RESULT_CACHE_CAPACITY; ++i) {
        if (g_result_cache[i].active && g_result_cache[i].epoch == epoch && g_result_cache[i].kind == kind &&
            g_result_cache[i].key_len == key_len && !memcmp(g_result_cache[i].key, key, key_len)) {
            g_result_cache[i].last_used = ++g_cache_clock;
            *out_value = g_result_cache[i].value;
            return 1;
        }
    }
    return 0;
}

static void store_result_cache(uint64_t epoch, int kind, const char *key, size_t key_len, int value) {
    if (!epoch) return;
    size_t slot = RESULT_CACHE_CAPACITY;
    for (size_t i = 0; i < RESULT_CACHE_CAPACITY; ++i) {
        if (!g_result_cache[i].active) { slot = i; break; }
    }
    if (slot == RESULT_CACHE_CAPACITY) {
        slot = 0;
        for (size_t i = 1; i < RESULT_CACHE_CAPACITY; ++i)
            if (g_result_cache[i].last_used < g_result_cache[slot].last_used) slot = i;
        free(g_result_cache[slot].key);
    }
    char *copy = dup_bytes(key, key_len);
    if (!copy) { memset(&g_result_cache[slot], 0, sizeof g_result_cache[slot]); return; }
    g_result_cache[slot] = (ResultCacheEntry){ 1, epoch, ++g_cache_clock, kind, copy, key_len, value };
}

static Unit parse_cached_probe_tu(Header *header, const char *filename, const char *contents, size_t contents_len, unsigned flags) {
    const Api *api = &header->api;
    UnsavedFile unsaved = { filename, contents, (unsigned long)contents_len };
    char *key = NULL;
    size_t key_len = 0;
    if (header->cache_epoch) {
        key = build_probe_key(header->cache_epoch, flags, filename, contents, contents_len, &key_len);
        if (key) {
            TuCacheEntry *hit = find_tu_slot(key, key_len);
            if (hit) {
                hit->last_used = ++g_cache_clock;
                ++hit->pin_count;
                free(key);
                return hit->unit;
            }
        }
    }
    Unit unit = NULL;
    if (api->parseTranslationUnit2(header->index, filename, header->args, header->argc,
            contents ? &unsaved : NULL, contents ? 1 : 0, flags, &unit)) {
        free(key);
        return NULL;
    }
    if (header->cache_epoch && key) {
        size_t slot = pick_tu_slot();
        if (slot < TU_CACHE_CAPACITY) {
            g_tu_cache[slot] = (TuCacheEntry){
                .active = 1, .detached = 0, .is_primary = 0, .epoch = header->cache_epoch,
                .last_used = ++g_cache_clock, .pin_count = 1, .key = key, .key_len = key_len,
                .unit = unit,
            };
            key = NULL;
        }
    }
    free(key);
    return unit;
}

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
    const char *env_path = getenv("LIBCLANG_PATH");
    const char *key = env_path ? env_path : "";
    if (g_clang.loaded && g_clang.libclang_path && !strcmp(g_clang.libclang_path, key)) {
        header->library = g_clang.library;
        header->api = g_clang.api;
        header->index = g_clang.index;
        return 1;
    }
    if (g_clang.loaded) {
        zdev_foreign_clear_cache();
        if (g_clang.index && g_clang.api.disposeIndex) g_clang.api.disposeIndex(g_clang.index);
        if (g_clang.library) CLOSE(g_clang.library);
        free(g_clang.libclang_path);
        memset(&g_clang, 0, sizeof g_clang);
    }
    Library library = open_library();
    if (!library) return 0;
    Api api = {0};
#define LOAD(result, name, args) do { \
        result (*symbol) args; \
        void (*address)(void) = (void (*)(void))SYMBOL(library, "clang_" #name); \
        if (!address) { CLOSE(library); return 0; } \
        memcpy(&symbol, &address, sizeof symbol); \
        api.name = symbol; \
    } while (0);
    CLANG_FUNCTIONS(LOAD)
#undef LOAD
    void (*methods)(void) = (void (*)(void))SYMBOL(library, "clang_visitCXXMethods");
    memcpy(&api.visitCXXMethods, &methods, sizeof api.visitCXXMethods);
    void (*deleted_fn)(void) = (void (*)(void))SYMBOL(library, "clang_CXXMethod_isDeleted");
    memcpy(&api.CXXMethod_isDeleted, &deleted_fn, sizeof api.CXXMethod_isDeleted);
    Index index = api.createIndex(0, 0);
    if (!index) { CLOSE(library); return 0; }
    char *copy = dup_bytes(key, strlen(key));
    if (!copy) { api.disposeIndex(index); CLOSE(library); return 0; }
    g_clang = (GlobalClang){ 1, copy, library, api, index };
    header->library = library;
    header->api = api;
    header->index = index;
    return 1;
}

void zdev_foreign_close(uint8_t *opaque) {
    Header *header = (Header *)opaque;
    for (size_t i = 0; i < header->record_count; ++i) {
        free(header->records[i].fields);
        free(header->records[i].name);
        if (header->records[i].specialization) release_unit(&header->api, header->records[i].specialization);
    }
    free(header->records);
    for (size_t i = 0; i < header->class_count; ++i) {
        if (header->classes[i].specialization) release_unit(&header->api, header->classes[i].specialization);
        if (header->classes[i].method_probe) release_unit(&header->api, header->classes[i].method_probe);
        free(header->classes[i].method_requests);
        free(header->classes[i].name);
    }
    free(header->classes);
    free(header->completion_items);
    for (size_t i = 0; i < header->catch_count; ++i) free(header->catch_types[i]);
    free(header->catch_types);
    if (header->completion_unit) release_unit(&header->api, header->completion_unit);
    if (header->catch_validation) return_preamble_unit(&header->api, header->cache_epoch, PREAMBLE_CATCH, header->catch_validation);
    if (header->validation) return_preamble_unit(&header->api, header->cache_epoch, PREAMBLE_VALIDATION, header->validation);
    if (header->probe) release_unit(&header->api, header->probe);
    if (header->unit) release_unit(&header->api, header->unit);
    free(header->path);
    free(header->constant_string);
    free(header->specialization_name);
    free(header->args);
    free(header->directories);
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

static int has_errors(const Api *api, Unit unit) {
    unsigned diagnostics = api->getNumDiagnostics(unit);
    for (unsigned i = 0; i < diagnostics; ++i) {
        Diagnostic diagnostic = api->getDiagnostic(unit, i);
        unsigned severity = api->getDiagnosticSeverity(diagnostic);
        api->disposeDiagnostic(diagnostic);
        if (severity >= ERROR_DIAGNOSTIC) return 1;
    }
    return 0;
}

#ifdef __APPLE__
static const char *macos_sdk_path(void) {
    const char *env = getenv("SDKROOT");
    if (env && *env) {
        size_t len = strlen(env);
        char *probe = malloc(len + sizeof "/usr/include");
        if (probe) {
            memcpy(probe, env, len);
            memcpy(probe + len, "/usr/include", sizeof "/usr/include");
            struct stat st;
            int ok = stat(probe, &st) == 0 && S_ISDIR(st.st_mode);
            free(probe);
            if (ok) return env;
        }
    }
    static int checked = 0;
    static char cached[4096];
    if (!checked) {
        checked = 1;
        FILE *fp = popen("xcrun --sdk macosx --show-sdk-path 2>/dev/null", "r");
        if (fp) {
            if (fgets(cached, (int)sizeof cached, fp)) {
                size_t len = strlen(cached);
                while (len > 0 && (cached[len - 1] == '\n' || cached[len - 1] == '\r')) cached[--len] = '\0';
                char *probe = malloc(len + sizeof "/usr/include");
                int ok = 0;
                if (len > 0 && probe) {
                    memcpy(probe, cached, len);
                    memcpy(probe + len, "/usr/include", sizeof "/usr/include");
                    struct stat st;
                    ok = stat(probe, &st) == 0 && S_ISDIR(st.st_mode);
                    free(probe);
                } else {
                    free(probe);
                }
                if (!ok) cached[0] = '\0';
            }
            pclose(fp);
        }
    }
    return cached[0] ? cached : NULL;
}
#endif

static int parse_header(Header *header, const uint8_t *origin, size_t origin_len,
                        const uint8_t *name, size_t name_len, const uint8_t *includes, size_t includes_len,
                        const uint8_t *standard, size_t standard_len) {
    if (!relative_header(name, name_len)) return HEADER;
    if (!standard_len || standard_len >= sizeof header->standard) return HEADER;
    memcpy(header->standard, standard, standard_len);
    header->standard[standard_len] = 0;
    size_t image_dir = 0;
    for (size_t i = 0; i < origin_len; ++i)
        if (path_separator(origin[i])) image_dir = i + 1;
    header->path = resolve_header(origin, image_dir, name, name_len);

    /* Options are newline-terminated records tagged I (include) or D (define). */
    size_t count = 0;
    for (size_t i = 0; i < includes_len; ++i)
        if (includes[i] == '\n') ++count;
    if (count > (INT32_MAX - 5) / 2 || includes_len == SIZE_MAX) return ALLOCATION;
    char *directories = header->directories = malloc(includes_len + 1);
    const char **args = header->args = calloc(5 + count * 2, sizeof *args);
    if (!directories || !args) return ALLOCATION;
    if (includes_len) memcpy(directories, includes, includes_len);
    args[0] = "-x";
    args[1] = header->cpp ? "c++" : "c";
    args[2] = header->standard;
    int argc = 3;
    size_t start = 0;
    for (size_t i = 0; i < includes_len; ++i) {
        if (directories[i] != '\n') continue;
        directories[i] = 0;
        if (i == start || (directories[start] != 'I' && directories[start] != 'D')) return HEADER;
        int include = directories[start++] == 'I';
        if (include && !header->path)
            header->path = resolve_header((uint8_t *)directories + start, i - start, name, name_len);
        args[argc++] = include ? "-I" : "-D";
        args[argc++] = directories + start;
        start = i + 1;
    }
#ifdef __APPLE__
    const char *sdk = macos_sdk_path();
    if (sdk) {
        args[argc++] = "-isysroot";
        args[argc++] = sdk;
    }
#endif

    header->argc = argc;
    int status = HEADER;
    if (header->path) {
        status = LIBRARY;
        if (load_api(header)) {
            status = HEADER;
            size_t key_len = 0;
            char *key = build_primary_key(header->path, args, argc, &key_len);
            if (key) {
                TuCacheEntry *hit = find_tu_slot(key, key_len);
                if (hit && hit->is_primary) {
                    if (primary_entry_valid(hit)) {
                        hit->last_used = ++g_cache_clock;
                        ++hit->pin_count;
                        header->unit = hit->unit;
                        header->cache_epoch = hit->epoch;
                        free(key);
                        return OK;
                    }
                    evict_epoch(hit->epoch);
                }
            }
            if (header->index && !header->api.parseTranslationUnit2(header->index, header->path,
                args, argc, NULL, 0, 0, &header->unit)) {
                if (!has_errors(&header->api, header->unit)) {
                    if (key) {
                        header->cache_epoch = cache_primary_tu(header, key, key_len);
                        key = NULL;
                    }
                    status = OK;
                }
            }
            free(key);
        }
    }
    return status;
}


static unsigned find_fixed_c_enum(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    if (cursor.kind != DECL_ENUM) return NEXT;
    Header *header = opaque;
    const Api *api = &header->api;
    Token *tokens = NULL;
    unsigned count = 0;
    api->tokenize(header->unit, api->getCursorExtent(cursor), &tokens, &count);
    unsigned found = NEXT;
    for (unsigned i = 0; i < count; ++i) {
        String spelling = api->getTokenSpelling(header->unit, tokens[i]);
        const char *text = api->getCString(spelling);
        int colon = text && strcmp(text, ":") == 0;
        int body = text && strcmp(text, "{") == 0;
        api->disposeString(spelling);
        if (colon) found = BREAK;
        if (colon || body) break;
    }
    if (tokens) api->disposeTokens(header->unit, tokens, count);
    return found;
}

uint32_t zdev_foreign_c_adapter_cpp(uint8_t *opaque) {
    Header *header = (Header *)opaque;
    return !header->cpp &&
        header->api.visitChildren(header->api.getTranslationUnitCursor(header->unit), find_fixed_c_enum, header);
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
    if (has_errors(&header->api, header->unit)) goto fail;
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
    Type signature_type;
    Cursor cursor;
    int infer_name;
    int arity;
    int rank;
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

static int same_record_parameter(const Api *api, Type actual, Type expected) {
    while (actual.kind == expected.kind && (actual.kind == CLANG_POINTER || actual.kind == CLANG_LVALUE_REF)) {
        actual = api->getPointeeType(actual);
        expected = api->getPointeeType(expected);
        if (api->isConstQualifiedType(actual) != api->isConstQualifiedType(expected)
            || api->isVolatileQualifiedType(actual) != api->isVolatileQualifiedType(expected)) return 0;
    }
    if (actual.kind != CLANG_RECORD || expected.kind != CLANG_RECORD) return 0;
    String first = api->getCursorUSR(api->getTypeDeclaration(actual));
    String second = api->getCursorUSR(api->getTypeDeclaration(expected));
    const char *left = api->getCString(first);
    const char *right = api->getCString(second);
    int matches = left && *left && right && !strcmp(left, right);
    api->disposeString(first);
    api->disposeString(second);
    return matches;
}

static int is_unit_cursor(Cursor cursor) {
    return cursor.kind == DECL_UNIT || cursor.kind == DECL_UNIT_LEGACY;
}

static int qualified_equal(const Api *api, Cursor cursor, const uint8_t *text, size_t length) {
    if (is_unit_cursor(cursor)) return length == 0;
    if (cursor.kind == DECL_ENUM && api->Cursor_isAnonymous(cursor))
        return qualified_equal(api, api->getCursorSemanticParent(cursor), text, length);
    if (cursor.kind != DECL_FUNCTION && cursor.kind != DECL_FUNCTION_TEMPLATE && cursor.kind != DECL_NAMESPACE && cursor.kind != DECL_ENUM_CONSTANT
        && cursor.kind != DECL_ENUM && cursor.kind != DECL_VARIABLE && cursor.kind != DECL_STRUCT
        && cursor.kind != DECL_CLASS && cursor.kind != DECL_CLASS_TEMPLATE && cursor.kind != DECL_TYPE_ALIAS && cursor.kind != DECL_TYPEDEF) return 0;
    size_t start = length;
    while (start && text[start - 1] != ':') --start;
    String spelling = api->getCursorSpelling(cursor);
    const char *value = api->getCString(spelling);
    int matches = value && strlen(value) == length - start && !memcmp(text + start, value, length - start);
    api->disposeString(spelling);
    size_t prefix = start >= 2 ? start - 2 : 0;
    Cursor parent = api->getCursorSemanticParent(cursor);
    if (matches && qualified_equal(api, parent, text, prefix)) return 1;
    return cursor.kind == DECL_NAMESPACE && api->Cursor_isInlineNamespace(cursor)
        && qualified_equal(api, parent, text, length);
}

static Type parameter_type(const Api *api, Type function, unsigned index) {
    Type type = api->getArgType(function, index);
    Type canonical = api->getCanonicalType(type);
    if (canonical.kind == CLANG_CONSTANT_ARRAY || canonical.kind == CLANG_INCOMPLETE_ARRAY)
        return api->getArgType(api->getCanonicalType(function), index);
    return type;
}

static int signature_arity(const Api *api, Type function, const Lookup *lookup) {
    int count = api->getNumArgTypes(function);
    const uint8_t *signature = lookup->signature;
    size_t length = lookup->signature_len;
    if (!length) return count;
    if (lookup->signature_type.kind) {
        int arity = api->getNumArgTypes(lookup->signature_type);
        if (arity < 0 || arity > count) return -1;
        for (int index = 0; index < arity; ++index) {
            Type actual_type = api->getCanonicalType(parameter_type(api, function, (unsigned)index));
            Type expected_type = api->getArgType(lookup->signature_type, (unsigned)index);
            if (same_record_parameter(api, actual_type, expected_type)) continue;
            String actual = api->getTypeSpelling(actual_type);
            String expected = api->getTypeSpelling(expected_type);
            const char *spelling = api->getCString(expected);
            int matches = spelling && parameter_matches(api->getCString(actual), (Spelling){spelling, strlen(spelling)});
            api->disposeString(expected);
            api->disposeString(actual);
            if (!matches) return -1;
        }
        return arity;
    }
    if (count < 0 || length < 2 || signature[0] != '(' || signature[length - 1] != ')') return -1;
    Spelling contents = trim((Spelling){(const char *)signature + 1, length - 2});
    if (!contents.length || word_is(contents, "void")) return 0;
    size_t start = 1;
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
        if (end >= length || (signature[end] != ',' && end != length - 1)) return -1;
        Type type = parameter_type(api, function, (unsigned)index);
        String spelling = api->getTypeSpelling(type);
        String canonical = api->getTypeSpelling(api->getCanonicalType(type));
        Spelling expected = {(const char *)signature + start, end - start};
        int matches = parameter_matches(api->getCString(spelling), expected)
            || parameter_matches(api->getCString(canonical), expected);
        api->disposeString(spelling);
        api->disposeString(canonical);
        if (!matches) return -1;
        if (end == length - 1) return index + 1;
        start = end + 1;
    }
    return -1;
}

static unsigned find_default_expression(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    const Api *api = opaque;
    return api->isExpression(cursor.kind) ? BREAK : NEXT;
}

static int supports_cpp_arity(const Api *api, Cursor function, int arity, int count) {
    if (arity == count) return 1;
    Cursor definition = api->getCursorDefinition(function);
    Cursor pattern = api->getSpecializedCursorTemplate(function);
    for (int i = arity; i < count; ++i) {
        Cursor parameter = api->Cursor_getArgument(function, (unsigned)i);
        if (api->visitChildren(parameter, find_default_expression, (void *)api)) continue;
        if (!api->Cursor_isNull(definition) && !api->equalCursors(definition, function)) {
            parameter = api->Cursor_getArgument(definition, (unsigned)i);
            if (api->visitChildren(parameter, find_default_expression, (void *)api)) continue;
        }
        if (!api->Cursor_isNull(pattern)) {
            parameter = api->Cursor_getArgument(pattern, (unsigned)i);
            if (api->visitChildren(parameter, find_default_expression, (void *)api)) continue;
        }
        return 0;
    }
    return 1;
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
    if (!match_function_name(lookup, cursor)) return NEXT;
    Type type = api->getCursorType(cursor);
    int arity = signature_arity(api, type, lookup);
    int count = api->getNumArgTypes(type);
    if ((arity < 0 && lookup->signature_len) || (arity != count &&
        (!lookup->header->cpp || !supports_cpp_arity(api, cursor, arity, count))))
        return NEXT;
    int rank = 0;
    if (lookup->signature_len && lookup->header->cpp)
        rank = 2 * !api->isFunctionTypeVariadic(type) + (arity == count);
    if (rank < lookup->rank) return NEXT;
    Cursor canonical = api->getCanonicalCursor(cursor);
    if (rank == lookup->rank && lookup->status != MISSING && !api->equalCursors(canonical, lookup->cursor)) {
        lookup->status = AMBIGUOUS;
        return NEXT;
    }
    if (rank > lookup->rank || lookup->status == MISSING) {
        lookup->cursor = canonical;
        lookup->status = OK;
        lookup->rank = rank;
        lookup->arity = arity;
    }
    return NEXT;
}

uint32_t zdev_foreign_has_cpp_function(uint8_t *opaque, uint8_t *name, uintptr_t length) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Lookup lookup = { .header = header, .name = name, .name_len = length, .infer_name = 1, .status = MISSING };
    api->visitChildren(api->getTranslationUnitCursor(header->unit), find_function, &lookup);
    return lookup.status != MISSING;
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

static Type unalias_type(const Api *api, Type type) {
    while (type.kind == CLANG_ELABORATED || type.kind == CLANG_TYPEDEF) {
        type = type.kind == CLANG_ELABORATED ? api->Type_getNamedType(type)
                                           : api->getTypedefDeclUnderlyingType(api->getTypeDeclaration(type));
    }
    return type;
}

static const char record_layout_error[] = "non-natural C layout (packed, explicitly aligned, or incompatible size, alignment, or field offset)";

static int natural_type_layout(const Api *api, Type type) {
    Type canonical = api->getCanonicalType(type);
    return api->Type_getSizeOf(type) == api->Type_getSizeOf(canonical)
        && api->Type_getAlignOf(type) == api->Type_getAlignOf(canonical);
}

static Cursor record_cursor(const Api *api, Type type) {
    Cursor declaration = api->getTypeDeclaration(api->getCanonicalType(type));
    Cursor definition = api->getCursorDefinition(declaration);
    return cursor_missing(api, definition) ? declaration : definition;
}

static size_t find_value_record(const Header *header, Cursor declaration) {
    const Api *api = &header->api;
    for (size_t i = 0; i < header->record_count; ++i)
        if (api->equalCursors(header->records[i].cursor, declaration)) return i + 1;
    if (!header->cpp || cursor_missing(api, declaration)) return 0;
    String usr = api->getCursorUSR(declaration);
    const char *key = api->getCString(usr);
    size_t found = 0;
    for (size_t i = 0; key && *key && i < header->record_count; ++i) {
        String candidate = api->getCursorUSR(header->records[i].cursor);
        const char *text = api->getCString(candidate);
        int equal = text && !strcmp(text, key);
        api->disposeString(candidate);
        if (equal) { found = i + 1; break; }
    }
    api->disposeString(usr);
    return found;
}

static size_t add_value_record(Header *header, Cursor cursor, const char *name) {
    if (header->record_count == header->record_capacity) {
        if (header->record_capacity > SIZE_MAX / (2 * sizeof(ValueRecord))) return 0;
        size_t capacity = header->record_capacity ? 2 * header->record_capacity : 8;
        ValueRecord *records = realloc(header->records, capacity * sizeof(*records));
        if (!records) return 0;
        header->records = records;
        header->record_capacity = capacity;
    }
    size_t length = strlen(name);
    char *saved = malloc(length + 1);
    if (!saved) return 0;
    memcpy(saved, name, length + 1);
    header->records[header->record_count++] = (ValueRecord){ .cursor = cursor, .name = saved };
    return header->record_count;
}

typedef struct {
    Header *header;
    const uint8_t *name;
    size_t length;
    Cursor found;
    uint32_t status;
    int class_import;
    int infer_name;
    int incomplete;
} RecordLookup;

static unsigned find_record_declaration(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    RecordLookup *lookup = opaque;
    const Api *api = &lookup->header->api;
    if (cursor.kind != DECL_STRUCT && cursor.kind != DECL_UNION && cursor.kind != DECL_TYPEDEF &&
        (!lookup->header->cpp || (cursor.kind != DECL_CLASS && cursor.kind != DECL_TYPE_ALIAS))) {
        return lookup->header->cpp && cursor.kind == DECL_NAMESPACE ? CHILDREN : NEXT;
    }
    int matches = lookup->header->cpp && !lookup->infer_name
        ? qualified_equal(api, cursor, lookup->name, lookup->length)
        : cursor_name_eq(api, cursor, (const char *)lookup->name, lookup->length);
    if (!matches) {
        if (lookup->class_import && !lookup->infer_name && (cursor.kind == DECL_TYPEDEF || cursor.kind == DECL_TYPE_ALIAS)) {
            size_t tail = lookup->length;
            while (tail && lookup->name[tail - 1] != ':') --tail;
            if (tail >= 2 && qualified_equal(api, cursor, lookup->name, tail - 2)
                && api->getCanonicalType(api->getCursorType(cursor)).kind == CLANG_RECORD)
                lookup->incomplete = 1;
        }
        return lookup->class_import && (cursor.kind == DECL_CLASS || cursor.kind == DECL_STRUCT) ? CHILDREN : NEXT;
    }
    Type type = api->getCursorType(cursor);
    Type canonical = api->getCanonicalType(type);
    if (canonical.kind != CLANG_RECORD) return NEXT;
    Cursor declaration = api->getTypeDeclaration(canonical);
    if (declaration.kind == DECL_UNION) {
        snprintf(lookup->header->record_error, sizeof lookup->header->record_error,
                 "C unions cannot be imported as value structs");
        lookup->status = RECORD_INVALID;
        return BREAK;
    }
    if (!lookup->class_import && !natural_type_layout(api, type)) {
        snprintf(lookup->header->record_error, sizeof lookup->header->record_error, "%s", record_layout_error);
        lookup->status = RECORD_INVALID;
        return BREAK;
    }
    Cursor definition = api->getCursorDefinition(declaration);
    if (cursor_missing(api, definition)) {
        lookup->incomplete = 1;
        return NEXT;
    }
    if (lookup->status == OK && !api->equalCursors(lookup->found, definition)) {
        lookup->status = AMBIGUOUS;
        return BREAK;
    }
    lookup->found = definition;
    lookup->status = OK;
    return NEXT;
}

static Cursor parse_cpp_record_type(Header *header, const uint8_t *name, size_t length, Unit *specialization);

uint32_t zdev_foreign_select_record(uint8_t *opaque, uint8_t *name, uintptr_t length, uintptr_t *id) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    if (header->cpp && length >= 2 && name[0] == ':' && name[1] == ':') {
        name += 2;
        length -= 2;
    }
    snprintf(header->record_error, sizeof header->record_error,
             "value selection requires a complete C struct definition");
    RecordLookup lookup = { .header = header, .name = name, .length = length, .status = RECORD_INVALID };
    api->visitChildren(api->getTranslationUnitCursor(header->unit), find_record_declaration, &lookup);
    Unit specialization = NULL;
    if (lookup.status != OK && header->cpp && (lookup.incomplete || memchr(name, '<', length))) {
        lookup.found = parse_cpp_record_type(header, name, length, &specialization);
        if (!cursor_missing(api, lookup.found)) lookup.status = OK;
    }
    if (lookup.status != OK) return lookup.status;
    size_t record = find_value_record(header, lookup.found);
    if (!record) {
        if (length >= sizeof header->record_error) {
            if (specialization) release_unit(api, specialization);
            return TYPE;
        }
        char spelling[sizeof header->record_error];
        memcpy(spelling, name, length);
        spelling[length] = 0;
        record = add_value_record(header, lookup.found, spelling);
        if (!record) {
            if (specialization) release_unit(api, specialization);
            return ALLOCATION;
        }
        header->records[record - 1].specialization = specialization;
    } else if (specialization) {
        release_unit(api, specialization);
    }
    header->records[record - 1].selected = 1;
    header->declaration = header->records[record - 1].cursor;
    *id = record;
    return OK;
}

static uint32_t inspect_record(Header *header, size_t id, unsigned depth);

static uint32_t inspect_record_field_type(Header *header, Type type, unsigned depth) {
    const Api *api = &header->api;
    if (depth > 128) return TYPE;
    if (!natural_type_layout(api, type)) {
        snprintf(header->record_error, sizeof header->record_error, "%s", record_layout_error);
        return RECORD_INVALID;
    }
    Type canonical = api->getCanonicalType(type);
    if (canonical.kind == CLANG_CONSTANT_ARRAY && api->getArraySize(canonical) > 0)
        return inspect_record_field_type(header, api->getArrayElementType(unalias_type(api, type)), depth + 1);
    if (canonical.kind == CLANG_INCOMPLETE_ARRAY) {
        snprintf(header->record_error, sizeof header->record_error, "flexible array members are unsupported");
        return RECORD_INVALID;
    }
    if (canonical.kind == CLANG_RECORD) {
        Cursor cursor = record_cursor(api, type);
        if (cursor.kind != DECL_STRUCT && (!header->cpp || cursor.kind != DECL_CLASS)) {
            snprintf(header->record_error, sizeof header->record_error,
                     "nested values require complete C structs; C unions are unsupported");
            return RECORD_INVALID;
        }
        size_t id = find_value_record(header, cursor);
        if (!id) {
            String spelling = api->getTypeSpelling(type);
            const char *name = api->getCString(spelling);
            if (name) {
                if (strncmp(name, "struct ", 7) == 0) name += 7;
                if (header->cpp || (word_byte(*name) && strspn(name, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_") == strlen(name)))
                    id = add_value_record(header, cursor, name);
            }
            api->disposeString(spelling);
            if (!id) {
                snprintf(header->record_error, sizeof header->record_error,
                         "nested C struct needs an explicit value selection with a unique name");
                return RECORD_INVALID;
            }
        }
        return inspect_record(header, id, depth + 1);
    }
    if (abi_type(header, type, api->getNullCursor()) > ABI_VOID) return OK;
    snprintf(header->record_error, sizeof header->record_error, "unsupported C type in a value struct field");
    return RECORD_INVALID;
}

typedef struct {
    Header *header;
    CursorVec fields;
    size_t size;
    size_t alignment;
    unsigned depth;
    uint32_t status;
} RecordInspection;

static unsigned inspect_record_child(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    RecordInspection *inspection = opaque;
    Header *header = inspection->header;
    const Api *api = &header->api;
    if (api->Cursor_isAnonymousRecordDecl(cursor)) {
        snprintf(header->record_error, sizeof header->record_error, "anonymous fields are unsupported");
        goto invalid;
    }
    if (cursor.kind == ATTR_PACKED || cursor.kind == ATTR_ALIGNED) goto layout_error;
    if (cursor.kind != DECL_FIELD) return NEXT;
    if (header->cpp && api->getCXXAccessSpecifier(cursor) != ACCESS_PUBLIC) {
        snprintf(header->record_error, sizeof header->record_error, "C++ value fields must be public");
        goto invalid;
    }
    if (api->Cursor_isBitField(cursor)) {
        String name = api->getCursorSpelling(cursor);
        const char *spelling = api->getCString(name);
        snprintf(header->record_error, sizeof header->record_error, "bitfield '%s' is unsupported", spelling ? spelling : "");
        api->disposeString(name);
        goto invalid;
    }
    Type type = api->getCursorType(cursor);
    inspection->status = inspect_record_field_type(header, type, inspection->depth + 1);
    if (inspection->status != OK) return BREAK;
    Type canonical = api->getCanonicalType(type);
    long long size = api->Type_getSizeOf(canonical);
    long long alignment = api->Type_getAlignOf(canonical);
    long long offset = api->Cursor_getOffsetOfField(cursor);
    if (size <= 0 || alignment <= 0 || offset < 0) goto layout_error;
    size_t align = (size_t)alignment;
    size_t remainder = inspection->size % align;
    size_t padding = remainder ? align - remainder : 0;
    if (inspection->size > SIZE_MAX - padding) goto layout_error;
    size_t natural = inspection->size + padding;
    if (offset % 8 || (uint64_t)(offset / 8) != natural || (uint64_t)size > SIZE_MAX - natural) goto layout_error;
    inspection->size = natural + (size_t)size;
    if (align > inspection->alignment) inspection->alignment = align;
    if (!cursor_vec_push(&inspection->fields, cursor)) {
        inspection->status = ALLOCATION;
        return BREAK;
    }
    return NEXT;
layout_error:
    snprintf(header->record_error, sizeof header->record_error, "%s", record_layout_error);
invalid:
    inspection->status = RECORD_INVALID;
    return BREAK;
}

static unsigned inspect_instantiated_field(Cursor cursor, void *opaque) {
    RecordInspection *inspection = opaque;
    return inspect_record_child(cursor, inspection->header->api.getNullCursor(), opaque);
}

static int cpp_value_traits(Header *header, const char *name) {
    static const char suffix[] = ".zeo-value-traits.cpp";
    const Api *api = &header->api;
    size_t path_len = strlen(header->path);
    size_t name_len = strlen(name);
    if (path_len > 32768 || name_len > 32768 || strpbrk(header->path, "\"\r\n")) return 0;
    for (size_t i = 0; i < name_len; ++i)
        if (!word_byte(name[i]) && !strchr(":<>, +-*&", name[i])) return 0;
    int cached = 0;
    if (lookup_result_cache(header->cache_epoch, RESULT_VALUE_TRAITS, name, name_len, &cached))
        return cached;
    char *path = malloc(path_len + sizeof suffix);
    size_t capacity = path_len + name_len + 256;
    char *source = malloc(capacity);
    if (!path || !source) {
        free(path);
        free(source);
        return 0;
    }
    memcpy(path, header->path, path_len);
    memcpy(path + path_len, suffix, sizeof suffix);
    int used = snprintf(source, capacity,
        "#include \"%s\"\nnamespace { using zdev_value = ::%s; "
        "static_assert(__is_class(zdev_value) && __is_trivially_copyable(zdev_value) && __is_standard_layout(zdev_value)); }\n",
        header->path, name);
    Unit unit = parse_cached_probe_tu(header, path, source, (size_t)used, 0);
    int valid = unit && !has_errors(api, unit);
    if (unit) {
        release_unit(api, unit);
        store_result_cache(header->cache_epoch, RESULT_VALUE_TRAITS, name, name_len, valid);
    }
    free(source);
    free(path);
    return valid;
}

static uint32_t inspect_record(Header *header, size_t id, unsigned depth) {
    if (depth > 128) return TYPE;
    if (header->records[id - 1].fields) return OK;
    const Api *api = &header->api;
    Cursor cursor = header->records[id - 1].cursor;
    if (header->cpp && !cpp_value_traits(header, header->records[id - 1].name)) {
        snprintf(header->record_error, sizeof header->record_error,
                 "C++ value types must be trivially copyable and standard-layout");
        return RECORD_INVALID;
    }
    RecordInspection inspection = { .header = header, .alignment = 1, .depth = depth, .status = OK };
    api->visitChildren(cursor, inspect_record_child, &inspection);
    if (inspection.status == OK && !inspection.fields.len && header->cpp)
        api->Type_visitFields(api->getCursorType(cursor), inspect_instantiated_field, &inspection);
    if (inspection.status == OK) {
        Type type = api->getCursorType(cursor);
        size_t remainder = inspection.size % inspection.alignment;
        size_t padding = remainder ? inspection.alignment - remainder : 0;
        if (!inspection.fields.len) {
            snprintf(header->record_error, sizeof header->record_error, "value structs require at least one named field");
            inspection.status = RECORD_INVALID;
        } else if (inspection.size > SIZE_MAX - padding ||
                   (uint64_t)api->Type_getSizeOf(type) != inspection.size + padding ||
                   (uint64_t)api->Type_getAlignOf(type) != inspection.alignment) {
            snprintf(header->record_error, sizeof header->record_error, "%s", record_layout_error);
            inspection.status = RECORD_INVALID;
        }
    }
    if (inspection.status == OK) {
        header->records[id - 1].fields = inspection.fields.items;
        header->records[id - 1].field_count = inspection.fields.len;
    } else {
        free(inspection.fields.items);
    }
    return inspection.status;
}

uint32_t zdev_foreign_inspect_record(uint8_t *opaque, uintptr_t id) {
    Header *header = (Header *)opaque;
    uint32_t status = inspect_record(header, id, 0);
    if (header->cpp && status == RECORD_INVALID && !strcmp(header->record_error, record_layout_error))
        snprintf(header->record_error, sizeof header->record_error, "C++ value type does not have natural C field layout");
    return status;
}

static size_t cpp_class_type(const Header *header, Type type, int owned) {
    const Api *api = &header->api;
    type = api->getCanonicalType(type);
    if (type.kind == CLANG_LVALUE_REF) type = api->getPointeeType(type);
    if (type.kind != CLANG_RECORD) return 0;
    Cursor declaration = api->getTypeDeclaration(type);
    String usr = api->getCursorUSR(declaration);
    const char *name = api->getCString(usr);
    size_t id = 0;
    for (size_t i = 0; name && *name && i < header->class_count; ++i) {
        if (owned >= 0 && header->classes[i].owned != owned) continue;
        String candidate = api->getCursorUSR(header->classes[i].declaration);
        const char *match = api->getCString(candidate);
        int equal = match && !strcmp(name, match);
        api->disposeString(candidate);
        if (equal) {
            id = i + 1;
            break;
        }
    }
    api->disposeString(usr);
    return id;
}

static int std_template(const Api *api, Type type, const char *name) {
    if (type.kind != CLANG_RECORD) return 0;
    Cursor declaration = api->getTypeDeclaration(type);
    if (!cursor_name_is(api, declaration, name)) return 0;
    Cursor scope = api->getCursorSemanticParent(declaration);
    while (scope.kind == DECL_NAMESPACE && api->Cursor_isInlineNamespace(scope))
        scope = api->getCursorSemanticParent(scope);
    return scope.kind == DECL_NAMESPACE && cursor_name_is(api, scope, "std")
        && is_unit_cursor(api->getCursorSemanticParent(scope));
}

static int std_byte_string(const Api *api, Type type, int owned) {
    if (type.kind == CLANG_LVALUE_REF) type = api->getPointeeType(type);
    if (!std_template(api, type, owned ? "basic_string" : "basic_string_view")) return 0;
    Type element = api->Type_getTemplateArgumentAsType(type, 0);
    Type traits = api->getCanonicalType(api->Type_getTemplateArgumentAsType(type, 1));
    if ((element.kind != CLANG_CHAR_S && element.kind != CLANG_CHAR_U) || !std_template(api, traits, "char_traits")
        || api->Type_getTemplateArgumentAsType(traits, 0).kind != element.kind) return 0;
    if (!owned) return 1;
    Type allocator = api->getCanonicalType(api->Type_getTemplateArgumentAsType(type, 2));
    return std_template(api, allocator, "allocator")
        && api->Type_getTemplateArgumentAsType(allocator, 0).kind == element.kind;
}

static int cpp_value_abi(Header *header, Type type) {
    const Api *api = &header->api;
    Cursor record = record_cursor(api, type);
    if (cursor_missing(api, record)) return 0;
    size_t previous_count = header->record_count;
    size_t id = find_value_record(header, record);
    if (!id) {
        String spelling = api->getTypeSpelling(api->getCanonicalType(type));
        const char *name = api->getCString(spelling);
        if (name) id = add_value_record(header, record, name);
        api->disposeString(spelling);
    }
    if (id && inspect_record(header, id, 0) == OK) {
        header->records[id - 1].selected = 1;
        return 1;
    }
    while (header->record_count > previous_count) {
        ValueRecord *added = &header->records[--header->record_count];
        free(added->fields);
        free(added->name);
    }
    return 0;
}

static uint32_t function_abi_type(Header *header, Type type, Cursor origin) {
    const Api *api = &header->api;
    Type canonical = api->getCanonicalType(type);
    if (header->cpp && std_byte_string(api, canonical, 1)) {
        if (origin.kind == DECL_FIELD) {
            snprintf(header->record_error, sizeof header->record_error, "std::string fields are unsupported");
            return 0;
        }
        int reference = canonical.kind == CLANG_LVALUE_REF;
        if (reference && !api->isConstQualifiedType(api->getPointeeType(canonical))) {
            if (origin.kind != DECL_PARAMETER) return ABI_POINTER;
            snprintf(header->record_error, sizeof header->record_error, "mutable std::string& is unsupported");
            return 0;
        }
        if (origin.kind == DECL_PARAMETER) return ABI_CPP_STRING_ARG;
        return reference ? ABI_CPP_VIEW : ABI_CPP_STRING;
    }
    if (header->cpp && std_byte_string(api, canonical, 0)) {
        if (canonical.kind == CLANG_LVALUE_REF && !api->isConstQualifiedType(api->getPointeeType(canonical))) return 0;
        return origin.kind == DECL_PARAMETER ? ABI_TEXT : ABI_CPP_VIEW;
    }
    if (header->cpp && canonical.kind == CLANG_LVALUE_REF) {
        Type pointee = api->getPointeeType(canonical);
        if (api->getCanonicalType(pointee).kind == CLANG_RECORD) {
            size_t id = find_value_record(header, record_cursor(api, pointee));
            if (id && header->records[id - 1].selected &&
                (origin.kind != DECL_PARAMETER || api->isConstQualifiedType(pointee))) return ABI_RECORD;
            size_t owner = cpp_class_type(header, canonical, -1);
            if (owner && (origin.kind == DECL_PARAMETER || !header->classes[owner - 1].owned)) return ABI_CPP_HANDLE;
            if (!owner && (origin.kind != DECL_PARAMETER || api->isConstQualifiedType(pointee)) && cpp_value_abi(header, pointee))
                return ABI_RECORD;
            header->record_error[0] = 0;
            return ABI_POINTER;
        }
        if (scalar_type(header, pointee, origin) > ABI_VOID) return ABI_POINTER;
    }
    if (canonical.kind == CLANG_RECORD) {
        if (!natural_type_layout(api, type)) {
            snprintf(header->record_error, sizeof header->record_error, "%s", record_layout_error);
            return 0;
        }
        size_t id = find_value_record(header, record_cursor(api, type));
        if (id && header->records[id - 1].selected) return ABI_RECORD;
        if (header->cpp) {
            if (origin.kind == DECL_FIELD && cpp_class_type(header, type, 0)) return ABI_CPP_HANDLE;
            if (origin.kind != DECL_FIELD && origin.kind != DECL_PARAMETER && cpp_class_type(header, type, 1)) return ABI_CPP_HANDLE;
            if (!cpp_class_type(header, type, -1) && cpp_value_abi(header, type)) return ABI_RECORD;
            if (header->record_error[0]) return 0;
        }
        String spelling = api->getTypeSpelling(type);
        const char *name = api->getCString(spelling);
        if (!name) name = "";
        if (strncmp(name, "struct ", 7) == 0) name += 7;
        if (header->cpp) {
            const char *message = cpp_value_traits(header, name) ? "requires a value selection"
                                                               : "must be trivially copyable and standard-layout";
            snprintf(header->record_error, sizeof header->record_error, "C++ value type '%s' %s", name, message);
        } else {
            snprintf(header->record_error, sizeof header->record_error,
                     "C struct '%s' needs an explicit 'value %s;' selection for use by value", name, name);
        }
        api->disposeString(spelling);
        return 0;
    }
    return abi_type(header, type, origin);
}

static unsigned find_constant(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    Lookup *lookup = opaque;
    const Api *api = &lookup->header->api;
    switch (cursor.kind) {
    case DECL_ENUM:
    case DECL_NAMESPACE:
    case DECL_STRUCT:
    case DECL_CLASS:
    case DECL_LINKAGE:
    case DECL_UNEXPOSED:
        return CHILDREN;
    case DECL_VARIABLE:
        if (!lookup->header->cpp) return NEXT;
        break;
    case DECL_ENUM_CONSTANT:
        break;
    default:
        return NEXT;
    }
    int matches = match_function_name(lookup, cursor);
    if (!matches && !lookup->header->cpp && cursor.kind == DECL_ENUM_CONSTANT)
        matches = cursor_name_eq(api, cursor, (const char *)lookup->name, lookup->name_len);
    if (!matches) return NEXT;
    Cursor canonical = api->getCanonicalCursor(cursor);
    if (lookup->status == OK && !api->equalCursors(canonical, lookup->cursor)) {
        lookup->status = AMBIGUOUS;
        return BREAK;
    }
    lookup->cursor = canonical;
    lookup->status = OK;
    return NEXT;
}

typedef struct {
    const Api *api;
    const char *path;
    const char *name;
    Cursor definition;
    Cursor value;
    Cursor address;
    Cursor normal;
    Cursor shifted;
    Cursor wide;
    Cursor size;
} MacroProbe;

static unsigned find_macro_probe(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    MacroProbe *probe = opaque;
    if (cursor.kind != MACRO_EXPANSION && cursor.kind != DECL_VARIABLE) return NEXT;
    const Api *api = probe->api;
    void *file = NULL;
    unsigned line = 0;
    api->getSpellingLocation(api->getCursorLocation(cursor), &file, &line, NULL, NULL);
    if (!file) return NEXT;
    String filename = api->getFileName(file);
    const char *path = api->getCString(filename);
    int own = path && !strcmp(path, probe->path);
    api->disposeString(filename);
    if (!own) return NEXT;
    if (cursor.kind == MACRO_EXPANSION) {
        if (line == 2 && cursor_name_is(api, cursor, probe->name))
            probe->definition = api->getCursorReferenced(cursor);
    } else if (cursor_name_is(api, cursor, "__zeo_foreign_probe_value")) {
        probe->value = cursor;
    } else if (cursor_name_is(api, cursor, "__zeo_foreign_probe_address")) {
        probe->address = cursor;
    } else if (cursor_name_is(api, cursor, "__zeo_foreign_probe_normal")) {
        probe->normal = cursor;
    } else if (cursor_name_is(api, cursor, "__zeo_foreign_probe_shifted")) {
        probe->shifted = cursor;
    } else if (cursor_name_is(api, cursor, "__zeo_foreign_probe_wide")) {
        probe->wide = cursor;
    } else if (cursor_name_is(api, cursor, "__zeo_foreign_probe_size")) {
        probe->size = cursor;
    }
    return NEXT;
}

static const char *const context_macros[] = {
    "__LINE__", "__FILE__", "__FILE_NAME__", "__COUNTER__", "__DATE__", "__TIME__",
    "__TIMESTAMP__", "__BASE_FILE__", "__INCLUDE_LEVEL__"
};

static int expansion_builtin(const char *text, int wide_keywords) {
    while (*text) {
        if (*text == '"' || *text == '\'') {
            int delimiter = *text++;
            while (*text && *text != delimiter) {
                if (*text == '\\' && text[1]) ++text;
                ++text;
            }
            if (*text) ++text;
            continue;
        }
        const char *start = text;
        while (*text && word_byte(*text)) ++text;
        Spelling word = {start, (size_t)(text - start)};
        if (!word.length) {
            ++text;
            continue;
        }
        if (word_is(word, "__func__") || word_is(word, "__FUNCTION__") || word_is(word, "__PRETTY_FUNCTION__")
            || word_is(word, "__FUNCSIG__") || word_is(word, "__FUNCDNAME__")
            || (wide_keywords && (word_is(word, "L__FUNCTION__") || word_is(word, "L__FUNCSIG__")))) return 1;
        if (word_is(word, "__builtin_LINE") || word_is(word, "__builtin_COLUMN") || word_is(word, "__builtin_FILE")
            || word_is(word, "__builtin_FUNCTION") || word_is(word, "__builtin_FILE_NAME")
            || word_is(word, "__builtin_FUNCSIG") || word_is(word, "__builtin_source_location")) {
            while (isspace((unsigned char)*text)) ++text;
            if (*text == '(') return 1;
        }
    }
    return 0;
}

static int expansion_status(const MacroProbe *probe) {
    const Api *api = probe->api;
    Evaluation normal = api->Cursor_Evaluate(probe->normal);
    Evaluation shifted = api->Cursor_Evaluate(probe->shifted);
    Evaluation wide = api->Cursor_Evaluate(probe->wide);
    const char *first = normal && api->EvalResult_getKind(normal) == EVAL_STRING ? api->EvalResult_getAsStr(normal) : NULL;
    const char *second = shifted && api->EvalResult_getKind(shifted) == EVAL_STRING ? api->EvalResult_getAsStr(shifted) : NULL;
    int wide_keywords = wide && api->EvalResult_getAsLongLong(wide) != 0;
    int status = CONSTANT_VALUE;
    if (first && second)
        status = strcmp(first, second) || expansion_builtin(first, wide_keywords) ? MACRO_CONTEXT : OK;
    if (normal) api->EvalResult_dispose(normal);
    if (shifted) api->EvalResult_dispose(shifted);
    if (wide) api->EvalResult_dispose(wide);
    return status;
}

static unsigned collect_macro_definitions(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    CursorVec *definitions = opaque;
    if (cursor.kind == MACRO_DEFINITION && !cursor_vec_push(definitions, cursor)) return BREAK;
    return NEXT;
}

static int macro_pastes(const Api *api, Unit unit, Cursor definition) {
    Token *tokens = NULL;
    unsigned count = 0;
    api->tokenize(unit, api->getCursorExtent(definition), &tokens, &count);
    int pasted = 0;
    for (unsigned i = 1; i < count && !pasted; ++i) {
        String spelling = api->getTokenSpelling(unit, tokens[i]);
        const char *text = api->getCString(spelling);
        pasted = text && (!strcmp(text, "##") || !strcmp(text, "%:%:"));
        api->disposeString(spelling);
    }
    if (tokens) api->disposeTokens(unit, tokens, count);
    return pasted;
}

static int paste_dependencies(const Header *header, Cursor trigger, CursorVec *pastes) {
    const Api *api = &header->api;
    Unit unit = header->probe;
    CursorVec definitions = {0}, pending = {0};
    int success = cursor_vec_push(&pending, trigger);
    if (success) success = !api->visitChildren(api->getTranslationUnitCursor(unit), collect_macro_definitions, &definitions);
    for (size_t index = 0; success && index < pending.len; ++index) {
        Cursor macro = pending.items[index];
        if (macro_pastes(api, unit, macro)) {
            String spelling = api->getCursorSpelling(macro);
            const char *name = api->getCString(spelling);
            int seen = !name;
            for (size_t i = 0; i < pastes->len && !seen; ++i)
                seen = cursor_name_is(api, pastes->items[i], name);
            if (!seen) success = cursor_vec_push(pastes, macro);
            api->disposeString(spelling);
        }
        if (!success) break;
        Token *tokens = NULL;
        unsigned count = 0;
        api->tokenize(unit, api->getCursorExtent(macro), &tokens, &count);
        for (unsigned i = 1; success && i < count; ++i) {
            if (api->getTokenKind(tokens[i]) != TOKEN_IDENTIFIER) continue;
            String spelling = api->getTokenSpelling(unit, tokens[i]);
            const char *name = api->getCString(spelling);
            if (name) {
                for (size_t j = 0; success && j < definitions.len; ++j) {
                    Cursor candidate = definitions.items[j];
                    if (cursor_name_is(api, candidate, name) && !cursor_vec_contains(api, &pending, candidate))
                        success = cursor_vec_push(&pending, candidate);
                }
            }
            api->disposeString(spelling);
        }
        if (tokens) api->disposeTokens(unit, tokens, count);
    }
    free(definitions.items);
    free(pending.items);
    return success;
}

typedef struct {
    const Api *api;
    const char *path;
    Cursor *definitions;
    size_t count;
} ActiveMacros;

static unsigned capture_active_macro(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    if (cursor.kind != MACRO_EXPANSION) return NEXT;
    ActiveMacros *active = opaque;
    const Api *api = active->api;
    void *file = NULL;
    unsigned line = 0;
    api->getSpellingLocation(api->getCursorLocation(cursor), &file, &line, NULL, NULL);
    if (!file || line < 2 || (line & 1) || (size_t)(line / 2) > active->count) return NEXT;
    String filename = api->getFileName(file);
    const char *actual = api->getCString(filename);
    if (actual && !strcmp(actual, active->path))
        active->definitions[line / 2 - 1] = api->getCursorReferenced(cursor);
    api->disposeString(filename);
    return NEXT;
}

static int inspect_paste_context(Header *header, const MacroProbe *probe, const char *source, size_t shifted_start) {
    const Api *api = probe->api;
    CursorVec pastes = {0};
    Unit lookup = NULL, altered = NULL;
    char *buffer = NULL;
    Cursor *active = NULL;
    int status = ALLOCATION;
    if (!paste_dependencies(header, probe->definition, &pastes)) goto done;
    if (!pastes.len) {
        status = OK;
        goto done;
    }
    size_t capacity = strlen(source) + 1;
    for (size_t i = 0; i < pastes.len; ++i) {
        String spelling = api->getCursorSpelling(pastes.items[i]);
        const char *name = api->getCString(spelling);
        size_t length = name ? strlen(name) : 0;
        api->disposeString(spelling);
        if (length > 32768 || capacity > UINT32_MAX - 2 * length - 64) goto done;
        capacity += 2 * length + 64;
    }
    buffer = malloc(capacity);
    active = calloc(pastes.len, sizeof *active);
    if (!buffer || !active) goto done;
    const char *first_line = strchr(source, '\n');
    size_t used = (size_t)(first_line - source) + 1;
    memcpy(buffer, source, used);
    for (size_t i = 0; i < pastes.len; ++i) {
        active[i] = api->getNullCursor();
        String spelling = api->getCursorSpelling(pastes.items[i]);
        used += (size_t)snprintf(buffer + used, capacity - used, "#ifdef %s\n#endif\n", api->getCString(spelling));
        api->disposeString(spelling);
    }
    UnsavedFile unsaved = {probe->path, buffer, (unsigned long)used};
    status = CONSTANT_VALUE;
    if (api->parseTranslationUnit2(header->index, probe->path, header->args, header->argc,
            &unsaved, 1, DETAILED_PREPROCESSING, &lookup)) goto done;
    ActiveMacros selected = {api, probe->path, active, pastes.len};
    api->visitChildren(api->getTranslationUnitCursor(lookup), capture_active_macro, &selected);
    memcpy(buffer, source, shifted_start);
    used = shifted_start;
    for (size_t i = 0; i < pastes.len; ++i) {
        Cursor macro = active[i];
        if (cursor_missing(api, macro) || !macro_pastes(api, lookup, macro)) continue;
        String spelling = api->getCursorSpelling(macro);
        const char *name = api->getCString(spelling);
        used += (size_t)snprintf(buffer + used, capacity - used,
            "#undef %s\n#define %s%s __zeo_foreign_probe_paste\n", name, name,
            api->Cursor_isMacroFunctionLike(macro) ? "(...)" : "");
        api->disposeString(spelling);
    }
    if (used == shifted_start) {
        status = OK;
        goto done;
    }
    size_t tail = strlen(source + shifted_start);
    memcpy(buffer + used, source + shifted_start, tail + 1);
    unsaved.length = (unsigned long)(used + tail);
    if (api->parseTranslationUnit2(header->index, probe->path, header->args, header->argc,
            &unsaved, 1, DETAILED_PREPROCESSING, &altered)) goto done;
    MacroProbe changed = *probe;
    changed.normal = changed.shifted = changed.wide = api->getNullCursor();
    api->visitChildren(api->getTranslationUnitCursor(altered), find_macro_probe, &changed);
    status = expansion_status(&changed);
done:
    if (altered) release_unit(api, altered);
    if (lookup) release_unit(api, lookup);
    free(buffer);
    free(active);
    free(pastes.items);
    return status;
}

static int inspect_macro(Header *header, const char *name, MacroProbe *probe) {
    static const char suffix[] = ".zeo-constant-probe";
    size_t path_len = strlen(header->path), name_len = strlen(name);
    if (name_len > 32768 || path_len > 32768 || strpbrk(header->path, "\"\r\n")) return TYPE;
    char *path = malloc(path_len + sizeof suffix);
    size_t capacity = 2048 + path_len + 5 * name_len;
    char *source = malloc(capacity);
    if (!path || !source) {
        free(path);
        free(source);
        return ALLOCATION;
    }
    memcpy(path, header->path, path_len);
    memcpy(path + path_len, suffix, sizeof suffix);
    size_t used = (size_t)snprintf(source, capacity,
        "#include \"%s\"\n#ifdef %s\n#endif\n"
        "#define __zeo_foreign_probe_quote(...) #__VA_ARGS__\n"
        "#define __zeo_foreign_probe_expand(...) __zeo_foreign_probe_quote(__VA_ARGS__)\n"
        "static const int __zeo_foreign_probe_wide = !__is_identifier(L__FUNCTION__);\n"
        "static const char *__zeo_foreign_probe_normal = __zeo_foreign_probe_expand(%s);\n"
        "%s __zeo_foreign_probe_value = %s%s%s;\n",
        header->path, name, name, header->cpp ? "static constexpr auto" : "static const __auto_type",
        header->cpp ? "" : "(", name, header->cpp ? "" : ")");
    if (header->cpp)
        used += (size_t)snprintf(source + used, capacity - used,
            "static constexpr auto __zeo_foreign_probe_size = sizeof(%s);\n", name);
    else
        used += (size_t)snprintf(source + used, capacity - used,
            "static const __UINTPTR_TYPE__ __zeo_foreign_probe_address = (__UINTPTR_TYPE__)(%s);\n", name);
    for (size_t i = 0; i < sizeof context_macros / sizeof *context_macros; ++i)
        used += (size_t)snprintf(source + used, capacity - used,
            "#undef %s\n#define %s __zeo_foreign_probe_context_%s\n",
            context_macros[i], context_macros[i], context_macros[i]);
    const size_t shifted_start = used;
    used += (size_t)snprintf(source + used, capacity - used,
        "static const char *__zeo_foreign_probe_shifted = __zeo_foreign_probe_expand(%s);\n", name);
    UnsavedFile unsaved = {path, source, (unsigned long)used};
    const Api *api = &header->api;
    int status = CONSTANT_VALUE;
    if (!api->parseTranslationUnit2(header->index, path, header->args, header->argc,
            &unsaved, 1, DETAILED_PREPROCESSING, &header->probe)) {
        probe->api = api;
        probe->path = path;
        probe->name = name;
        probe->definition = api->getNullCursor();
        probe->value = probe->address = probe->normal = probe->shifted = probe->wide = probe->size = probe->definition;
        api->visitChildren(api->getTranslationUnitCursor(header->probe), find_macro_probe, probe);
        if (cursor_missing(api, probe->definition)) status = MACRO_UNDEFINED;
        else if (api->Cursor_isMacroFunctionLike(probe->definition)) status = FUNCTION_MACRO;
        else if ((status = expansion_status(probe)) == OK) {
            status = inspect_paste_context(header, probe, source, shifted_start);
            if (status == OK && has_errors(api, header->probe)) status = CONSTANT_VALUE;
        }
    }
    free(source);
    free(path);
    return status;
}

static int signed_abi(uint32_t abi) {
    return (abi >= ABI_I8 && abi <= ABI_I64) || abi == ABI_ISIZE;
}

typedef struct { const Api *api; Evaluation result; } EvaluateChild;

static unsigned evaluate_child(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    EvaluateChild *evaluation = opaque;
    evaluation->result = evaluation->api->Cursor_Evaluate(cursor);
    if (evaluation->result) return BREAK;
    return cursor.kind == EXPR_UNEXPOSED || cursor.kind == EXPR_PAREN ? CHILDREN : NEXT;
}

static Evaluation evaluate_initializer(const Api *api, Cursor value) {
    EvaluateChild evaluation = {api, api->Cursor_Evaluate(value)};
    if (!evaluation.result) api->visitChildren(value, evaluate_child, &evaluation);
    return evaluation.result;
}

uint32_t zdev_foreign_constant(uint8_t *opaque, uint8_t *text, uintptr_t length, uint32_t macro,
                              uint32_t *code, uint64_t *bits, uint32_t *negative) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    free(header->constant_string);
    header->constant_string = NULL;
    if (header->probe) {
        release_unit(api, header->probe);
        header->probe = NULL;
    }
    *negative = 0;
    Cursor value;
    Cursor address = api->getNullCursor();
    Cursor size = api->getNullCursor();
    if (macro) {
        if (!length || length > 32768) return TYPE;
        for (size_t i = 0; i < length; ++i)
            if (!word_byte((char)text[i])) return TYPE;
        char *name = malloc(length + 1);
        if (!name) return ALLOCATION;
        memcpy(name, text, length);
        name[length] = 0;
        MacroProbe probe = {0};
        int status = inspect_macro(header, name, &probe);
        free(name);
        if (status != OK) return (uint32_t)status;
        header->declaration = probe.definition;
        value = probe.value;
        address = probe.address;
        size = probe.size;
    } else {
        Lookup lookup = {0};
        lookup.header = header;
        lookup.name = text;
        lookup.name_len = length;
        if (length >= 2 && text[0] == ':' && text[1] == ':') {
            lookup.name += 2;
            lookup.name_len -= 2;
        }
        lookup.status = MISSING;
        api->visitChildren(api->getTranslationUnitCursor(header->unit), find_constant, &lookup);
        if (lookup.status != OK) return lookup.status;
        value = header->declaration = lookup.cursor;
    }
    if (cursor_missing(api, value)) return CONSTANT_VALUE;
    Type type = api->getCursorType(value);
    header->constant_type = type;
    if (value.kind == DECL_ENUM_CONSTANT) {
        *code = scalar_type(header, type, value);
        if (!*code) return TYPE;
        if (signed_abi(*code)) {
            long long integer = api->getEnumConstantDeclValue(value);
            *negative = integer < 0;
            *bits = *negative ? UINT64_C(0) - (uint64_t)integer : (uint64_t)integer;
        } else {
            *bits = (uint64_t)api->getEnumConstantDeclUnsignedValue(value);
        }
        return OK;
    }
    if (!macro && !api->isConstQualifiedType(type)) return CONSTANT_VALUE;
    *code = abi_type(header, type, value);
    Type canonical = api->getCanonicalType(type);
    if (!header->cpp && canonical.kind == CLANG_POINTER) {
        Type pointee = api->getPointeeType(canonical);
        if (*code != ABI_CALLBACK && (pointee.kind == CLANG_FUNCTION_PROTO || pointee.kind == CLANG_FUNCTION_NOPROTO))
            return CALLBACK_TYPE;
        value = address;
    }
    Evaluation eval = header->cpp ? evaluate_initializer(api, value) : api->Cursor_Evaluate(value);
    if (!eval) return !header->cpp && canonical.kind == CLANG_POINTER ? POINTER_ADDRESS : CONSTANT_VALUE;
    unsigned kind = api->EvalResult_getKind(eval);
    int status = CONSTANT_VALUE;
    if (kind == EVAL_INT && *code && *code != ABI_VOID && *code != ABI_F32 && *code != ABI_F64) {
        if (macro && !header->cpp && canonical.kind != CLANG_POINTER) *code = ABI_I64;
        uint64_t integer = api->EvalResult_isUnsignedInt(eval) ? (uint64_t)api->EvalResult_getAsUnsigned(eval)
                                                            : (uint64_t)api->EvalResult_getAsLongLong(eval);
        *negative = signed_abi(*code) && integer > INT64_MAX;
        *bits = *negative ? UINT64_C(0) - integer : integer;
        status = OK;
    } else if (kind == EVAL_FLOAT && header->cpp) {
        double number = api->EvalResult_getAsDouble(eval);
        if (*code == ABI_F32) {
            float narrowed = (float)number;
            uint32_t binary;
            memcpy(&binary, &narrowed, sizeof binary);
            *bits = binary;
            status = OK;
        } else if (*code == ABI_F64) {
            memcpy(bits, &number, sizeof *bits);
            status = OK;
        }
    } else if (kind == EVAL_STRING && header->cpp && macro) {
        const char *string = api->EvalResult_getAsStr(eval);
        Evaluation extent = api->Cursor_Evaluate(size);
        size_t count = string ? strlen(string) : 0;
        status = CONSTANT_STRING;
        if (string && extent && api->EvalResult_getKind(extent) == EVAL_INT &&
            api->EvalResult_getAsUnsigned(extent) == count + 1) {
            header->constant_string = malloc(count + 1);
            if (header->constant_string) {
                memcpy(header->constant_string, string, count + 1);
                *code = ABI_TEXT;
                *bits = (uint64_t)count;
                status = OK;
            } else status = ALLOCATION;
        }
        if (extent) api->EvalResult_dispose(extent);
    }
    api->EvalResult_dispose(eval);
    return status;
}

typedef struct {
    const Api *api;
    void *file;
    Cursor function;
} SpecializationLookup;

static Unit parse_cpp_source(Header *header, UnsavedFile *file, Unit *reusable, int preamble_kind) {
    enum { PRECOMPILED_PREAMBLE = 4, CREATE_PREAMBLE_ON_FIRST_PARSE = 256 };
    const Api *api = &header->api;
    if (!reusable)
        return parse_cached_probe_tu(header, file->filename, file->contents, (size_t)file->length, 0);
    if (!*reusable && header->cache_epoch && preamble_kind)
        *reusable = take_preamble_unit(header->cache_epoch, preamble_kind);
    if (*reusable) {
        if (!api->reparseTranslationUnit(*reusable, 1, file, 0)) return *reusable;
        api->disposeTranslationUnit(*reusable);
        *reusable = NULL;
    }
    Unit unit = NULL;
    const unsigned flags = PRECOMPILED_PREAMBLE | CREATE_PREAMBLE_ON_FIRST_PARSE;
    if (api->parseTranslationUnit2(header->index, file->filename, header->args, header->argc, file, 1, flags, &unit)) return NULL;
    *reusable = unit;
    return unit;
}

static Unit parse_cpp_probe(Header *header, const char *body, Unit *reusable) {
    static const char suffix[] = ".zeo-cpp-probe.cpp";
    size_t length = strlen(header->path);
    if (strpbrk(header->path, "\"\r\n")) return NULL;
    char *path = malloc(length + sizeof suffix);
    size_t capacity = length + strlen(body) + 16;
    char *source = malloc(capacity);
    Unit unit = NULL;
    if (path && source) {
        memcpy(path, header->path, length);
        memcpy(path + length, suffix, sizeof suffix);
        int used = snprintf(source, capacity, "#include \"%s\"\n%s", header->path, body);
        UnsavedFile file = {path, source, (unsigned long)used};
        unit = parse_cpp_source(header, &file, reusable, reusable ? PREAMBLE_VALIDATION : 0);
    }
    free(path);
    free(source);
    return unit;
}

static int method_is_deleted(const Api *api, Unit unit, Cursor cursor) {
    if (api->CXXMethod_isDeleted) return api->CXXMethod_isDeleted(cursor) != 0;
    if (!unit) return 0;
    Token *tokens = NULL;
    unsigned count = 0;
    api->tokenize(unit, api->getCursorExtent(cursor), &tokens, &count);
    int deleted = 0;
    if (tokens && count >= 2) {
        int prev_eq = 0;
        for (unsigned i = 0; i < count; ++i) {
            String spelling = api->getTokenSpelling(unit, tokens[i]);
            const char *text = api->getCString(spelling);
            if (prev_eq && text && !strcmp(text, "delete")) {
                api->disposeString(spelling);
                deleted = 1;
                break;
            }
            prev_eq = text && !strcmp(text, "=");
            api->disposeString(spelling);
        }
    }
    if (tokens) api->disposeTokens(unit, tokens, count);
    return deleted;
}

typedef struct { const Api *api; Unit unit; int valid; } DestructorProbe;

static unsigned find_cpp_destructor(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    DestructorProbe *probe = opaque;
    const Api *api = probe->api;
    if (cursor.kind != DECL_DESTRUCTOR) return NEXT;
    if (api->getCXXAccessSpecifier(cursor) != ACCESS_PUBLIC || method_is_deleted(api, probe->unit, cursor)) {
        probe->valid = -1;
    } else {
        int exception = api->getExceptionSpecificationType(api->getCursorType(cursor));
        if (exception == EXCEPTION_NOEXCEPT || exception == EXCEPTION_NOTHROW || exception == EXCEPTION_EMPTY) probe->valid = 1;
    }
    return BREAK;
}

static unsigned find_cpp_destructor_in_type(Cursor cursor, void *opaque) {
    DestructorProbe *probe = opaque;
    return find_cpp_destructor(cursor, probe->api->getNullCursor(), opaque);
}

uint32_t zdev_foreign_cpp_validate_owner(uint8_t *opaque, uintptr_t id, uint8_t *name, uintptr_t length, uint32_t default_constructor) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    if (!default_constructor && id && id <= header->class_count) {
        Cursor cursor = header->classes[id - 1].declaration;
        Unit unit = header->classes[id - 1].specialization ? header->classes[id - 1].specialization : header->unit;
        DestructorProbe probe = {api, unit, 0};
        api->visitChildren(cursor, find_cpp_destructor, &probe);
        if (!probe.valid && api->visitCXXMethods)
            api->visitCXXMethods(api->getCursorType(cursor), find_cpp_destructor_in_type, &probe);
        if (probe.valid == 1) return OK;
        if (probe.valid == -1) {
            snprintf(header->record_error, sizeof header->record_error, "C++ class member '%.*s::~' must be public and available", (int)length, name);
            return RECORD_SELECTION_REQUIRED;
        }
    }
    const char *qualifier = length >= 2 && name[0] == ':' && name[1] == ':' ? "" : "::";
    const size_t capacity = length + 192;
    char *owner_key = malloc(length + 4);
    if (owner_key) {
        snprintf(owner_key, length + 4, "%c:%.*s", default_constructor ? 'C' : 'D', (int)length, name);
        int cached = 0;
        if (lookup_result_cache(header->cache_epoch, RESULT_OWNER, owner_key, strlen(owner_key), &cached) && cached) {
            free(owner_key);
            return OK;
        }
    }
    char *body = malloc(capacity);
    if (!body) { free(owner_key); return ALLOCATION; }
    if (default_constructor)
        snprintf(body, capacity, "void zdev_probe_owner() { (void)new %s%.*s(); }\n", qualifier, (int)length, name);
    else
        snprintf(body, capacity, "#include <type_traits>\nstatic_assert(::std::is_nothrow_destructible_v<%s%.*s>);\n",
                 qualifier, (int)length, name);
    Unit unit = parse_cpp_probe(header, body, &header->validation);
    free(body);
    int ok = unit && !has_errors(api, unit);
    if (ok) {
        if (owner_key) store_result_cache(header->cache_epoch, RESULT_OWNER, owner_key, strlen(owner_key), 1);
        free(owner_key);
        return OK;
    }
    free(owner_key);
    snprintf(header->record_error, sizeof header->record_error,
             "C++ class member '%.*s::%s' must be public and available%s", (int)length, name,
             default_constructor ? "new" : "~", default_constructor ? "" : " and non-throwing");
    return RECORD_SELECTION_REQUIRED;
}

typedef struct { const Api *api; Type type; } SignatureProbe;

static unsigned find_probe_signature(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    SignatureProbe *probe = opaque;
    const Api *api = probe->api;
    if (cursor.kind != DECL_TYPE_ALIAS || !cursor_name_is(api, cursor, "zdev_probe_signature")) return NEXT;
    probe->type = api->getCanonicalType(api->getTypedefDeclUnderlyingType(cursor));
    return BREAK;
}

static void cpp_probe_diagnostic(Header *header, Unit unit) {
    const Api *api = &header->api;
    for (unsigned i = 0; i < api->getNumDiagnostics(unit); ++i) {
        Diagnostic diagnostic = api->getDiagnostic(unit, i);
        if (api->getDiagnosticSeverity(diagnostic) >= ERROR_DIAGNOSTIC) {
            String spelling = api->getDiagnosticSpelling(diagnostic);
            const char *message = api->getCString(spelling);
            if (message) snprintf(header->record_error, sizeof header->record_error, "%s", message);
            api->disposeString(spelling);
        }
        api->disposeDiagnostic(diagnostic);
        if (header->record_error[0]) break;
    }
}

static Cursor parse_cpp_record_type(Header *header, const uint8_t *name, size_t length, Unit *specialization) {
    const Api *api = &header->api;
    size_t capacity = length + 92;
    char *body = malloc(capacity);
    if (!body) return api->getNullCursor();
    snprintf(body, capacity, "using zdev_probe_signature = ::%.*s;\nstatic_assert(sizeof(zdev_probe_signature) > 0);\n",
             (int)length, name);
    Unit unit = parse_cpp_probe(header, body, NULL);
    free(body);
    if (!unit) return api->getNullCursor();
    if (!has_errors(api, unit)) {
        SignatureProbe probe = {0};
        probe.api = api;
        api->visitChildren(api->getTranslationUnitCursor(unit), find_probe_signature, &probe);
        if (probe.type.kind == CLANG_RECORD) {
            Cursor record = record_cursor(api, probe.type);
            if (!cursor_missing(api, record)) {
                *specialization = unit;
                return record;
            }
        }
    } else {
        cpp_probe_diagnostic(header, unit);
    }
    release_unit(api, unit);
    return api->getNullCursor();
}

static void cpp_signature_probe(Header *header, Lookup *lookup) {
    const Api *api = &header->api;
    size_t capacity = lookup->signature_len + 40;
    char *body = malloc(capacity);
    if (!body) return;
    snprintf(body, capacity, "using zdev_probe_signature = void%.*s;\n",
             (int)lookup->signature_len, lookup->signature);
    Unit unit = parse_cpp_probe(header, body, &header->validation);
    free(body);
    if (!unit || has_errors(api, unit)) return;
    SignatureProbe probe = {0};
    probe.api = api;
    api->visitChildren(api->getTranslationUnitCursor(unit), find_probe_signature, &probe);
    lookup->signature_type = probe.type;
}

static unsigned find_instance_method(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    const Api *api = opaque;
    return (cursor.kind == DECL_METHOD || cursor.kind == DECL_CONVERSION) && !api->CXXMethod_isStatic(cursor) ? BREAK : NEXT;
}

static size_t qualified_name(const Api *api, Cursor cursor, uint8_t *out, size_t capacity);

static unsigned find_cpp_primary_template(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    RecordLookup *lookup = opaque;
    const Api *api = &lookup->header->api;
    if (cursor.kind == DECL_NAMESPACE || cursor.kind == DECL_LINKAGE) return CHILDREN;
    if ((cursor.kind == DECL_CLASS_TEMPLATE || cursor.kind == DECL_FUNCTION_TEMPLATE)
        && qualified_equal(api, cursor, lookup->name, lookup->length)) {
        lookup->found = cursor;
        lookup->status = OK;
        if (cursor.kind == DECL_CLASS_TEMPLATE) return BREAK;
    }
    return NEXT;
}

uint32_t zdev_foreign_cpp_class(uint8_t *opaque, uint8_t *name, uintptr_t length, uint32_t owned, uint32_t infer_name, uintptr_t *id) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    if (length >= 2 && name[0] == ':' && name[1] == ':') {
        name += 2;
        length -= 2;
    }
    header->record_error[0] = 0;
    RecordLookup lookup = { .header = header, .name = name, .length = length, .status = MISSING, .class_import = 1, .infer_name = infer_name != 0 };
    api->visitChildren(api->getTranslationUnitCursor(header->unit), find_record_declaration, &lookup);
    Unit specialization = NULL;
    const uint8_t *template_open = memchr(name, '<', length);
    if (lookup.status == MISSING && (lookup.incomplete || template_open)) {
        RecordLookup primary = { .header = header, .name = name, .status = MISSING };
        if (template_open) {
            primary.length = (size_t)(template_open - name);
            api->visitChildren(api->getTranslationUnitCursor(header->unit), find_cpp_primary_template, &primary);
            if (!lookup.infer_name && primary.status == OK && primary.found.kind == DECL_FUNCTION_TEMPLATE) return MISSING;
        }
        lookup.found = parse_cpp_record_type(header, name, length, &specialization);
        if (!cursor_missing(api, lookup.found)) lookup.status = OK;
        else if (primary.status == OK && primary.found.kind == DECL_CLASS_TEMPLATE) {
            if (!header->record_error[0] || strstr(header->record_error, "expected expression"))
                snprintf(header->record_error, sizeof header->record_error, "invalid concrete C++ template selection");
            return RECORD_SELECTION_REQUIRED;
        }
    }
    if (lookup.status == OK && infer_name == 2 && !api->visitChildren(lookup.found, find_instance_method, (void *)api))
        lookup.status = MISSING;
    if (lookup.status != OK) {
        if (specialization) release_unit(api, specialization);
        return lookup.status;
    }
    uint8_t qualified[32768];
    if (lookup.infer_name) {
        length = qualified_name(api, lookup.found, qualified, sizeof qualified);
        if (length == SIZE_MAX) {
            if (specialization) release_unit(api, specialization);
            return TYPE;
        }
        name = qualified;
    }
    char *saved = malloc(length + 1);
    if (!saved) {
        if (specialization) release_unit(api, specialization);
        return ALLOCATION;
    }
    memcpy(saved, name, length);
    saved[length] = 0;
    CppClass *classes = realloc(header->classes, (header->class_count + 1) * sizeof(*classes));
    if (!classes) {
        if (specialization) release_unit(api, specialization);
        free(saved);
        return ALLOCATION;
    }
    header->classes = classes;
    header->classes[header->class_count++] = (CppClass){
        .declaration = lookup.found, .specialization = specialization, .name = saved, .owned = owned != 0,
    };
    header->declaration = lookup.found;
    *id = header->class_count;
    return OK;
}

typedef struct {
    Lookup selection;
    int constructor;
    int require_const;
    int declares_constructors;
    Cursor field;
    int static_constant;
    int rvalue;
} MemberLookup;

static unsigned find_cpp_member(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    MemberLookup *member = opaque;
    Lookup *lookup = &member->selection;
    const Api *api = &lookup->header->api;
    int constructor = cursor.kind == DECL_CONSTRUCTOR;
    if (constructor) member->declares_constructors = 1;
    if (constructor != member->constructor) return NEXT;
    if (!constructor) {
        if (!cursor_name_eq(api, cursor, (const char *)lookup->name, lookup->name_len)) return NEXT;
        if (cursor.kind == DECL_FIELD) {
            member->field = cursor;
            return NEXT;
        }
        if (cursor.kind == DECL_VARIABLE && !lookup->signature_len) member->static_constant = 1;
        if (cursor.kind != DECL_METHOD && cursor.kind != DECL_CONVERSION) return NEXT;
    } else if (!lookup->signature_len &&
               (api->CXXConstructor_isCopyConstructor(cursor) || api->CXXConstructor_isMoveConstructor(cursor))) {
        return NEXT;
    }
    Type type = api->getCursorType(cursor);
    int is_const = api->CXXMethod_isConst(cursor) != 0;
    if (api->Type_getCXXRefQualifier(type) == 2) {
        member->rvalue = 1;
        return NEXT;
    }
    if (member->require_const && !is_const) return NEXT;
    int arity = signature_arity(api, type, lookup);
    int count = api->getNumArgTypes(type);
    if (arity < 0 || !supports_cpp_arity(api, cursor, arity, count)) return NEXT;
    int rank = lookup->signature_len ? 4 * !is_const + 2 * !api->isFunctionTypeVariadic(type) + (arity == count) : 0;
    if (member->constructor && !lookup->signature_len && supports_cpp_arity(api, cursor, 0, count)) {
        rank = 1;
        arity = 0;
    }
    if (rank < lookup->rank) return NEXT;
    if (rank == lookup->rank && lookup->status != MISSING) {
        if (!api->equalCursors(cursor, lookup->cursor)) lookup->status = AMBIGUOUS;
        return NEXT;
    }
    lookup->status = OK;
    lookup->rank = rank;
    lookup->arity = arity;
    lookup->cursor = cursor;
    return NEXT;
}

static unsigned find_cpp_member_in_type(Cursor cursor, void *opaque) {
    MemberLookup *member = opaque;
    find_cpp_member(cursor, member->selection.header->api.getNullCursor(), opaque);
    return 1;
}

static void visit_cpp_members(const Api *api, Cursor record, MemberLookup *member) {
    api->visitChildren(record, find_cpp_member, member);
    if (member->selection.status == MISSING && api->visitCXXMethods)
        api->visitCXXMethods(api->getCursorType(record), find_cpp_member_in_type, member);
    if (member->selection.status == MISSING && !member->constructor && cursor_missing(api, member->field))
        api->Type_visitFields(api->getCursorType(record), find_cpp_member_in_type, member);
}

static void probe_cpp_specialization_member(Header *header, const CppClass *owner, MemberLookup *member, int count);

uint32_t zdev_foreign_cpp_has_member(uint8_t *opaque, uintptr_t id, uint8_t *name, uintptr_t length) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    if (!id || id > header->class_count) return 0;
    MemberLookup member = {0};
    member.selection.header = header;
    member.selection.name = name;
    member.selection.name_len = length;
    member.selection.status = MISSING;
    member.field = api->getNullCursor();
    visit_cpp_members(api, header->classes[id - 1].declaration, &member);
    if (member.selection.status == MISSING && header->classes[id - 1].specialization && !api->visitCXXMethods)
        probe_cpp_specialization_member(header, &header->classes[id - 1], &member, -1);
    return member.selection.status == OK && api->getCXXAccessSpecifier(member.selection.cursor) == ACCESS_PUBLIC;
}

typedef struct { const Api *api; Cursor cursor; const uint8_t *name; size_t length; const char *probe_name; int allow_plain_method; } MemberProbe;

static unsigned find_probe_member_reference(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    MemberProbe *probe = opaque;
    const Api *api = probe->api;
    Cursor target = api->getCursorReferenced(cursor);
    if (target.kind == DECL_METHOD && cursor_name_eq(api, target, (const char *)probe->name, probe->length)
        && (probe->allow_plain_method || !cursor_missing(api, api->getSpecializedCursorTemplate(target)))) {
        probe->cursor = target;
        return BREAK;
    }
    return CHILDREN;
}

static unsigned find_probe_member_body(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    MemberProbe *probe = opaque;
    if (cursor.kind != DECL_FUNCTION || !cursor_name_is(probe->api, cursor, probe->probe_name)) return NEXT;
    probe->api->visitChildren(cursor, find_probe_member_reference, probe);
    return BREAK;
}

static Unit probe_cpp_template_pointer(Header *header, const CppClass *owner, const MemberLookup *member, int count, size_t capacity) {
    const Api *api = &header->api;
    const Lookup *lookup = &member->selection;
    capacity += 512;
    char *body = malloc(capacity);
    if (!body) return NULL;
    size_t used = snprintf(body, capacity, "template<class... P> struct zdev_probe_overload {\n"
        "template<class R, class C> static void exact(R(C::*)(P...) const);\n"
        "template<class R, class C> static void exact(R(C::*)(P...) const &);\n%s};\n"
        "void zdev_probe_member() { zdev_probe_overload<",
        member->require_const ? "" : "template<class R> static void exact(R(*)(P...));\n"
        "template<class R, class C> static void exact(R(C::*)(P...));\n"
        "template<class R, class C> static void exact(R(C::*)(P...) &);\n");
    for (int i = 0; i < count; ++i) {
        String spelling = api->getTypeSpelling(api->getArgType(lookup->signature_type, (unsigned)i));
        const char *type = api->getCString(spelling);
        used += snprintf(body + used, capacity - used, "%s%s", i ? ", " : "", type ? type : "void");
        api->disposeString(spelling);
    }
    snprintf(body + used, capacity - used, ">::exact(&::%s::%.*s); }\n", owner->name, (int)lookup->name_len, lookup->name);
    Unit unit = parse_cpp_probe(header, body, NULL);
    free(body);
    if (unit && has_errors(api, unit)) {
        release_unit(api, unit);
        return NULL;
    }
    return unit;
}

typedef struct { const Api *api; const uint8_t *name; size_t length; Type result; } TemplateResult;

static unsigned find_template_result(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    TemplateResult *lookup = opaque;
    const Api *api = lookup->api;
    if (cursor.kind != DECL_FUNCTION_TEMPLATE || !cursor_name_eq(api, cursor, (const char *)lookup->name, lookup->length)) return NEXT;
    Type result = api->getResultType(api->getCursorType(cursor));
    if (!result.kind) return NEXT;
    lookup->result = result;
    return BREAK;
}

static Unit probe_cpp_explicit_member_pointer(Header *header, const CppClass *owner, const MemberLookup *member, int count, size_t capacity) {
    const Api *api = &header->api;
    const Lookup *lookup = &member->selection;
    const uint8_t *open = memchr(lookup->name, '<', lookup->name_len);
    if (!open) return NULL;
    TemplateResult result = { .api = api, .name = lookup->name, .length = (size_t)(open - lookup->name) };
    Cursor primary = api->getSpecializedCursorTemplate(owner->declaration);
    if (cursor_missing(api, primary)) primary = owner->declaration;
    Cursor definition = api->getCursorDefinition(primary);
    if (!cursor_missing(api, definition)) primary = definition;
    api->visitChildren(primary, find_template_result, &result);
    if (!result.result.kind) return NULL;
    Type canonical = api->getCanonicalType(result.result);
    if (canonical.kind == CLANG_UNEXPOSED) return NULL;
    String result_spelling = api->getTypeSpelling(canonical);
    const char *return_type = api->getCString(result_spelling);
    Unit unit = NULL;
    if (return_type) {
        size_t body_capacity = capacity + strlen(return_type) + strlen(owner->name) + 128;
        char *body = malloc(body_capacity);
        if (body) {
            const char *qualifiers[] = {NULL, "", " &", " const", " const &"};
            size_t first = member->require_const ? 3 : 0;
            for (size_t variant = first; variant < sizeof qualifiers / sizeof *qualifiers; ++variant) {
                const char *qualifier = qualifiers[variant];
                size_t used = qualifier
                    ? snprintf(body, body_capacity, "void zdev_probe_member() { (void)static_cast<%s (::%s::*)(", return_type, owner->name)
                    : snprintf(body, body_capacity, "void zdev_probe_member() { (void)static_cast<%s (*)(", return_type);
                for (int i = 0; i < count; ++i) {
                    String spelling = api->getTypeSpelling(api->getArgType(lookup->signature_type, (unsigned)i));
                    const char *type = api->getCString(spelling);
                    used += snprintf(body + used, body_capacity - used, "%s%s", i ? ", " : "", type ? type : "void");
                    api->disposeString(spelling);
                }
                snprintf(body + used, body_capacity - used, ")%s>(&::%s::%.*s); }\n", qualifier ? qualifier : "",
                         owner->name, (int)lookup->name_len, lookup->name);
                unit = parse_cpp_probe(header, body, NULL);
                if (unit && !has_errors(api, unit)) break;
                if (unit) release_unit(api, unit);
                unit = NULL;
            }
            free(body);
        }
    }
    api->disposeString(result_spelling);
    return unit;
}

static int read_cpp_member_probe_ex(const Header *header, MemberLookup *member, Unit unit, const char *probe_name, int exact_arity, int allow_plain_method) {
    const Api *api = &header->api;
    Lookup *lookup = &member->selection;
    const uint8_t *open = memchr(lookup->name, '<', lookup->name_len);
    MemberProbe probe = {api, api->getNullCursor(), lookup->name, open ? (size_t)(open - lookup->name) : lookup->name_len, probe_name, allow_plain_method};
    api->visitChildren(api->getTranslationUnitCursor(unit), find_probe_member_body, &probe);
    if (cursor_missing(api, probe.cursor)) return 0;
    Type function = api->getCursorType(probe.cursor);
    int arity = signature_arity(api, function, lookup);
    int count = api->getNumArgTypes(function);
    if (arity < 0 || (exact_arity && arity != count) || (member->require_const && !api->CXXMethod_isConst(probe.cursor))
        || api->Type_getCXXRefQualifier(function) == 2 || !supports_cpp_arity(api, probe.cursor, arity, count)) return 0;
    lookup->status = OK;
    lookup->cursor = probe.cursor;
    lookup->arity = arity;
    return 1;
}

static int read_cpp_member_probe(const Header *header, MemberLookup *member, Unit unit, const char *probe_name, int exact_arity) {
    return read_cpp_member_probe_ex(header, member, unit, probe_name, exact_arity, 0);
}

static int select_cpp_member_probe_ex(Header *header, MemberLookup *member, Unit unit, int exact_arity, int allow_plain_method) {
    const Api *api = &header->api;
    if (has_errors(api, unit) || !read_cpp_member_probe_ex(header, member, unit, "zdev_probe_member", exact_arity, allow_plain_method)) return 0;
    if (header->probe) release_unit(api, header->probe);
    header->probe = unit;
    return 1;
}

static int select_cpp_member_probe(Header *header, MemberLookup *member, Unit unit, int exact_arity) {
    return select_cpp_member_probe_ex(header, member, unit, exact_arity, 0);
}

void zdev_foreign_cpp_prepare_template_methods(uint8_t *opaque, uintptr_t id, uint8_t *requests, uintptr_t length) {
    Header *header = (Header *)opaque;
    if (!id || id > header->class_count || !length || length > 32768 || requests[length - 1] != '\n') return;
    CppClass *owner = &header->classes[id - 1];
    if (owner->method_probe) return;
    size_t count = 0;
    for (size_t i = 0; i < length; ++i) if (requests[i] == '\n') ++count;
    if (count < 2) return;
    size_t line_limit = (SIZE_MAX - length - 1) / count;
    size_t owner_length = strlen(owner->name);
    if (line_limit < 140 || owner_length > line_limit - 140) return;
    size_t capacity = length + count * (owner_length + 140) + 1;
    char *body = malloc(capacity);
    if (!body) return;
    size_t used = 0, start = 0;
    for (size_t i = 0; i < count; ++i) {
        size_t end = (size_t)((uint8_t *)memchr(requests + start, '\n', length - start) - requests);
        if (end <= start + 1 || (requests[start] != '+' && requests[start] != '-')) {
            free(body);
            return;
        }
        used += (size_t)snprintf(body + used, capacity - used,
            "void zdev_probe_method_%zu(%s::%s* zdev_self) { (void)(zdev_self->%.*s()); }\n",
            i, requests[start] == '+' ? "const " : "", owner->name, (int)(end - start - 1), requests + start + 1);
        start = end + 1;
    }
    Unit unit = parse_cpp_probe(header, body, NULL);
    free(body);
    if (!unit) return;
    if (!has_errors(&header->api, unit)) {
        owner->method_requests = malloc(length + 1);
        if (owner->method_requests) {
            memcpy(owner->method_requests, requests, length);
            owner->method_requests[length] = 0;
            owner->method_probe = unit;
            return;
        }
    }
    release_unit(&header->api, unit);
}

static int find_prepared_cpp_method(const Header *header, const CppClass *owner, MemberLookup *member) {
    if (!owner->method_probe) return 0;
    const char *request = owner->method_requests;
    const Lookup *lookup = &member->selection;
    char qualifier = member->require_const ? '+' : '-';
    for (size_t i = 0; *request; ++i) {
        const char *end = strchr(request, '\n');
        if (*request == qualifier && (size_t)(end - request) == lookup->name_len + 1
            && !memcmp(request + 1, lookup->name, lookup->name_len)) {
            char probe_name[64];
            snprintf(probe_name, sizeof probe_name, "zdev_probe_method_%zu", i);
            return read_cpp_member_probe(header, member, owner->method_probe, probe_name, 1);
        }
        request = end + 1;
    }
    return 0;
}

typedef struct { const Api *api; const uint8_t *name; size_t length; int arity; int found; int possible; } TemplateArity;

static unsigned find_template_arity(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    TemplateArity *lookup = opaque;
    const Api *api = lookup->api;
    if (cursor.kind != DECL_FUNCTION_TEMPLATE && cursor.kind != DECL_USING_DECL) return NEXT;
    if (!cursor_name_eq(api, cursor, (const char *)lookup->name, lookup->length)) return NEXT;
    lookup->found = 1;
    Type type = api->getCursorType(cursor);
    int count = api->getNumArgTypes(type);
    if (cursor.kind == DECL_USING_DECL || count < 0 || count == lookup->arity) {
        lookup->possible = 1;
        return BREAK;
    }
    String spelling = api->getTypeSpelling(type);
    const char *text = api->getCString(spelling);
    lookup->possible = !text || strstr(text, "...") != NULL;
    api->disposeString(spelling);
    return lookup->possible ? BREAK : NEXT;
}

static int cpp_template_may_match_arity(const Header *header, const CppClass *owner, const Lookup *selection, int arity) {
    const Api *api = &header->api;
    const uint8_t *open = memchr(selection->name, '<', selection->name_len);
    if (!open) return 1;
    TemplateArity lookup = {api, selection->name, (size_t)(open - selection->name), arity, 0, 0};
    api->visitChildren(owner->declaration, find_template_arity, &lookup);
    if (lookup.found) return lookup.possible;
    Cursor primary = api->getSpecializedCursorTemplate(owner->declaration);
    if (cursor_missing(api, primary)) return 1;
    Cursor definition = api->getCursorDefinition(primary);
    if (!cursor_missing(api, definition)) primary = definition;
    void *owner_file = NULL, *primary_file = NULL;
    unsigned owner_offset = 0, primary_offset = 0;
    api->getSpellingLocation(api->getCursorLocation(owner->declaration), &owner_file, NULL, NULL, &owner_offset);
    api->getSpellingLocation(api->getCursorLocation(primary), &primary_file, NULL, NULL, &primary_offset);
    if (!owner_file || owner_file != primary_file || owner_offset != primary_offset) return 1;
    api->visitChildren(primary, find_template_arity, &lookup);
    return !lookup.found || lookup.possible;
}

static void probe_cpp_member_template(Header *header, const CppClass *owner, MemberLookup *member, int count) {
    const Api *api = &header->api;
    Lookup *lookup = &member->selection;
    if (count < 0) return;
    size_t capacity = strlen(owner->name) + lookup->name_len + 164;
    for (int i = 0; i < count; ++i) {
        String spelling = api->getTypeSpelling(api->getArgType(lookup->signature_type, (unsigned)i));
        const char *type = api->getCString(spelling);
        if (type) capacity += strlen(type) + 22;
        api->disposeString(spelling);
    }
    char *body = malloc(capacity);
    if (!body) return;
    size_t used = snprintf(body, capacity, "template<class T> T zdev_probe_arg();\nvoid zdev_probe_member(%s::%s* zdev_self) { (void)(zdev_self->%.*s(",
                           member->require_const ? "const " : "", owner->name, (int)lookup->name_len, lookup->name);
    for (int i = 0; i < count; ++i) {
        String spelling = api->getTypeSpelling(api->getArgType(lookup->signature_type, (unsigned)i));
        const char *type = api->getCString(spelling);
        used += snprintf(body + used, capacity - used, "%szdev_probe_arg<%s>()", i ? ", " : "", type ? type : "void");
        api->disposeString(spelling);
    }
    snprintf(body + used, capacity - used, ")); }\n");
    Unit call = count == 0 ? parse_cpp_probe(header, body, NULL) : NULL;
    if (call && select_cpp_member_probe(header, member, call, 1)) {
        free(body);
        return;
    }
    if (cpp_template_may_match_arity(header, owner, lookup, count)) {
        Unit pointer = probe_cpp_template_pointer(header, owner, member, count, capacity);
        if (pointer && !select_cpp_member_probe(header, member, pointer, 0)) {
            release_unit(api, pointer);
            pointer = NULL;
        }
        if (!pointer) {
            pointer = probe_cpp_explicit_member_pointer(header, owner, member, count, capacity);
            if (pointer && !select_cpp_member_probe(header, member, pointer, 0)) release_unit(api, pointer);
        }
    }
    if (lookup->status != OK && count != 0) call = parse_cpp_probe(header, body, NULL);
    if (call && (lookup->status == OK || !select_cpp_member_probe(header, member, call, 0))) release_unit(api, call);
    free(body);
}

static size_t cpp_probe_arguments(const Api *api, Type function, int count, char *body, size_t capacity) {
    size_t used = 0;
    for (int i = 0; i < count; ++i) {
        String spelling = api->getTypeSpelling(api->getCanonicalType(parameter_type(api, function, (unsigned)i)));
        const char *type = api->getCString(spelling);
        if (body)
            used += snprintf(body + used, capacity - used, "%szdev_probe_arg<%s>()", i ? ", " : "", type ? type : "void");
        else
            used += (type ? strlen(type) : 4) + 22;
        api->disposeString(spelling);
    }
    return used;
}

static int validate_cpp_constructor(Header *header, const CppClass *owner, Type function, int arity) {
    const Api *api = &header->api;
    size_t capacity = strlen(owner->name) + 112 + cpp_probe_arguments(api, function, arity, NULL, 0);
    char *body = malloc(capacity);
    if (!body) return 0;
    size_t used = snprintf(body, capacity, "template<class T> T zdev_probe_arg();\nvoid zdev_probe_new() { (void)new ::%s(", owner->name);
    used += cpp_probe_arguments(api, function, arity, body + used, capacity - used);
    snprintf(body + used, capacity - used, "); }\n");
    Unit unit = parse_cpp_probe(header, body, &header->validation);
    free(body);
    if (!unit) return 0;
    int ok = !has_errors(api, unit);
    if (!ok) {
        for (unsigned i = 0; i < api->getNumDiagnostics(unit); ++i) {
            Diagnostic diagnostic = api->getDiagnostic(unit, i);
            if (api->getDiagnosticSeverity(diagnostic) >= ERROR_DIAGNOSTIC) {
                String spelling = api->getDiagnosticSpelling(diagnostic);
                const char *message = api->getCString(spelling);
                if (message) snprintf(header->record_error, sizeof header->record_error, "C++ member '%s::new': %s", owner->name, message);
                api->disposeString(spelling);
            }
            api->disposeDiagnostic(diagnostic);
            if (header->record_error[0]) break;
        }
    }
    return ok;
}

typedef struct { const Api *api; Cursor selected; int arity; int other; } ConstructorAlternatives;

static unsigned find_other_constructor(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    ConstructorAlternatives *lookup = opaque;
    const Api *api = lookup->api;
    if (cursor.kind == DECL_CONSTRUCTOR && !api->equalCursors(lookup->selected, cursor)
        && !api->CXXConstructor_isCopyConstructor(cursor) && !api->CXXConstructor_isMoveConstructor(cursor)) {
        int count = api->getNumArgTypes(api->getCursorType(cursor));
        if (count >= lookup->arity && supports_cpp_arity(api, cursor, lookup->arity, count)) {
            lookup->other = 1;
            return BREAK;
        }
    }
    return NEXT;
}

static unsigned find_other_instantiated_constructor(Cursor cursor, void *opaque) {
    ConstructorAlternatives *lookup = opaque;
    return find_other_constructor(cursor, lookup->api->getNullCursor(), opaque);
}

static int cpp_constructor_needs_probe(const Api *api, Cursor record, Cursor selected, int arity, int count) {
    if (arity != count) return 1;
    ConstructorAlternatives lookup = {api, selected, arity, 0};
    api->visitChildren(record, find_other_constructor, &lookup);
    if (!lookup.other && api->visitCXXMethods)
        api->visitCXXMethods(api->getCursorType(record), find_other_instantiated_constructor, &lookup);
    return lookup.other;
}

static unsigned find_probe_constructor(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    MemberProbe *probe = opaque;
    Cursor target = probe->api->getCursorReferenced(cursor);
    if (target.kind == DECL_CONSTRUCTOR) {
        probe->cursor = target;
        return BREAK;
    }
    return CHILDREN;
}

static unsigned find_probe_constructor_body(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    MemberProbe *probe = opaque;
    if (cursor.kind != DECL_FUNCTION || !cursor_name_is(probe->api, cursor, "zdev_probe_new")) return NEXT;
    probe->api->visitChildren(cursor, find_probe_constructor, probe);
    return BREAK;
}

static void probe_cpp_constructor(Header *header, const CppClass *owner, Lookup *lookup) {
    const Api *api = &header->api;
    int count = api->getNumArgTypes(lookup->signature_type);
    if (count < 0) return;
    size_t capacity = strlen(owner->name) + 112 + cpp_probe_arguments(api, lookup->signature_type, count, NULL, 0);
    char *body = malloc(capacity);
    if (!body) return;
    size_t used = snprintf(body, capacity, "template<class T> T zdev_probe_arg();\nvoid zdev_probe_new() { (void)new ::%s(", owner->name);
    used += cpp_probe_arguments(api, lookup->signature_type, count, body + used, capacity - used);
    snprintf(body + used, capacity - used, "); }\n");
    Unit unit = parse_cpp_probe(header, body, NULL);
    free(body);
    if (!unit) return;
    MemberProbe probe = { .api = api, .cursor = api->getNullCursor() };
    if (!has_errors(api, unit)) api->visitChildren(api->getTranslationUnitCursor(unit), find_probe_constructor_body, &probe);
    if (!cursor_missing(api, probe.cursor)) {
        Type function = api->getCursorType(probe.cursor);
        int arity = signature_arity(api, function, lookup);
        if (arity == count && supports_cpp_arity(api, probe.cursor, arity, api->getNumArgTypes(function))) {
            if (header->probe) release_unit(api, header->probe);
            header->probe = unit;
            lookup->cursor = probe.cursor;
            lookup->arity = arity;
            lookup->status = OK;
            return;
        }
    }
    release_unit(api, unit);
}

typedef struct {
    const Api *api;
    char *tparams[16];
    unsigned tparam_count;
    unsigned tparam_index;
    Cursor ctors[32];
    unsigned ctor_count;
} SpecCtorInfo;

static unsigned collect_spec_template_info(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    SpecCtorInfo *info = opaque;
    const Api *api = info->api;
    if (cursor.kind == DECL_TEMPLATE_TYPE_PARAM || cursor.kind == DECL_TEMPLATE_NON_TYPE_PARAM) {
        if (cursor.kind == DECL_TEMPLATE_TYPE_PARAM && info->tparam_count < 16) {
            String spelling = api->getCursorSpelling(cursor);
            const char *name = api->getCString(spelling);
            if (name && *name) {
                char *copy = malloc(strlen(name) + 1);
                if (copy) {
                    strcpy(copy, name);
                    info->tparams[info->tparam_count++] = copy;
                }
            }
            api->disposeString(spelling);
        }
        info->tparam_index++;
        return NEXT;
    }
    if (cursor.kind == DECL_CONSTRUCTOR && !api->CXXConstructor_isCopyConstructor(cursor) && !api->CXXConstructor_isMoveConstructor(cursor)) {
        if (info->ctor_count < 32) info->ctors[info->ctor_count++] = cursor;
        return NEXT;
    }
    return NEXT;
}

typedef struct {
    const Api *api;
    char *params[32];
    unsigned param_count;
    int all_ok;
} SpecParamTypes;

static unsigned collect_spec_ctor_params(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    SpecParamTypes *out = opaque;
    const Api *api = out->api;
    if (cursor.kind != DECL_PARAMETER) return NEXT;
    if (out->param_count >= 32) {
        out->all_ok = 0;
        return BREAK;
    }
    String spelling = api->getTypeSpelling(api->getCursorType(cursor));
    const char *text = api->getCString(spelling);
    if (!text || !*text) {
        out->all_ok = 0;
        api->disposeString(spelling);
        return BREAK;
    }
    char *copy = malloc(strlen(text) + 1);
    if (!copy) {
        out->all_ok = 0;
        api->disposeString(spelling);
        return BREAK;
    }
    strcpy(copy, text);
    out->params[out->param_count++] = copy;
    api->disposeString(spelling);
    return NEXT;
}

static void free_spec_ctor_info(SpecCtorInfo *info) {
    for (unsigned i = 0; i < info->tparam_count; ++i) free(info->tparams[i]);
    info->tparam_count = 0;
}

static void free_spec_param_types(SpecParamTypes *params) {
    for (unsigned i = 0; i < params->param_count; ++i) free(params->params[i]);
    params->param_count = 0;
}

static int append_buf(char **buf, size_t *len, size_t *cap, const char *text) {
    size_t add = strlen(text);
    if (*len + add + 1 > *cap) {
        size_t next = *cap ? *cap * 2 : 512;
        while (next < *len + add + 1) next *= 2;
        char *grown = realloc(*buf, next);
        if (!grown) return 0;
        *buf = grown;
        *cap = next;
    }
    memcpy(*buf + *len, text, add);
    *len += add;
    (*buf)[*len] = '\0';
    return 1;
}

static char *build_spec_ctor_probe_body(const Api *api, const CppClass *owner, Type spec_type,
                                        const SpecCtorInfo *info, const SpecParamTypes *params,
                                        int inherit_owner, int zero_arg) {
    const char *prefix = (owner->name[0] == ':' && owner->name[1] == ':') ? "" : "::";
    char *body = NULL;
    size_t len = 0, cap = 0;
    if (!append_buf(&body, &len, &cap, "template<class _ZDevArgT> _ZDevArgT zdev_probe_arg();\nstruct zdev_probe_scope")) goto fail;
    if (inherit_owner) {
        if (!append_buf(&body, &len, &cap, " : ") || !append_buf(&body, &len, &cap, prefix) || !append_buf(&body, &len, &cap, owner->name)) goto fail;
    }
    if (!append_buf(&body, &len, &cap, " {\n")) goto fail;
    unsigned ti = 0;
    for (unsigned i = 0; i < info->tparam_count; ++i) {
        Type arg = api->Type_getTemplateArgumentAsType(spec_type, ti++);
        if (!arg.kind) continue;
        String spelling = api->getTypeSpelling(arg);
        const char *text = api->getCString(spelling);
        int ok = 1;
        if (text && *text) {
            ok = append_buf(&body, &len, &cap, "  using ")
                && append_buf(&body, &len, &cap, info->tparams[i])
                && append_buf(&body, &len, &cap, " = ")
                && append_buf(&body, &len, &cap, text)
                && append_buf(&body, &len, &cap, ";\n");
        }
        api->disposeString(spelling);
        if (!ok) goto fail;
    }
    unsigned emit_count = zero_arg ? 0 : params->param_count;
    for (unsigned i = 0; i < emit_count; ++i) {
        char alias[32];
        snprintf(alias, sizeof alias, "  using _zdev_p%u = ", i);
        if (!append_buf(&body, &len, &cap, alias)
            || !append_buf(&body, &len, &cap, params->params[i])
            || !append_buf(&body, &len, &cap, ";\n")) goto fail;
    }
    if (!append_buf(&body, &len, &cap, "};\nvoid zdev_probe_new() { (void)new ")
        || !append_buf(&body, &len, &cap, prefix)
        || !append_buf(&body, &len, &cap, owner->name)
        || !append_buf(&body, &len, &cap, "(")) goto fail;
    for (unsigned i = 0; i < emit_count; ++i) {
        char call[64];
        snprintf(call, sizeof call, "%szdev_probe_arg<zdev_probe_scope::_zdev_p%u>()", i ? ", " : "", i);
        if (!append_buf(&body, &len, &cap, call)) goto fail;
    }
    if (!append_buf(&body, &len, &cap, "); }\n")) goto fail;
    return body;
fail:
    free(body);
    return NULL;
}

static void probe_cpp_specialization_ctors(Header *header, const CppClass *owner, MemberLookup *member, int zero_arg) {
    const Api *api = &header->api;
    Lookup *lookup = &member->selection;
    Cursor primary = api->getSpecializedCursorTemplate(owner->declaration);
    if (!cursor_missing(api, primary)) {
        Cursor def = api->getCursorDefinition(primary);
        if (!cursor_missing(api, def)) primary = def;
    }
    SpecCtorInfo info = {0};
    info.api = api;
    if (!cursor_missing(api, primary))
        api->visitChildren(primary, collect_spec_template_info, &info);
    if (info.ctor_count == 0) {
        free_spec_ctor_info(&info);
        size_t capacity = strlen(owner->name) + 96;
        char *body = malloc(capacity);
        if (!body) return;
        const char *prefix = (owner->name[0] == ':' && owner->name[1] == ':') ? "" : "::";
        snprintf(body, capacity, "void zdev_probe_new() { (void)new %s%s(); }\n", prefix, owner->name);
        Unit unit = parse_cpp_probe(header, body, NULL);
        free(body);
        if (!unit) return;
        if (has_errors(api, unit)) {
            member->declares_constructors = 1;
            release_unit(api, unit);
            return;
        }
        MemberProbe probe = { .api = api, .cursor = api->getNullCursor() };
        api->visitChildren(api->getTranslationUnitCursor(unit), find_probe_constructor_body, &probe);
        if (!cursor_missing(api, probe.cursor)) {
            if (header->probe) release_unit(api, header->probe);
            header->probe = unit;
            lookup->cursor = probe.cursor;
            lookup->arity = 0;
            lookup->status = OK;
            return;
        }
        release_unit(api, unit);
        return;
    }
    member->declares_constructors = 1;
    Type spec_type = api->getCanonicalType(api->getCursorType(owner->declaration));
    Unit best_unit = NULL;
    Cursor best_cursor = api->getNullCursor();
    int best_arity = 0;
    unsigned matches = 0;
    for (unsigned ci = 0; ci < info.ctor_count; ++ci) {
        Cursor ctor = info.ctors[ci];
        Type fn_type = api->getCursorType(ctor);
        int count = api->getNumArgTypes(fn_type);
        if (count < 0) continue;
        if (zero_arg && !supports_cpp_arity(api, ctor, 0, count)) continue;
        SpecParamTypes params = { .api = api, .param_count = 0, .all_ok = 1 };
        if (!zero_arg) api->visitChildren(ctor, collect_spec_ctor_params, &params);
        if (!params.all_ok || (!zero_arg && params.param_count != (unsigned)count)) {
            free_spec_param_types(&params);
            continue;
        }
        Unit unit = NULL;
        for (int inherit = 1; inherit >= 0; --inherit) {
            char *body = build_spec_ctor_probe_body(api, owner, spec_type, &info, &params, inherit, zero_arg);
            if (!body) break;
            unit = parse_cpp_probe(header, body, NULL);
            free(body);
            if (unit && !has_errors(api, unit)) break;
            if (unit) { release_unit(api, unit); unit = NULL; }
        }
        free_spec_param_types(&params);
        if (!unit) continue;
        MemberProbe probe = { .api = api, .cursor = api->getNullCursor() };
        api->visitChildren(api->getTranslationUnitCursor(unit), find_probe_constructor_body, &probe);
        if (cursor_missing(api, probe.cursor)
            || api->getCXXAccessSpecifier(probe.cursor) != ACCESS_PUBLIC
            || method_is_deleted(api, unit, probe.cursor)) {
            release_unit(api, unit);
            continue;
        }
        if (matches > 0 && api->equalCursors(probe.cursor, best_cursor)) {
            release_unit(api, unit);
            continue;
        }
        int arity = zero_arg ? 0 : api->getNumArgTypes(api->getCursorType(probe.cursor));
        if (matches == 0) {
            best_unit = unit;
            best_cursor = probe.cursor;
            best_arity = arity;
            matches = 1;
        } else {
            release_unit(api, unit);
            matches += 1;
            break;
        }
    }
    free_spec_ctor_info(&info);
    if (matches == 1 && best_unit) {
        if (header->probe) release_unit(api, header->probe);
        header->probe = best_unit;
        lookup->cursor = best_cursor;
        lookup->arity = best_arity;
        lookup->status = OK;
        return;
    }
    if (best_unit) release_unit(api, best_unit);
    if (matches > 1) lookup->status = AMBIGUOUS;
}

static void probe_cpp_specialization_member(Header *header, const CppClass *owner, MemberLookup *member, int count) {
    const Api *api = &header->api;
    Lookup *lookup = &member->selection;
    if (count < 0) {
        size_t capacity = strlen(owner->name) + lookup->name_len + 96;
        char *body = malloc(capacity);
        if (!body) return;
        snprintf(body, capacity, "void zdev_probe_member() { (void)&::%s::%.*s; }\n",
                 owner->name, (int)lookup->name_len, lookup->name);
        Unit unit = parse_cpp_probe(header, body, NULL);
        free(body);
        if (unit && !select_cpp_member_probe_ex(header, member, unit, 0, 1))
            release_unit(api, unit);
        return;
    }
    size_t capacity = strlen(owner->name) + lookup->name_len + 164;
    for (int i = 0; i < count; ++i) {
        String spelling = api->getTypeSpelling(api->getArgType(lookup->signature_type, (unsigned)i));
        const char *type = api->getCString(spelling);
        if (type) capacity += strlen(type) + 22;
        api->disposeString(spelling);
    }
    char *body = malloc(capacity);
    if (!body) return;
    size_t used = snprintf(body, capacity, "template<class T> T zdev_probe_arg();\nvoid zdev_probe_member(%s::%s* zdev_self) { (void)(zdev_self->%.*s(",
                           member->require_const ? "const " : "", owner->name, (int)lookup->name_len, lookup->name);
    for (int i = 0; i < count; ++i) {
        String spelling = api->getTypeSpelling(api->getArgType(lookup->signature_type, (unsigned)i));
        const char *type = api->getCString(spelling);
        used += snprintf(body + used, capacity - used, "%szdev_probe_arg<%s>()", i ? ", " : "", type ? type : "void");
        api->disposeString(spelling);
    }
    snprintf(body + used, capacity - used, ")); }\n");
    Unit unit = parse_cpp_probe(header, body, NULL);
    free(body);
    if (unit && !select_cpp_member_probe_ex(header, member, unit, 0, 1))
        release_unit(api, unit);
}

uint32_t zdev_foreign_cpp_member(uint8_t *opaque, uintptr_t id, uint8_t *name, uintptr_t length,
                                 uint8_t *signature, uintptr_t signature_len, uint32_t require_const) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    if (!id || id > header->class_count) return MISSING;
    Cursor record = header->classes[id - 1].declaration;
    MemberLookup member = {0};
    Lookup *lookup = &member.selection;
    lookup->header = header;
    lookup->name = name;
    lookup->name_len = length;
    lookup->signature = signature;
    lookup->signature_len = signature_len;
    lookup->status = MISSING;
    member.constructor = length == 3 && !memcmp(name, "new", 3);
    member.require_const = require_const != 0;
    member.field = api->getNullCursor();
    header->record_error[0] = 0;
    if (member.constructor && api->CXXRecord_isAbstract(record)) {
        snprintf(header->record_error, sizeof header->record_error, "cannot construct an abstract class");
        return RECORD_SELECTION_REQUIRED;
    }
    visit_cpp_members(api, record, &member);
    Spelling parameters = signature_len >= 2 ? trim((Spelling){(const char *)signature + 1, signature_len - 2}) : (Spelling){0};
    const int template_member = !member.constructor && memchr(name, '<', length) != NULL;
    if (lookup->status == MISSING && signature_len && template_member && (!parameters.length || word_is(parameters, "void"))) {
        const CppClass *owner = &header->classes[id - 1];
        if (!find_prepared_cpp_method(header, owner, &member)) probe_cpp_member_template(header, owner, &member, 0);
    } else if (lookup->status == MISSING && signature_len) {
        cpp_signature_probe(header, lookup);
        if (lookup->signature_type.kind) {
            visit_cpp_members(api, record, &member);
            if (lookup->status == MISSING) {
                if (member.constructor) probe_cpp_constructor(header, &header->classes[id - 1], lookup);
                else if (template_member) probe_cpp_member_template(header, &header->classes[id - 1], &member, api->getNumArgTypes(lookup->signature_type));
            }
        }
    }
    if (lookup->status == MISSING && header->classes[id - 1].specialization && !api->visitCXXMethods) {
        const CppClass *owner = &header->classes[id - 1];
        if (member.constructor) {
            if (!signature_len || !parameters.length || word_is(parameters, "void"))
                probe_cpp_specialization_ctors(header, owner, &member, signature_len != 0);
        } else if (!template_member && cursor_missing(api, member.field)) {
            int arg_count = lookup->signature_type.kind ? api->getNumArgTypes(lookup->signature_type)
                : (signature_len && (!parameters.length || word_is(parameters, "void")) ? 0 : -1);
            probe_cpp_specialization_member(header, owner, &member, arg_count);
        }
    }
    if (lookup->status == MISSING && member.static_constant) return CONSTANT_VALUE;
    if (member.constructor && lookup->status == MISSING && !member.declares_constructors &&
        (!parameters.length || word_is(parameters, "void"))) {
        header->declaration = record;
        header->cpp_operation = CPP_CONSTRUCTOR;
        header->selected = (Type){0};
        header->selected_arity = 0;
        return OK;
    }
    if (lookup->status == MISSING && !signature_len && !cursor_missing(api, member.field)) {
        Cursor field = member.field;
        if (api->getCXXAccessSpecifier(field) != ACCESS_PUBLIC) {
            snprintf(header->record_error, sizeof header->record_error, "C++ field is not public");
            return RECORD_SELECTION_REQUIRED;
        }
        if (api->Cursor_isBitField(field)) {
            if (header->classes[id - 1].specialization)
                snprintf(header->record_error, sizeof header->record_error, "C++ bit-field is unsupported");
            else
                snprintf(header->record_error, sizeof header->record_error, "C++ field '%.*s' is a bitfield", (int)length, name);
            return RECORD_SELECTION_REQUIRED;
        }
        Type type = api->getCursorType(field);
        Type canonical = api->getCanonicalType(type);
        if (canonical.kind == CLANG_LVALUE_REF) {
            snprintf(header->record_error, sizeof header->record_error, "C++ reference fields are unsupported");
            return RECORD_SELECTION_REQUIRED;
        }
        if (!function_abi_type(header, type, field)) {
            if (canonical.kind == CLANG_RECORD && !std_byte_string(api, canonical, 1))
                snprintf(header->record_error, sizeof header->record_error, "C++ field '%.*s' must be selected as a non-owning class", (int)length, name);
            else if (!header->record_error[0])
                snprintf(header->record_error, sizeof header->record_error, "unsupported C++ type in selected field");
            return RECORD_SELECTION_REQUIRED;
        }
        header->declaration = field;
        header->selected = type;
        header->selected_arity = 0;
        header->cpp_operation = CPP_GET;
        return OK;
    }
    if (lookup->status != OK) {
        if (lookup->status == AMBIGUOUS)
            snprintf(header->record_error, sizeof header->record_error, "C++ member '%s::%.*s' is overloaded or ambiguous", header->classes[id - 1].name, (int)length, name);
        else if (member.rvalue && !lookup->signature_len)
            snprintf(header->record_error, sizeof header->record_error, "C++ member '%.*s' is rvalue-qualified", (int)length, name);
        else
            snprintf(header->record_error, sizeof header->record_error, "no C++ overload matches '%s::%.*s'", header->classes[id - 1].name, (int)length, name);
        return RECORD_SELECTION_REQUIRED;
    }
    Cursor cursor = lookup->cursor;
    if (api->getCXXAccessSpecifier(cursor) != ACCESS_PUBLIC) {
        snprintf(header->record_error, sizeof header->record_error, "C++ overload '%.*s' must be public", (int)length, name);
        return RECORD_SELECTION_REQUIRED;
    }
    Type function = api->getCursorType(cursor);
    if (member.constructor && lookup->arity > 0 &&
        cpp_constructor_needs_probe(api, record, cursor, lookup->arity, api->getNumArgTypes(function)) &&
        !validate_cpp_constructor(header, &header->classes[id - 1], function, lookup->arity))
        return RECORD_SELECTION_REQUIRED;
    if (api->isFunctionTypeVariadic(function) ||
        method_is_deleted(api, header->classes[id - 1].specialization ? header->classes[id - 1].specialization : header->unit, cursor)) {
        snprintf(header->record_error, sizeof header->record_error, "unsupported deleted or variadic C++ member");
        return RECORD_SELECTION_REQUIRED;
    }
    if (!member.constructor && !function_abi_type(header, api->getResultType(function), cursor)) goto unsupported_member;
    for (int i = 0; i < lookup->arity; ++i) {
        if (function_abi_type(header, parameter_type(api, function, (unsigned)i), api->Cursor_getArgument(cursor, (unsigned)i)) <= ABI_VOID)
            goto unsupported_member;
    }
    header->declaration = cursor;
    header->selected_arity = lookup->arity;
    header->selected = function;
    header->cpp_operation = member.constructor ? CPP_CONSTRUCTOR : api->CXXMethod_isStatic(cursor) ? CPP_STATIC : CPP_METHOD;
    return OK;
unsupported_member:
    if (!header->record_error[0])
        snprintf(header->record_error, sizeof header->record_error, "unsupported C++ type in selected member signature");
    return RECORD_SELECTION_REQUIRED;
}

uint32_t zdev_foreign_cpp_setter(uint8_t *opaque) {
    Header *header = (Header *)opaque;
    if (header->cpp_operation != CPP_GET || header->api.isConstQualifiedType(header->selected)) return 0;
    if (std_byte_string(&header->api, header->api.getCanonicalType(header->selected), 1)) return 0;
    if (function_abi_type(header, header->selected, header->declaration) == ABI_CPP_HANDLE) return 0;
    header->cpp_operation = CPP_SET;
    header->selected_arity = 1;
    return 1;
}

uint32_t zdev_foreign_cpp_flags(uint8_t *opaque) {
    const Header *header = (Header *)opaque;
    const Api *api = &header->api;
    return (uint32_t)header->cpp_operation
        | (header->cpp_operation == CPP_METHOD && api->CXXMethod_isConst(header->declaration) ? 256 : 0)
        | (header->cpp_operation == CPP_METHOD && api->Type_getCXXRefQualifier(header->selected) == 1 ? 512 : 0);
}

typedef struct { const Api *api; const char *usr; int found; } CallProbe;

static unsigned find_probe_call(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    CallProbe *probe = opaque;
    const Api *api = probe->api;
    if (cursor.kind == EXPR_DECL_REF) {
        Cursor reference = api->getCursorReferenced(cursor);
        if (reference.kind == DECL_FUNCTION) {
            String usr = api->getCursorUSR(reference);
            const char *spelling = api->getCString(usr);
            probe->found = spelling && !strcmp(spelling, probe->usr);
            api->disposeString(usr);
            if (probe->found) return BREAK;
        }
    }
    return CHILDREN;
}

static unsigned find_probe_body(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    CallProbe *probe = opaque;
    if (cursor.kind != DECL_FUNCTION || !cursor_name_is(probe->api, cursor, "zdev_probe_call")) return NEXT;
    probe->api->visitChildren(cursor, find_probe_call, probe);
    return BREAK;
}

static int validate_cpp_prefix(Header *header, const Lookup *lookup, Type type) {
    const Api *api = &header->api;
    char name[32768];
    if (header->specialization_name) {
        snprintf(name, sizeof name, "%s", header->specialization_name);
    } else {
        size_t length = qualified_name(api, lookup->cursor, (uint8_t *)name, sizeof name - 1);
        if (length == SIZE_MAX) return 0;
        name[length] = 0;
    }
    size_t capacity = strlen(name) + 152;
    for (int i = 0; i < lookup->arity; ++i) {
        String spelling = api->getTypeSpelling(api->getCanonicalType(parameter_type(api, type, (unsigned)i)));
        const char *parameter = api->getCString(spelling);
        if (parameter) capacity += strlen(parameter) + 22;
        api->disposeString(spelling);
    }
    char *body = malloc(capacity);
    if (!body) return 0;
    size_t used = snprintf(body, capacity,
        "template<class T> T zdev_probe_arg();\nvoid zdev_probe_call() { (void)(::%s(", name);
    for (int i = 0; i < lookup->arity; ++i) {
        String spelling = api->getTypeSpelling(api->getCanonicalType(parameter_type(api, type, (unsigned)i)));
        const char *parameter = api->getCString(spelling);
        used += snprintf(body + used, capacity - used, "%szdev_probe_arg<%s>()", i ? ", " : "", parameter ? parameter : "void");
        api->disposeString(spelling);
    }
    snprintf(body + used, capacity - used, ")); }\n");
    Unit unit = parse_cpp_probe(header, body, &header->validation);
    free(body);
    if (!unit) return 0;
    String usr = api->getCursorUSR(lookup->cursor);
    CallProbe probe = {api, api->getCString(usr), 0};
    if (!has_errors(api, unit) && probe.usr) {
        api->visitChildren(api->getTranslationUnitCursor(unit), find_probe_body, &probe);
        if (!probe.found)
            snprintf(header->record_error, sizeof header->record_error, "C++ call '%s' resolves to a different overload", name);
    } else {
        for (unsigned i = 0; i < api->getNumDiagnostics(unit); ++i) {
            Diagnostic diagnostic = api->getDiagnostic(unit, i);
            if (api->getDiagnosticSeverity(diagnostic) >= ERROR_DIAGNOSTIC) {
                String spelling = api->getDiagnosticSpelling(diagnostic);
                const char *message = api->getCString(spelling);
                if (message) snprintf(header->record_error, sizeof header->record_error, "%s", message);
                api->disposeString(spelling);
            }
            api->disposeDiagnostic(diagnostic);
            if (header->record_error[0]) break;
        }
    }
    api->disposeString(usr);
    return probe.found;
}

static unsigned find_specialized_function(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    SpecializationLookup *lookup = opaque;
    const Api *api = lookup->api;
    void *file = NULL;
    api->getSpellingLocation(api->getCursorLocation(cursor), &file, NULL, NULL, NULL);
    if (file != lookup->file) return NEXT;
    if (cursor.kind == EXPR_DECL_REF) {
        Cursor function = api->getCursorReferenced(cursor);
        if (function.kind == DECL_FUNCTION && !cursor_missing(api, api->getSpecializedCursorTemplate(function))) {
            lookup->function = function;
            return BREAK;
        }
    }
    return CHILDREN;
}

static uint32_t select_cpp_specialization(Header *header, Lookup *selection) {
    static const char suffix[] = ".zeo-specialization.cpp";
    const Api *api = &header->api;
    size_t path_len = strlen(header->path);
    size_t name_len = selection->name_len;
    if (path_len > 32768 || name_len > 32768 || strpbrk(header->path, "\"\r\n")) return TYPE;
    for (size_t i = 0; i < name_len; ++i) {
        char c = (char)selection->name[i];
        if (!c || (!word_byte(c) && !strchr(":<>, +-*&", c))) return TYPE;
    }
    char *path = malloc(path_len + sizeof suffix);
    size_t capacity = path_len + name_len + selection->signature_len + 384;
    char *source = malloc(capacity);
    char *name = malloc(name_len + 1);
    if (!path || !source || !name) {
        free(path);
        free(source);
        free(name);
        return ALLOCATION;
    }
    memcpy(path, header->path, path_len);
    memcpy(path + path_len, suffix, sizeof suffix);
    memcpy(name, selection->name, name_len);
    name[name_len] = 0;
    Spelling parameters = {"", 0};
    if (selection->signature_len >= 2)
        parameters = trim((Spelling){(const char *)selection->signature + 1, selection->signature_len - 2});
    if (word_is(parameters, "void")) parameters.length = 0;
    int used = selection->signature_len
        ? snprintf(source, capacity,
            "#include \"%s\"\nnamespace {\n"
            "template<class... P> struct zdev_probe_overload {\n"
            "template<class R> static auto select(R (*p)(P...)) -> R (*)(P...) { return p; }\n};\n"
            "auto zdev_specialization = zdev_probe_overload<%.*s>::select(&::%s);\n}\n",
            header->path, (int)parameters.length, parameters.data, name)
        : snprintf(source, capacity, "#include \"%s\"\nnamespace { auto zdev_specialization = &::%s; }\n",
            header->path, name);
    if (header->probe) release_unit(api, header->probe);
    header->probe = NULL;
    uint32_t status = MISSING;
    Unit spec_unit = parse_cached_probe_tu(header, path, source, (size_t)used, 0);
    if (spec_unit) {
        header->probe = spec_unit;
        if (!has_errors(api, spec_unit)) {
            SpecializationLookup lookup = {api, api->getFile(spec_unit, path), api->getNullCursor()};
            api->visitChildren(api->getTranslationUnitCursor(spec_unit), find_specialized_function, &lookup);
            Type type = api->getCursorType(lookup.function);
            int arity = signature_arity(api, type, selection);
            if (!cursor_missing(api, lookup.function) && arity >= 0
                && supports_cpp_arity(api, lookup.function, arity, api->getNumArgTypes(type))) {
                selection->cursor = lookup.function;
                selection->arity = arity;
                header->specialization_name = name;
                name = NULL;
                status = OK;
            }
        }
    }
    free(path);
    free(source);
    free(name);
    return status;
}

static unsigned find_catch_declaration(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    Lookup *lookup = opaque;
    const Api *api = &lookup->header->api;
    if (cursor.kind == DECL_NAMESPACE || cursor.kind == DECL_UNEXPOSED || cursor.kind == DECL_LINKAGE)
        return CHILDREN;
    if (cursor.kind != DECL_STRUCT && cursor.kind != DECL_CLASS && !typedef_decl_kind(cursor.kind))
        return NEXT;
    if (!qualified_equal(api, cursor, lookup->name, lookup->name_len)) return NEXT;
    Cursor definition = api->getCursorDefinition(cursor);
    lookup->cursor = cursor_missing(api, definition) ? cursor : definition;
    lookup->status = OK;
    return BREAK;
}

uint32_t zdev_foreign_validate_catch(uint8_t *opaque, uint8_t *text, uintptr_t length) {
    static const char suffix[] = ".zeo-exception.cpp";
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    size_t path_len = strlen(header->path);
    if (length == 0 || length > 32768 || path_len > 32768 || strpbrk(header->path, "\"\r\n")) return TYPE;
    for (size_t i = 0; i < length; ++i) {
        char c = (char)text[i];
        if (!c || (!word_byte(c) && !strchr(":<>, +-*&", c))) return TYPE;
    }
    if (length >= 2 && text[0] == ':' && text[1] == ':') {
        text += 2;
        length -= 2;
    }
    size_t capacity = path_len + length + 1024;
    for (size_t i = 0; i < header->catch_count; ++i) {
        size_t extra = strlen(header->catch_types[i]) + 160;
        if (extra > SIZE_MAX - capacity) return ALLOCATION;
        capacity += extra;
    }
    if (capacity > UINT32_MAX) return ALLOCATION;
    char *path = malloc(path_len + sizeof suffix);
    char *source = malloc(capacity);
    char *name = malloc(length + 1);
    if (!path || !source || !name) {
        free(path);
        free(source);
        free(name);
        return ALLOCATION;
    }
    memcpy(path, header->path, path_len);
    memcpy(path + path_len, suffix, sizeof suffix);
    memcpy(name, text, length);
    name[length] = 0;
    const char *global = strchr(name, ':') ? "::" : "";
    size_t used = (size_t)snprintf(source, capacity,
        "#include <exception>\n#include <new>\n#include <type_traits>\n#include \"%s\"\nnamespace {\n"
        "using zdev_candidate = std::remove_cv_t<%s%s>;\n"
        "static_assert(std::is_class_v<zdev_candidate>, \"expected a C++ exception class\");\n"
        "static_assert(!std::is_same_v<zdev_candidate, std::exception> && "
        "std::is_convertible_v<zdev_candidate*, std::exception*>, "
        "\"exception type must be publicly and unambiguously derived from std::exception\");\n"
        "static_assert(!std::is_convertible_v<zdev_candidate*, std::bad_alloc*>, "
        "\"exception type is already caught by AllocationFailure\");\n",
        header->path, global, name);
    for (size_t i = 0; i < header->catch_count; ++i)
        used += (size_t)snprintf(source + used, capacity - used,
            "static_assert(!std::is_convertible_v<zdev_candidate*, std::remove_cv_t<%s%s>*>, "
            "\"exception type is already caught by an earlier mapping\");\n",
            strchr(header->catch_types[i], ':') ? "::" : "", header->catch_types[i]);
    memcpy(source + used, "}\n", 3);
    size_t source_len = used + 2;
    uint32_t status = RECORD_INVALID;
    int cached = 0;
    if (lookup_result_cache(header->cache_epoch, RESULT_CATCH, source, source_len, &cached) && cached) {
        status = OK;
    } else {
        UnsavedFile unsaved = {path, source, (unsigned long)source_len};
        Unit unit = parse_cpp_source(header, &unsaved, &header->catch_validation, PREAMBLE_CATCH);
        snprintf(header->record_error, sizeof header->record_error, "expected a C++ exception class");
        if (unit) {
            status = OK;
            for (unsigned i = 0; i < api->getNumDiagnostics(unit); ++i) {
                Diagnostic diagnostic = api->getDiagnostic(unit, i);
                if (api->getDiagnosticSeverity(diagnostic) >= ERROR_DIAGNOSTIC) {
                    String spelling = api->getDiagnosticSpelling(diagnostic);
                    const char *message = api->getCString(spelling);
                    if (message) snprintf(header->record_error, sizeof header->record_error, "%s", message);
                    api->disposeString(spelling);
                    status = RECORD_INVALID;
                }
                api->disposeDiagnostic(diagnostic);
                if (status != OK) break;
            }
            if (status == OK) store_result_cache(header->cache_epoch, RESULT_CATCH, source, source_len, 1);
        }
    }
    if (status == OK) {
        char **types = realloc(header->catch_types, (header->catch_count + 1) * sizeof(*types));
        if (types) {
            header->catch_types = types;
            header->catch_types[header->catch_count++] = name;
            name = NULL;
        } else {
            status = ALLOCATION;
        }
    }
    free(name);
    free(source);
    free(path);
    return status;
}

uint32_t zdev_foreign_catch_declaration(uint8_t *opaque, uint8_t *text, uintptr_t length) {
    Header *header = (Header *)opaque;
    if (length >= 2 && text[0] == ':' && text[1] == ':') {
        text += 2;
        length -= 2;
    }
    Lookup lookup = {0};
    lookup.header = header;
    lookup.name = text;
    lookup.name_len = length;
    lookup.status = MISSING;
    const Api *api = &header->api;
    api->visitChildren(api->getTranslationUnitCursor(header->unit), find_catch_declaration, &lookup);
    if (lookup.status == OK) header->declaration = lookup.cursor;
    return lookup.status;
}

static int function_written_deleted(const Header *header, Cursor cursor) {
    const Api *api = &header->api;
    Unit unit = header->specialization_name ? header->probe : header->unit;
    Token *tokens = NULL;
    unsigned count = 0;
    int assignment = 0;
    int deleted = 0;
    api->tokenize(unit, api->getCursorExtent(cursor), &tokens, &count);
    for (unsigned i = 0; i < count; ++i) {
        String spelling = api->getTokenSpelling(unit, tokens[i]);
        const char *text = api->getCString(spelling);
        deleted = text && assignment && !strcmp(text, "delete");
        int body = text && !strcmp(text, "{");
        assignment = text && !strcmp(text, "=");
        api->disposeString(spelling);
        if (deleted || body) break;
    }
    api->disposeTokens(unit, tokens, count);
    return deleted;
}

uint32_t zdev_foreign_select(uint8_t *opaque, uint8_t *name, uintptr_t length,
                            uint8_t *signature, uintptr_t signature_len, uint32_t infer_name) {
    Header *header = (Header *)opaque;
    header->cpp_operation = CPP_FREE;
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
    header->record_error[0] = 0;
    free(header->specialization_name);
    header->specialization_name = NULL;
    api->visitChildren(api->getTranslationUnitCursor(header->unit), find_function, &lookup);
    if (lookup.status == MISSING && header->cpp && signature_len) {
        cpp_signature_probe(header, &lookup);
        if (lookup.signature_type.kind)
            api->visitChildren(api->getTranslationUnitCursor(header->unit), find_function, &lookup);
    }
    if (lookup.status == MISSING && header->cpp && memchr(lookup.name, '<', lookup.name_len))
        lookup.status = select_cpp_specialization(header, &lookup);
    if (header->cpp && signature_len && (lookup.status == MISSING || lookup.status == AMBIGUOUS)) {
        const char *message = lookup.status == AMBIGUOUS ? "ambiguous C++ overload"
            : !lookup.signature_type.kind ? "invalid C++ signature" : "no C++ overload matches";
        snprintf(header->record_error, sizeof header->record_error, "%s '%.*s%.*s'", message,
                 (int)lookup.name_len, lookup.name, (int)signature_len, signature);
        return RECORD_SELECTION_REQUIRED;
    }
    if (lookup.status != OK) return lookup.status;
    if (!header->cpp && api->getCursorLinkage(lookup.cursor) != EXTERNAL_LINKAGE) return TYPE;
    Type function = api->getCursorType(lookup.cursor);
    unsigned convention = api->getFunctionTypeCallingConv(function);
    int count = api->getNumArgTypes(function);
    if (header->cpp && api->isFunctionTypeVariadic(function)) {
        snprintf(header->record_error, sizeof header->record_error, "variadic C++ functions are unsupported");
        return RECORD_SELECTION_REQUIRED;
    }
    if (count < 0 || function.kind == CLANG_FUNCTION_NOPROTO || api->isFunctionTypeVariadic(function)
        || (convention != CALL_C && convention != CALL_WIN64))
        return TYPE;
    if (header->cpp) {
        if (function_written_deleted(header, lookup.cursor)) {
            snprintf(header->record_error, sizeof header->record_error, "selected C++ function is deleted");
            return RECORD_SELECTION_REQUIRED;
        }
        if (api->getCursorAvailability(lookup.cursor) >= AVAILABILITY_UNAVAILABLE) {
            snprintf(header->record_error, sizeof header->record_error, "selected C++ declaration is deleted or unavailable");
            return RECORD_SELECTION_REQUIRED;
        }
        if (lookup.arity < count && !validate_cpp_prefix(header, &lookup, function)) goto unsupported;
    }
    if (!function_abi_type(header, api->getResultType(function), lookup.cursor)) goto unsupported;
    for (int i = 0; i < lookup.arity; ++i) {
        if (function_abi_type(header, parameter_type(api, function, (unsigned)i), api->Cursor_getArgument(lookup.cursor, (unsigned)i)) <= ABI_VOID)
            goto unsupported;
    }
    header->selected = function;
    header->selected_arity = lookup.arity;
    header->declaration = lookup.cursor;
    return OK;
unsupported:
    if (header->cpp && !header->record_error[0])
        snprintf(header->record_error, sizeof header->record_error, "unsupported C++ type in selected function signature");
    return header->record_error[0] ? RECORD_SELECTION_REQUIRED : TYPE;
}

uint32_t zdev_foreign_may_throw(uint8_t *opaque) {
    const Header *header = (Header *)opaque;
    if (!header->cpp) return 0;
    if (header->cpp_operation == CPP_CONSTRUCTOR) return 1;
    if (header->cpp_operation == CPP_GET || header->cpp_operation == CPP_SET) return 0;
    const Api *api = &header->api;
    Type result = api->getCanonicalType(api->getResultType(header->selected));
    if (result.kind != CLANG_LVALUE_REF && (std_byte_string(api, result, 1) || cpp_class_type(header, result, 1))) return 1;
    for (int i = 0; i < header->selected_arity; ++i)
        if (std_byte_string(api, api->getCanonicalType(api->getArgType(header->selected, (unsigned)i)), 1)) return 1;
    if (header->selected_arity < header->api.getNumArgTypes(header->selected)) return 1;
    int exception = header->api.getExceptionSpecificationType(header->selected);
    return exception != EXCEPTION_EMPTY && exception != EXCEPTION_NOEXCEPT && exception != EXCEPTION_NOTHROW;
}

uintptr_t zdev_foreign_arity(uint8_t *opaque) {
    const Header *header = (Header *)opaque;
    return (uintptr_t)header->selected_arity;
}

uint32_t zdev_foreign_uses_defaults(uint8_t *opaque) {
    const Header *header = (Header *)opaque;
    return header->selected_arity < header->api.getNumArgTypes(header->selected);
}

static Type selected_type(const Header *header, uintptr_t slot) {
    if (slot == UINT32_MAX) return header->constant_type;
    if (header->cpp_operation == CPP_GET || header->cpp_operation == CPP_SET) return header->selected;
    return slot ? parameter_type(&header->api, header->selected, (unsigned)(slot - 1))
                : header->api.getResultType(header->selected);
}

uint32_t zdev_foreign_type(uint8_t *opaque, uintptr_t slot) {
    Header *header = (Header *)opaque;
    Cursor origin = slot && header->cpp_operation != CPP_SET ? header->api.Cursor_getArgument(header->declaration, (unsigned)(slot - 1)) : header->declaration;
    uint32_t code = function_abi_type(header, selected_type(header, slot), origin);
    return header->cpp_operation == CPP_SET && code == ABI_CPP_VIEW ? ABI_TEXT : code;
}

uintptr_t zdev_foreign_slot_class(uint8_t *opaque, uintptr_t slot) {
    const Header *header = (Header *)opaque;
    Type type = selected_type(header, slot);
    int reference = header->api.getCanonicalType(type).kind == CLANG_LVALUE_REF;
    if (header->cpp_operation == CPP_GET) return cpp_class_type(header, type, 0);
    return cpp_class_type(header, type, reference ? -1 : 1);
}

uint32_t zdev_foreign_reference_is_const(uint8_t *opaque, uintptr_t slot) {
    const Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Type type = api->getCanonicalType(selected_type(header, slot));
    return type.kind == CLANG_LVALUE_REF && api->isConstQualifiedType(api->getPointeeType(type));
}

uint32_t zdev_foreign_is_reference(uint8_t *opaque, uintptr_t slot) {
    Header *header = (Header *)opaque;
    if (header->cpp_operation == CPP_GET && cpp_class_type(header, header->selected, 0)) return 1;
    return header->api.getCanonicalType(selected_type(header, slot)).kind == CLANG_LVALUE_REF;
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

uintptr_t zdev_foreign_record_error(uint8_t *opaque, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    return copy_output(header->record_error, out, capacity);
}

enum CompletionKind { COMPLETION_FUNCTION = 1, COMPLETION_ENUM, COMPLETION_MACRO, COMPLETION_RECORD };

static unsigned completion_kind(Cursor cursor) {
    switch (cursor.kind) {
    case DECL_FUNCTION: return COMPLETION_FUNCTION;
    case DECL_ENUM_CONSTANT: return COMPLETION_ENUM;
    case MACRO_DEFINITION: return COMPLETION_MACRO;
    case DECL_STRUCT: case DECL_TYPEDEF: return COMPLETION_RECORD;
    default: return 0;
    }
}

typedef struct {
    Header *header;
    void *file;
    const uint8_t *prefix;
    size_t length;
    unsigned filter;
    CursorVec items;
    int failed;
} CompletionLookup;

static unsigned collect_completion_item(Cursor cursor, Cursor parent, void *opaque) {
    (void)parent;
    CompletionLookup *lookup = opaque;
    const Api *api = &lookup->header->api;
    if (cursor.kind == DECL_ENUM) return CHILDREN;
    unsigned kind = completion_kind(cursor);
    if (!kind || (lookup->filter && lookup->filter != kind)) return NEXT;
    if (kind == COMPLETION_RECORD && api->getCanonicalType(api->getCursorType(cursor)).kind != CLANG_RECORD) return NEXT;
    if (kind == COMPLETION_MACRO) {
        void *file = NULL;
        api->getSpellingLocation(api->getCursorLocation(cursor), &file, NULL, NULL, NULL);
        if (!file || file != lookup->file || api->Cursor_isMacroFunctionLike(cursor)) return NEXT;
    }
    String spelling = api->getCursorSpelling(cursor);
    const char *name = api->getCString(spelling);
    int matches = name && *name && strlen(name) >= lookup->length &&
        (!lookup->length || !memcmp(name, lookup->prefix, lookup->length));
    api->disposeString(spelling);
    if (matches && !cursor_vec_push(&lookup->items, cursor)) {
        lookup->failed = 1;
        return BREAK;
    }
    return NEXT;
}

uintptr_t zdev_foreign_completion(uint8_t *opaque, uint8_t *prefix, uintptr_t length, uint32_t filter) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    if (header->completion_unit) return header->completion_count;
    header->completion_unit = parse_cached_probe_tu(header, header->path, NULL, 0, DETAILED_PREPROCESSING);
    if (!header->completion_unit) return 0;
    CompletionLookup lookup = { .header = header, .file = api->getFile(header->completion_unit, header->path),
                                .prefix = prefix, .length = length, .filter = filter };
    api->visitChildren(api->getTranslationUnitCursor(header->completion_unit), collect_completion_item, &lookup);
    if (lookup.failed) {
        free(lookup.items.items);
        return 0;
    }
    header->completion_items = lookup.items.items;
    header->completion_count = lookup.items.len;
    return lookup.items.len;
}

uint32_t zdev_foreign_completion_item(uint8_t *opaque, uintptr_t index, uint8_t *out, uintptr_t capacity,
                                      uintptr_t *length) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    if (index >= header->completion_count) {
        *length = 0;
        return 0;
    }
    Cursor cursor = header->completion_items[index];
    String name = api->getCursorSpelling(cursor);
    *length = copy_output(api->getCString(name), out, capacity);
    api->disposeString(name);
    return completion_kind(cursor);
}

uint32_t zdev_foreign_record_candidate(uint8_t *opaque, uint8_t *name, uintptr_t length) {
    Header *header = (Header *)opaque;
    size_t prior = header->record_count;
    const Api *api = &header->api;
    RecordLookup lookup = { .header = header, .name = name, .length = length, .status = RECORD_INVALID };
    api->visitChildren(api->getTranslationUnitCursor(header->unit), find_record_declaration, &lookup);
    if (lookup.status != OK) return lookup.status;
    size_t id = find_value_record(header, lookup.found);
    if (id) return OK;
    uint32_t status = zdev_foreign_select_record(opaque, name, length, &id);
    if (status == OK) status = inspect_record(header, id, 0);
    while (header->record_count > prior) {
        ValueRecord *added = &header->records[--header->record_count];
        free(added->fields);
        free(added->name);
    }
    return status;
}

uintptr_t zdev_foreign_record_count(uint8_t *opaque) {
    return ((Header *)opaque)->record_count;
}

uintptr_t zdev_foreign_slot_record(uint8_t *opaque, uintptr_t slot) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Type type = selected_type(header, slot);
    if (api->getCanonicalType(type).kind == CLANG_LVALUE_REF) type = api->getPointeeType(type);
    return find_value_record(header, record_cursor(api, type));
}

uintptr_t zdev_foreign_record_name(uint8_t *opaque, uintptr_t id, uint8_t *out, uintptr_t capacity) {
    return copy_output(((Header *)opaque)->records[id - 1].name, out, capacity);
}

uintptr_t zdev_foreign_record_field_count(uint8_t *opaque, uintptr_t id) {
    return ((Header *)opaque)->records[id - 1].field_count;
}

uintptr_t zdev_foreign_record_field_name(uint8_t *opaque, uintptr_t id, uintptr_t field,
                                         uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    String name = api->getCursorSpelling(header->records[id - 1].fields[field]);
    uintptr_t length = copy_output(api->getCString(name), out, capacity);
    api->disposeString(name);
    return length;
}

static Type record_field_type(const Header *header, uintptr_t id, uintptr_t field, uintptr_t depth) {
    const Api *api = &header->api;
    Type type = api->getCursorType(header->records[id - 1].fields[field]);
    for (uintptr_t i = 0; i < depth; ++i)
        type = api->getArrayElementType(unalias_type(api, type));
    return type;
}

uint32_t zdev_foreign_record_field_type(uint8_t *opaque, uintptr_t id, uintptr_t field, uintptr_t depth,
                                       uintptr_t *argument) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Type type = record_field_type(header, id, field, depth);
    Type canonical = api->getCanonicalType(type);
    if (canonical.kind == CLANG_RECORD) {
        *argument = find_value_record(header, record_cursor(api, type));
        return ABI_RECORD;
    }
    if (canonical.kind == CLANG_CONSTANT_ARRAY) {
        *argument = (uintptr_t)api->getArraySize(canonical);
        return ABI_ARRAY;
    }
    uint32_t abi = abi_type(header, type, header->records[id - 1].fields[field]);
    if (abi == ABI_CALLBACK) *argument = (uintptr_t)callback_arity(header, callback_function(api, type));
    return abi;
}

uint32_t zdev_foreign_record_field_callback_type(uint8_t *opaque, uintptr_t id, uintptr_t field, uintptr_t depth,
                                                uintptr_t argument) {
    Header *header = (Header *)opaque;
    const Api *api = &header->api;
    Type function = callback_function(api, record_field_type(header, id, field, depth));
    Type type = argument ? api->getArgType(function, (unsigned)(argument - 1)) : api->getResultType(function);
    return scalar_type(header, type, api->getNullCursor());
}

uintptr_t zdev_foreign_constant_string(uint8_t *opaque, uint8_t *out, uintptr_t capacity) {
    Header *header = (Header *)opaque;
    return copy_output(header->constant_string, out, capacity);
}

static size_t qualified_name(const Api *api, Cursor cursor, uint8_t *out, size_t capacity) {
    if (is_unit_cursor(cursor)) return 0;
    if (cursor.kind != DECL_FUNCTION && cursor.kind != DECL_NAMESPACE && cursor.kind != DECL_STRUCT && cursor.kind != DECL_CLASS) return SIZE_MAX;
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
    if (header->specialization_name) return copy_output(header->specialization_name, out, capacity);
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
    if (header->cpp_operation == CPP_SET) return copy_output("value", out, capacity);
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
