/*
 * Build wrapper for the unmodified Lua 5.4.9 library (`MAKE_LIB` unity build).
 *
 * Compiles Lua strictly as portable C11 without POSIX/readline extensions so
 * the example builds with zero extra system libraries on Windows MSVC and
 * Linux GCC/Clang. Diagnostic guards keep upstream Lua files unmodified.
 */
#define MAKE_LIB

#if defined(__GNUC__) || defined(__clang__)
#  pragma GCC diagnostic push
#  pragma GCC diagnostic ignored "-Wpedantic"
#  pragma GCC diagnostic ignored "-Wunused-function"
#  pragma GCC diagnostic ignored "-Wunused-parameter"
#  pragma GCC diagnostic ignored "-Wsign-compare"
#endif

#include "../vendor/lua/lprefix.h"

#include <assert.h>
#include <ctype.h>
#include <errno.h>
#include <float.h>
#include <limits.h>
#include <locale.h>
#include <math.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define LUA_CORE
#define LUA_LIB
#define ltable_c
#define lvm_c
#include "../vendor/lua/luaconf.h"

#undef LUAI_FUNC
#undef LUAI_DDEC
#undef LUAI_DDEF
#define LUAI_FUNC static
#define LUAI_DDEC(def) /* empty */
#define LUAI_DDEF static

#include "../vendor/lua/lzio.c"
#include "../vendor/lua/lctype.c"
#include "../vendor/lua/lopcodes.c"
#include "../vendor/lua/lmem.c"
#include "../vendor/lua/lundump.c"
#include "../vendor/lua/ldump.c"
#include "../vendor/lua/lstate.c"
#include "../vendor/lua/lgc.c"
#include "../vendor/lua/llex.c"
#include "../vendor/lua/lcode.c"
#include "../vendor/lua/lparser.c"
#include "../vendor/lua/ldebug.c"
#include "../vendor/lua/lfunc.c"
#include "../vendor/lua/lobject.c"
#include "../vendor/lua/ltm.c"
#include "../vendor/lua/lstring.c"
#include "../vendor/lua/ltable.c"
#include "../vendor/lua/ldo.c"
#include "../vendor/lua/lvm.c"
#include "../vendor/lua/lapi.c"

#include "../vendor/lua/lauxlib.c"

#include "../vendor/lua/lbaselib.c"
#include "../vendor/lua/lcorolib.c"
#include "../vendor/lua/ldblib.c"
#include "../vendor/lua/liolib.c"
#include "../vendor/lua/lmathlib.c"
#include "../vendor/lua/loadlib.c"
#include "../vendor/lua/loslib.c"
#include "../vendor/lua/lstrlib.c"
#include "../vendor/lua/ltablib.c"
#include "../vendor/lua/lutf8lib.c"
#include "../vendor/lua/linit.c"

#if defined(__GNUC__) || defined(__clang__)
#  pragma GCC diagnostic pop
#endif
