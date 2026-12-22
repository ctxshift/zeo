cmake_minimum_required(VERSION 3.21)

if(DEFINED TRACE_INPUT)
  set(allowed /tools/cmake /tools/cc)
  set(image_regex "^$")
  include("${CMAKE_CURRENT_LIST_DIR}/linux-trace.cmake")
  check_linux_trace("${TRACE_INPUT}" "${TRACE_INPUT}.exec.txt" 0 /tools/cmake rejected)
  if(NOT rejected STREQUAL TRACE_REJECTED)
    message(FATAL_ERROR "Unexpected audit classification: ${rejected}")
  endif()
  return()
endif()

if(NOT DEFINED ZEO_TRACE_TEST_WORK OR EXISTS "${ZEO_TRACE_TEST_WORK}")
  message(FATAL_ERROR "Set -DZEO_TRACE_TEST_WORK to a fresh directory")
endif()
file(MAKE_DIRECTORY "${ZEO_TRACE_TEST_WORK}")
set(start [=[42  execve("/tools/cmake", ["cmake"], 0x01) = 0
]=])
set(end [=[42  +++ exited with 0 +++
]=])
set(unfinished [=[43  execve("/tools/cc", ["cc"], 0x01 <unfinished ...>
]=])
set(resumed [=[43  <... execve resumed>) = 0
]=])

function(trace_case name body expect_exit expect_message rejected)
  set(trace "${ZEO_TRACE_TEST_WORK}/${name}.trace")
  file(WRITE "${trace}" "${body}")
  execute_process(COMMAND "${CMAKE_COMMAND}" "-DTRACE_INPUT=${trace}" "-DTRACE_REJECTED=${rejected}"
    -P "${CMAKE_CURRENT_LIST_FILE}" RESULT_VARIABLE status
    OUTPUT_FILE "${trace}.stdout" ERROR_FILE "${trace}.stderr")
  file(READ "${trace}.stderr" text)
  if(NOT status STREQUAL expect_exit OR NOT text MATCHES "${expect_message}")
    message(FATAL_ERROR "Trace control ${name} failed (${status}): ${text}")
  endif()
endfunction()

trace_case(paired "${start}${unfinished}44  execve(\"/tools/cc\", [\"cc\"], 0x01) = 0\n${resumed}${end}"
  0 "^$" FALSE)
trace_case(interpreter "${start}43  execve(\"/absent/python3\", [\"python3\"], 0x01) = -1 ENOENT (No such file)\n${end}"
  0 "^$" TRUE)
trace_case(empty "" 1 "Incomplete process trace" FALSE)
trace_case(truncated "${start}${unfinished}${resumed}" 1 "Incomplete process trace" FALSE)
trace_case(dangling "${start}${unfinished}${end}" 1 "Incomplete process trace" FALSE)
trace_case(unpaired "${start}${resumed}${end}" 1 "Unpaired execve" FALSE)
trace_case(exit-mismatch "${start}42  +++ exited with 1 +++\n" 1 "Incomplete process trace" FALSE)
