cmake_minimum_required(VERSION 3.20)
project(zeo_snapshot_release LANGUAGES C)

get_filename_component(out "${CMAKE_BINARY_DIR}" DIRECTORY)
set(snapshot "${out}/snapshot")
include("${snapshot}/snapshot-inputs.cmake")

set(ZEO_GENERATED_DIR "${snapshot}/c")
if(ZEO_STAGE STREQUAL "1")
  set(ZEO_GENERATED_DIR "${out}/stage1-c")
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
  install(FILES "${snapshot}/snapshot.json" "${snapshot}/${ZEO_UV_ARCHIVE}" "${out}/build-receipt.txt"
    DESTINATION share/zeo COMPONENT ZeoSnapshot)
  install(FILES "${ZEO_UV_SOURCE}/LICENSE" "${ZEO_UV_SOURCE}/LICENSE-extra" "${ZEO_UV_SOURCE}/LICENSE-docs"
    DESTINATION share/zeo/licenses/libuv COMPONENT ZeoSnapshot)
endif()
