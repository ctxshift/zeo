cmake_minimum_required(VERSION 3.20)
project(zeo_bootstrap LANGUAGES C)

include(snapshot-inputs.cmake)
if(NOT CMAKE_SYSTEM_NAME STREQUAL ZEO_SYSTEM)
  message(FATAL_ERROR "Expected a native compiler for ${ZEO_HOST}")
endif()
if((WIN32 AND NOT CMAKE_C_COMPILER_ID STREQUAL "MSVC") OR
   (NOT WIN32 AND NOT CMAKE_C_COMPILER_ID MATCHES "^(GNU|Clang|AppleClang)$"))
  message(FATAL_ERROR "Unsupported C compiler for ${ZEO_HOST}")
endif()

set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)
include(CheckCSourceCompiles)
check_c_source_compiles("
#if !(${ZEO_ARCH_TEST})
#error wrong bootstrap architecture
#endif
int main(void) { return 0; }" ZEO_NATIVE_ARCH)
if(NOT ZEO_NATIVE_ARCH)
  message(FATAL_ERROR "Expected a native compiler for ${ZEO_HOST}")
endif()

set(BUILD_TESTING OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_SHARED OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_BENCH OFF CACHE BOOL "" FORCE)
add_subdirectory("${ZEO_UV_SOURCE}" libuv)

list(TRANSFORM ZEO_UNITS PREPEND "${ZEO_GENERATED_DIR}/")
add_executable(zeo-dev ${ZEO_UNITS} ${ZEO_NATIVE_SOURCES})
set_target_properties(zeo-dev PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
target_include_directories(zeo-dev PRIVATE source/compiler/src/native source/src/codegen/runtime)
target_link_libraries(zeo-dev PRIVATE uv_a)
if(MSVC)
  target_compile_options(zeo-dev PRIVATE /utf-8 /fp:strict)
else()
  target_compile_options(zeo-dev PRIVATE -ffp-contract=off -frounding-math -fexcess-precision=standard)
endif()
