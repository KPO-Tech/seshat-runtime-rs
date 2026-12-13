# Which shell runs a recipe, and which tools it finds.
#
# On Windows (PowerShell, cmd or Git Bash) GNU Make does not find Git's sh.exe by itself, and it runs "simple" recipe lines
# without a shell, by CreateProcess, so the coreutils the recipes use (mkdir, rm, find, du, printf, awk...) have to be on
# PATH as well. Git's usr/bin (not bin, which only has sh.exe and bash.exe) ships them all. Both are set here from a bare
# "Git for Windows installed" state. Elsewhere this file does nothing.

ifeq ($(OS),Windows_NT)
  ifneq ($(wildcard C:/Program\ Files/Git/bin/sh.exe),)
    GIT_ROOT_WIN := C:/Program Files/Git
  else ifneq ($(wildcard C:/Program\ Files\ (x86)/Git/bin/sh.exe),)
    GIT_ROOT_WIN := C:/Program Files (x86)/Git
  else ifneq ($(wildcard $(subst \,/,$(LOCALAPPDATA))/Programs/Git/bin/sh.exe),)
    GIT_ROOT_WIN := $(subst \,/,$(LOCALAPPDATA))/Programs/Git
  endif
  ifneq ($(GIT_ROOT_WIN),)
    SHELL := $(GIT_ROOT_WIN)/bin/sh.exe
    .SHELLFLAGS := -c
    BASH := $(GIT_ROOT_WIN)/bin/bash.exe
    export PATH := $(GIT_ROOT_WIN)/usr/bin;$(PATH)
  endif
endif
BASH ?= bash

# Process ids that survive Ctrl+C. Under Git's sh a background program has two ids: the MSYS one ($!), which kill understands
# only while the shell lives, and the Windows one, which taskkill needs. The pid files hold the Windows id (the MSYS one
# elsewhere), and the program is stopped with its children (/T).
#   PID_OF  : the id to store for the background job $!
#   STOP_PID: stops the program whose id is in the file given as argument
PID_OF   = $$(if command -v taskkill >/dev/null 2>&1; then ps -p $$! 2>/dev/null | awk 'NR==2{print $$4}'; else echo $$!; fi)
STOP_PID = if command -v taskkill >/dev/null 2>&1; then taskkill //F //T //PID "$$(cat $(1))" >/dev/null 2>&1; else kill "$$(cat $(1))" 2>/dev/null; fi

# The suffix of a program on this system.
EXE := $(if $(filter Windows_NT,$(OS)),.exe,)
