#!/bin/sh
# Builds the symbols of a program for macOS and of one for Linux from `shop.c`.
# Needs clang, lld and the dsymutil of LLVM.
set -eu
cd "$(dirname "$0")"
PATH="$PATH:$(ls -d /usr/lib/llvm*/bin | tail -1)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
flags="-g -O1 -ffile-prefix-map=$PWD=/src/shop"
clang -target arm64-apple-macos11 $flags -c "$PWD/shop.c" -o "$work/shop.o"
ld64.lld -arch arm64 -platform_version macos 11 11 -dylib -install_name shop -o "$work/shop" "$work/shop.o"
dsymutil -o "$work/shop.dSYM" "$work/shop"
cp "$work/shop.dSYM/Contents/Resources/DWARF/shop" shop.macho
clang -target x86_64-linux-gnu $flags -fPIC -shared -nostdlib -fuse-ld=lld -Wl,--build-id=sha1 "$PWD/shop.c" -o shop.elf
llvm-objcopy --only-keep-debug shop.elf
