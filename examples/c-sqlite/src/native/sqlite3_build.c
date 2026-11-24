/*
 * Build wrapper for the unmodified SQLite 3.54.1 amalgamation.
 *
 * Zeo compiles host C units strictly as C11 (`-std=c11 -pedantic-errors` on
 * GCC/Clang, `/std:c11 /TC` on MSVC). Defining POSIX feature macros on
 * non-Windows hosts exposes standard Unix interfaces (`usleep`, `ftruncate`,
 * etc.) used by SQLite's Unix VFS, while single-threaded and extensionless
 * options match Zeo's thread-affine `Database` wrapper without requiring `-ldl`.
 */
#if !defined(_WIN32)
#  ifndef _DEFAULT_SOURCE
#    define _DEFAULT_SOURCE 1
#  endif
#  ifndef _POSIX_C_SOURCE
#    define _POSIX_C_SOURCE 200809L
#  endif
#endif

#define SQLITE_THREADSAFE 0
#define SQLITE_OMIT_LOAD_EXTENSION 1

#if defined(__GNUC__) || defined(__clang__)
#  pragma GCC diagnostic push
#  pragma GCC diagnostic ignored "-Wpedantic"
#  pragma GCC diagnostic ignored "-Wunused-parameter"
#  pragma GCC diagnostic ignored "-Wsign-compare"
#endif

#include "../vendor/sqlite/sqlite3.c"

#if defined(__GNUC__) || defined(__clang__)
#  pragma GCC diagnostic pop
#endif
