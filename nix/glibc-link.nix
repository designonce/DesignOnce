# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# The C library that the Buck toolchain (llvmStdenv.nix with `linkGlibc`) compiles and links
# against: an older glibc's headers, startup files and linker inputs. A binary built with it needs
# no glibc newer than `oldGlibc`, so it runs on the Linux distributions that have that version.
#
# Binaries still run with this nixpkgs' glibc, which provides every older symbol version: they name
# its dynamic linker (llvmStdenv.nix), which finds libc.so.6 in its own folder. The libraries in
# lib/ are linker scripts and links to `oldGlibc`'s files, with no libc.so.6 beside them, so the
# RUNPATH that the linker wrapper adds for this folder never loads `oldGlibc` itself.
{
  lib,
  runCommand,
  linuxHeaders,
  oldGlibc,
}:
runCommand "glibc-link-${oldGlibc.version}" {
  passthru = {inherit (oldGlibc) version;};
} ''
  mkdir -p $out/include $out/lib

  # oldGlibc's own headers. Its Linux header folders are links to an old linuxHeaders: use this
  # nixpkgs' instead, apart from any folder glibc has its own of (scsi).
  for f in ${lib.getDev oldGlibc}/include/*; do
    [ -L "$f" ] || ln -s "$f" $out/include/
  done
  for f in ${linuxHeaders}/include/*; do
    [ -e "$out/include/$(basename "$f")" ] || ln -s "$f" $out/include/
  done

  # Startup files, and the libraries `-lc`, `-lm`, `-lpthread` etc. find. libc.so and libm.so are
  # linker scripts naming oldGlibc's files by absolute path. Not libcrypt: this nixpkgs has
  # libxcrypt's instead.
  for f in crt1.o crti.o crtn.o gcrt1.o grcrt1.o Mcrt1.o rcrt1.o Scrt1.o libc_nonshared.a \
    libc.so libm.so libmvec.so libpthread.so libdl.so librt.so libutil.so libanl.so libresolv.so; do
    if [ -e ${oldGlibc}/lib/$f ]; then
      ln -s ${oldGlibc}/lib/$f $out/lib/$f
    fi
  done
''
