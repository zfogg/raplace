CMAKE_UTILS_DEFAULT_BUILD_TYPE := Release
include deps/cmake-utils/make/cmake.mk

.PHONY: help

help:
	@echo 'Targets: all build configure reconfigure test install uninstall clean distclean rebuild help'
	@echo 'Options: DEBUG=$(DEBUG) RELEASE=$(RELEASE) BUILD_TYPE=$(BUILD_TYPE) BUILD_DIR=$(BUILD_DIR) PREFIX=$(PREFIX) DESTDIR=$(DESTDIR) JOBS=$(JOBS) CMAKE_ARGS=...'
