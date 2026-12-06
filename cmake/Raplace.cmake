include_guard(GLOBAL)

# raplace_add_target(<name> [ALL] [EXECUTABLE <path>] [SOURCE_DIR <dir>]
#   [OUTPUT_DIR <dir>] [CACHE_DIR <dir>] [CONFIG_FILE <path>]
#   [CONFIG_DIR <dir>] [ENCODING <utf8|ascii|binary>] [ENV <path>...]
#   [OUTPUTS <file>...])
#
# OUTPUTS are relative to OUTPUT_DIR unless absolute. Declare the files consumed
# by the generator, then add_dependencies(consumer <name>).
function(raplace_add_target name)
  cmake_parse_arguments(PARSE_ARGV 1 RAP "ALL" "EXECUTABLE;SOURCE_DIR;OUTPUT_DIR;CACHE_DIR;CONFIG;CONFIG_FILE;CONFIG_DIR;ENCODING" "ENV;OUTPUTS")
  if(RAP_UNPARSED_ARGUMENTS OR RAP_KEYWORDS_MISSING_VALUES)
    message(FATAL_ERROR "Invalid arguments for raplace_add_target(${name})")
  endif()
  if(NOT RAP_EXECUTABLE)
    find_program(RAP_EXECUTABLE NAMES raplace REQUIRED NO_CMAKE_FIND_ROOT_PATH)
  endif()
  if(NOT RAP_SOURCE_DIR)
    set(RAP_SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}")
  endif()
  if(NOT RAP_OUTPUT_DIR)
    set(RAP_OUTPUT_DIR "${CMAKE_CURRENT_BINARY_DIR}/generated")
  endif()
  if(NOT RAP_CACHE_DIR)
    set(RAP_CACHE_DIR "${CMAKE_BINARY_DIR}/raplace")
  endif()
  if(RAP_CONFIG AND RAP_CONFIG_FILE)
    message(FATAL_ERROR "Use only one of CONFIG and CONFIG_FILE")
  endif()

  cmake_path(ABSOLUTE_PATH RAP_SOURCE_DIR BASE_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}" NORMALIZE)
  cmake_path(ABSOLUTE_PATH RAP_OUTPUT_DIR BASE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}" NORMALIZE)
  cmake_path(ABSOLUTE_PATH RAP_CACHE_DIR BASE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}" NORMALIZE)
  set(command "${RAP_EXECUTABLE}" render --root "${RAP_SOURCE_DIR}"
      --output "${RAP_OUTPUT_DIR}" --cache "${RAP_CACHE_DIR}")
  if(RAP_CONFIG)
    list(APPEND command --config "${RAP_CONFIG}")
  elseif(RAP_CONFIG_FILE)
    list(APPEND command --config-file "${RAP_CONFIG_FILE}")
  endif()
  if(RAP_CONFIG_DIR)
    list(APPEND command --config-dir "${RAP_CONFIG_DIR}")
  endif()
  if(RAP_ENCODING)
    list(APPEND command "--encoding=${RAP_ENCODING}")
  endif()
  foreach(layer IN LISTS RAP_ENV)
    list(APPEND command --env "${layer}")
  endforeach()
  execute_process(COMMAND ${command} COMMAND_ERROR_IS_FATAL ANY)

  set(byproducts)
  foreach(output IN LISTS RAP_OUTPUTS)
    cmake_path(ABSOLUTE_PATH output BASE_DIRECTORY "${RAP_OUTPUT_DIR}" NORMALIZE)
    list(APPEND byproducts "${output}")
  endforeach()
  set(all)
  if(RAP_ALL)
    set(all ALL)
  endif()
  add_custom_target("${name}" ${all}
    COMMAND ${command}
    BYPRODUCTS ${byproducts}
    COMMENT "Updating Raplace templates"
    USES_TERMINAL
    VERBATIM)
endfunction()
