#!/bin/sh
set -eu
tests=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
cd "$work"
clang --target=x86_64-pc-windows-msvc -std=c++17 -O2 -gcodeview -gcolumn-info -fcxx-exceptions -fexceptions \
    -fdebug-compilation-dir=/fixture -c "$tests/fixture-pdb.cpp" -o fixture.obj
lld-link /nologo /debug /entry:entry /subsystem:console /nodefaultlib /pdbaltpath:fixture.pdb fixture.obj
cp fixture.pdb "$tests/fixture.pdb"
