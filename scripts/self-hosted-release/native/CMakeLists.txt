cmake_minimum_required(VERSION 3.20)
project(zeo_current LANGUAGES C)

include("${ZEO_FROZEN_RECIPE}/snapshot-inputs.cmake")
get_filename_component(bundle "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
file(READ "${bundle}/distribution.json" distribution)
string(JSON count LENGTH "${distribution}" native_sources)
math(EXPR last "${count} - 1")
add_executable(zeo-dev)
add_executable(zeo-publish publish.c)
set_target_properties(zeo-publish PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED ON
  MSVC_RUNTIME_LIBRARY MultiThreaded RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
foreach(i RANGE "${last}")
  string(JSON source GET "${distribution}" native_sources "${i}")
  target_sources(zeo-dev PRIVATE "${bundle}/${source}")
endforeach()
file(GLOB units "${ZEO_GENERATED_DIR}/*.c")
target_sources(zeo-dev PRIVATE ${units})

if(NOT CMAKE_SYSTEM_NAME STREQUAL ZEO_SYSTEM OR
   (WIN32 AND NOT CMAKE_C_COMPILER_ID STREQUAL "MSVC") OR
   (NOT WIN32 AND NOT CMAKE_C_COMPILER_ID MATCHES "^(GNU|Clang|AppleClang)$"))
  message(FATAL_ERROR "Expected the native C toolchain for ${ZEO_HOST}")
endif()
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
set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)
add_subdirectory("${ZEO_UV_SOURCE}" libuv)

set_target_properties(zeo-dev PROPERTIES C_STANDARD 17 C_STANDARD_REQUIRED ON
  MSVC_RUNTIME_LIBRARY MultiThreaded RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
target_include_directories(zeo-dev PRIVATE "${bundle}/compiler/src/native" "${bundle}/runtime")
target_link_libraries(zeo-dev PRIVATE uv_a)
if(APPLE)
  target_compile_definitions(zeo-dev PRIVATE _DARWIN_C_SOURCE)
endif()
if(MSVC)
  target_compile_options(zeo-dev PRIVATE /utf-8 /fp:strict)
  target_link_options(zeo-dev PRIVATE /STACK:8388608)
else()
  target_compile_options(zeo-dev PRIVATE -ffp-contract=off -frounding-math -fexcess-precision=standard)
endif()

install(TARGETS zeo-dev RUNTIME DESTINATION bin)
install(PROGRAMS "$<TARGET_FILE:zeo-dev>" DESTINATION bin RENAME "zeo-lsp${CMAKE_EXECUTABLE_SUFFIX}")
install(DIRECTORY "${bundle}/compiler" "${bundle}/runtime" "${bundle}/verification"
  DESTINATION share/zeo/source)
install(FILES "${bundle}/assets/wasi-wit-0.3.0.tar.gz" "${bundle}/assets/wasi-wit-0.3.1.tar.gz"
  DESTINATION share/zeo/source/assets)
install(DIRECTORY "${bundle}/packages" DESTINATION share/zeo)
install(FILES "${bundle}/distribution.json" DESTINATION share/zeo)
install(FILES "${ZEO_UV_SOURCE}/LICENSE" "${ZEO_UV_SOURCE}/LICENSE-extra" "${ZEO_UV_SOURCE}/LICENSE-docs"
  DESTINATION share/zeo/licenses/libuv)
