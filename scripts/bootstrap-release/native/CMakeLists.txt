cmake_minimum_required(VERSION 3.20)
project(zeo_snapshot_release LANGUAGES C)
include("${CMAKE_CURRENT_LIST_DIR}/../verify.cmake")

get_filename_component(out "${CMAKE_BINARY_DIR}" DIRECTORY)
set(snapshot "${out}/snapshot")
file(STRINGS "${out}/host.txt" host LIMIT_COUNT 1)
verify_snapshot("${snapshot}" "${host}" record)
verify_libuv("${out}" "${record}" ZEO_UV_SOURCE)
include("${snapshot}/snapshot-inputs.cmake")

set(ZEO_GENERATED_DIR "${snapshot}/c")
if(ZEO_STAGE STREQUAL "1")
  set(ZEO_GENERATED_DIR "${out}/stage1-c")
  file(GLOB generated RELATIVE "${ZEO_GENERATED_DIR}" "${ZEO_GENERATED_DIR}/*")
  set(expected ${ZEO_UNITS} zeo_program.h)
  list(SORT generated)
  list(SORT expected)
  if(NOT generated STREQUAL expected)
    message(FATAL_ERROR "Stage 1 emitted a different C file set")
  endif()
endif()

# The authenticated recipe owns the compiler flags, native unit list and libuv target.
add_subdirectory("${snapshot}" snapshot)

if(ZEO_BUILD_DRIVER)
  set(driver_dir "${out}/driver-c")
  file(GLOB driver_units "${driver_dir}/*.c")
  list(TRANSFORM ZEO_NATIVE_SOURCES PREPEND "${snapshot}/")
  add_executable(bootstrap-driver ${driver_units} ${ZEO_NATIVE_SOURCES})
  set_target_properties(bootstrap-driver PROPERTIES
    C_STANDARD 17 C_STANDARD_REQUIRED ON MSVC_RUNTIME_LIBRARY MultiThreaded
    RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
  target_include_directories(bootstrap-driver PRIVATE "$<TARGET_PROPERTY:zeo-dev,INCLUDE_DIRECTORIES>")
  target_compile_options(bootstrap-driver PRIVATE "$<TARGET_PROPERTY:zeo-dev,COMPILE_OPTIONS>")
  target_link_libraries(bootstrap-driver PRIVATE uv_a)
endif()

if(ZEO_STAGE STREQUAL "1")
  install(TARGETS zeo-dev RUNTIME DESTINATION bin COMPONENT ZeoSnapshot)
  install(DIRECTORY "${snapshot}/source" "${snapshot}/upstream" "${snapshot}/packages"
    DESTINATION share/zeo COMPONENT ZeoSnapshot)
  string(JSON uv_archive GET "${record}" dependencies libuv archive)
  install(FILES "${snapshot}/snapshot.json" "${snapshot}/${uv_archive}" "${out}/build-receipt.txt"
    DESTINATION share/zeo COMPONENT ZeoSnapshot)
  install(FILES "${ZEO_UV_SOURCE}/LICENSE" "${ZEO_UV_SOURCE}/LICENSE-extra" "${ZEO_UV_SOURCE}/LICENSE-docs"
    DESTINATION share/zeo/licenses/libuv COMPONENT ZeoSnapshot)
endif()
