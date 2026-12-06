include_guard(GLOBAL)

# raplace_prepare_host(<result> [EXECUTABLE <path>] [PACKAGE_DIR <dir>]
#   [TARGET_DIR <dir>])
#
# Resolve a prebuilt host executable or build Raplace from its Cargo source.
# In script mode there is no configure-time dependency tracking.
function(raplace_prepare_host result)
  cmake_parse_arguments(PARSE_ARGV 1 HOST "" "EXECUTABLE;PACKAGE_DIR;TARGET_DIR" "")
  if(HOST_UNPARSED_ARGUMENTS OR HOST_KEYWORDS_MISSING_VALUES)
    message(FATAL_ERROR "Invalid arguments for raplace_prepare_host")
  endif()
  if(NOT HOST_EXECUTABLE)
    set(HOST_EXECUTABLE "${RAPLACE_EXECUTABLE}")
  endif()
  if(HOST_EXECUTABLE)
    set("${result}" "${HOST_EXECUTABLE}" PARENT_SCOPE)
    return()
  endif()
  if(NOT HOST_PACKAGE_DIR)
    find_program(RAPLACE_HOST_PROGRAM NAMES raplace REQUIRED NO_CMAKE_FIND_ROOT_PATH)
    set("${result}" "${RAPLACE_HOST_PROGRAM}" PARENT_SCOPE)
    return()
  endif()
  cmake_path(ABSOLUTE_PATH HOST_PACKAGE_DIR NORMALIZE)
  set(manifest "${HOST_PACKAGE_DIR}/Cargo.toml")
  if(NOT EXISTS "${manifest}")
    message(FATAL_ERROR "Raplace Cargo manifest not found at ${manifest}")
  endif()
  if(NOT HOST_TARGET_DIR)
    set(HOST_TARGET_DIR "${CMAKE_BINARY_DIR}/raplace/cargo")
  endif()
  cmake_path(ABSOLUTE_PATH HOST_TARGET_DIR BASE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}" NORMALIZE)
  find_program(RAPLACE_CARGO_EXECUTABLE NAMES cargo REQUIRED NO_CMAKE_FIND_ROOT_PATH)
  execute_process(
    COMMAND "${RAPLACE_CARGO_EXECUTABLE}" build --release --locked
      --manifest-path "${manifest}" --target-dir "${HOST_TARGET_DIR}"
    COMMAND_ERROR_IS_FATAL ANY)
  set(binary "${HOST_TARGET_DIR}/release/raplace")
  if(CMAKE_HOST_WIN32)
    string(APPEND binary ".exe")
  endif()
  if(NOT CMAKE_SCRIPT_MODE_FILE)
    file(GLOB_RECURSE sources CONFIGURE_DEPENDS "${HOST_PACKAGE_DIR}/src/*.rs")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
      "${manifest}" "${HOST_PACKAGE_DIR}/Cargo.lock" "${CMAKE_CURRENT_FUNCTION_LIST_FILE}" ${sources})
  endif()
  set("${result}" "${binary}" PARENT_SCOPE)
endfunction()

function(_raplace_command result)
  if(NOT RAP_EXECUTABLE)
    raplace_prepare_host(RAP_EXECUTABLE)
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
  set("${result}" "${command}" PARENT_SCOPE)
  set("${result}_OUTPUT_DIR" "${RAP_OUTPUT_DIR}" PARENT_SCOPE)
endfunction()

# Render immediately with the same options as raplace_add_target, excluding
# its target name, ALL, and OUTPUTS. Also works with cmake -P.
function(raplace_render)
  cmake_parse_arguments(PARSE_ARGV 0 RAP "" "EXECUTABLE;SOURCE_DIR;OUTPUT_DIR;CACHE_DIR;CONFIG;CONFIG_FILE;CONFIG_DIR;ENCODING" "ENV")
  if(RAP_UNPARSED_ARGUMENTS OR RAP_KEYWORDS_MISSING_VALUES)
    message(FATAL_ERROR "Invalid arguments for raplace_render")
  endif()
  _raplace_command(command)
  execute_process(COMMAND ${command} COMMAND_ERROR_IS_FATAL ANY)
endfunction()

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
  _raplace_command(command)
  execute_process(COMMAND ${command} COMMAND_ERROR_IS_FATAL ANY)

  set(byproducts)
  foreach(output IN LISTS RAP_OUTPUTS)
    cmake_path(ABSOLUTE_PATH output BASE_DIRECTORY "${command_OUTPUT_DIR}" NORMALIZE)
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

# Publish selected rendered files into a source tree or check their freshness.
# FILES are relative paths within both directories. CHECK accepts differing EOLs.
function(raplace_publish_snapshots)
  cmake_parse_arguments(PARSE_ARGV 0 SNAP "CHECK" "GENERATED_DIR;DESTINATION_DIR" "FILES")
  if(SNAP_UNPARSED_ARGUMENTS OR SNAP_KEYWORDS_MISSING_VALUES
      OR NOT SNAP_GENERATED_DIR OR NOT SNAP_DESTINATION_DIR)
    message(FATAL_ERROR "raplace_publish_snapshots requires GENERATED_DIR and DESTINATION_DIR")
  endif()
  foreach(path IN LISTS SNAP_FILES)
    set(generated "${SNAP_GENERATED_DIR}/${path}")
    set(destination "${SNAP_DESTINATION_DIR}/${path}")
    if(SNAP_CHECK)
      execute_process(
        COMMAND "${CMAKE_COMMAND}" -E compare_files --ignore-eol "${generated}" "${destination}"
        RESULT_VARIABLE different)
      if(different)
        message(SEND_ERROR "Stale generated file ${destination}. Regenerate its snapshot.")
      endif()
    else()
      get_filename_component(directory "${destination}" DIRECTORY)
      file(MAKE_DIRECTORY "${directory}")
      file(COPY_FILE "${generated}" "${destination}" ONLY_IF_DIFFERENT)
    endif()
  endforeach()
endfunction()
