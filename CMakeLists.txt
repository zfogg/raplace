cmake_minimum_required(VERSION 3.24)
project(raplace VERSION 0.2.1 LANGUAGES NONE)

include(GNUInstallDirs)
include(CTest)

find_program(RAPLACE_CARGO_EXECUTABLE NAMES cargo REQUIRED NO_CMAKE_FIND_ROOT_PATH)

set(RAPLACE_CARGO_TARGET_DIR "${CMAKE_CURRENT_BINARY_DIR}/cargo" CACHE PATH
  "Cargo target directory for Raplace builds")

set(_raplace_cargo_env)
if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/deps/cmake-utils/build_system/HostLinker.cmake")
  include("${CMAKE_CURRENT_SOURCE_DIR}/deps/cmake-utils/build_system/HostLinker.cmake")
  cmake_utils_host_cargo_linker_env(
    _raplace_cargo_linker_var _raplace_cargo_linker_val
    _raplace_cargo_rustflags_var _raplace_cargo_rustflags_arg)
  if(_raplace_cargo_linker_var AND NOT DEFINED ENV{${_raplace_cargo_linker_var}})
    list(APPEND _raplace_cargo_env "${_raplace_cargo_linker_var}=${_raplace_cargo_linker_val}")
  endif()
  if(_raplace_cargo_rustflags_var
     AND NOT DEFINED ENV{${_raplace_cargo_rustflags_var}}
     AND NOT DEFINED ENV{RUSTFLAGS})
    list(APPEND _raplace_cargo_env "${_raplace_cargo_rustflags_var}=${_raplace_cargo_rustflags_arg}")
  endif()
endif()

if(_raplace_cargo_env)
  set(_raplace_cargo_prefix "${CMAKE_COMMAND}" -E env ${_raplace_cargo_env})
else()
  set(_raplace_cargo_prefix)
endif()

set(_raplace_exe_suffix "")
if(CMAKE_HOST_WIN32)
  set(_raplace_exe_suffix ".exe")
endif()

get_property(_raplace_is_multi_config GLOBAL PROPERTY GENERATOR_IS_MULTI_CONFIG)
if(_raplace_is_multi_config)
  set(_raplace_cargo_profile "$<IF:$<CONFIG:Debug>,debug,release>")
  set(_raplace_cargo_profile_flag "$<$<NOT:$<CONFIG:Debug>>:--release>")
else()
  if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    set(_raplace_cargo_profile "debug")
    set(_raplace_cargo_profile_flag)
  else()
    set(_raplace_cargo_profile "release")
    set(_raplace_cargo_profile_flag "--release")
  endif()
endif()

set(_raplace_binary
  "${RAPLACE_CARGO_TARGET_DIR}/${_raplace_cargo_profile}/raplace${_raplace_exe_suffix}")

add_custom_target(raplace ALL
  COMMAND ${_raplace_cargo_prefix} "${RAPLACE_CARGO_EXECUTABLE}" build --locked
    ${_raplace_cargo_profile_flag}
    --manifest-path "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml"
    --target-dir "${RAPLACE_CARGO_TARGET_DIR}"
  WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
  BYPRODUCTS "${_raplace_binary}"
  COMMENT "Building raplace (${_raplace_cargo_profile})"
  COMMAND_EXPAND_LISTS
  USES_TERMINAL
  VERBATIM)

if(BUILD_TESTING)
  add_test(NAME raplace-cargo-test
    COMMAND ${_raplace_cargo_prefix} "${RAPLACE_CARGO_EXECUTABLE}" test --locked
      ${_raplace_cargo_profile_flag}
      --manifest-path "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml"
      --target-dir "${RAPLACE_CARGO_TARGET_DIR}"
    WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
    COMMAND_EXPAND_LISTS)
endif()

install(PROGRAMS "${_raplace_binary}"
  DESTINATION "${CMAKE_INSTALL_BINDIR}")
install(FILES "${CMAKE_CURRENT_SOURCE_DIR}/cmake/Raplace.cmake"
  DESTINATION "${CMAKE_INSTALL_DATADIR}/cmake/raplace")
