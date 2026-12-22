cmake_minimum_required(VERSION 3.21)
include("${CMAKE_CURRENT_LIST_DIR}/windows-hosted-path.cmake")

if(DEFINED ZEO_PROBE_PATH)
  check_windows_hosted_path("${ZEO_PROBE_PATH}")
  return()
endif()
if(NOT DEFINED ZEO_TEST_WORK OR EXISTS "${ZEO_TEST_WORK}")
  message(FATAL_ERROR "Set ZEO_TEST_WORK to a fresh directory")
endif()
cmake_path(ABSOLUTE_PATH ZEO_TEST_WORK NORMALIZE)

file(MAKE_DIRECTORY "${ZEO_TEST_WORK}/native")
foreach(name ar.exe cl.exe cmake.exe cvtres.exe link.exe lib.exe mspdbsrv.exe
    mt.exe ninja.exe rc.exe lua54.dll python313.dll rustc.pdb vctip.exe.config)
  file(TOUCH "${ZEO_TEST_WORK}/native/${name}")
endforeach()
check_windows_hosted_path("${ZEO_TEST_WORK}/native")

foreach(name python.exe Python3.12.EXE python3.13t.exe python_d.exe pythonw_d.exe
    pythonw3.12.exe pythonw3.12_d.exe python3.14-arm64.exe pymanager.exe pypy3w.exe
    py.cmd pyw.exe lua5.4.exe lua.5.4.exe lua-5.4.exe luac54.exe luajit.exe
    luajit-2.1.exe luajit-2.1.0-beta3.exe rustc.exe rustdoc.exe rust-analyzer.exe
    cargo.bat clippy-driver.exe rls.exe zeo.exe zeo-dev.exe zeo-publish.exe vctip.exe)
  set(directory "${ZEO_TEST_WORK}/${name}-adjacent")
  file(MAKE_DIRECTORY "${directory}")
  file(TOUCH "${directory}/ninja.exe" "${directory}/${name}")
  execute_process(COMMAND "${CMAKE_COMMAND}" "-DZEO_PROBE_PATH=${directory}" -P "${CMAKE_CURRENT_LIST_FILE}"
    RESULT_VARIABLE status ERROR_VARIABLE error)
  if(status STREQUAL "0" OR NOT error MATCHES "Unexpected tool on hosted Windows PATH")
    message(FATAL_ERROR "PATH control accepted ${name}: ${status}\n${error}")
  endif()
endforeach()
