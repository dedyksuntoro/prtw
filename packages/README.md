# Example packages

This directory contains package sources used by the build and the tests.
`scripts/build.sh` packs `hello/` into the initramfs with the freshly built
`prtw-pkg`, so a running system can install it without network access.

Layout of a source package:

```text
packages/<name>/
  manifest        name=, version=, description=
  files/          payload; installed below /usr/local
```

Create an archive with:

```sh
prtw-pkg pack packages/hello -o hello-1.0.0.prtwpkg
```

The example `hello` payload is a shell script, so running it inside PRTW needs
BusyBox's `/bin/sh` (`make busybox`). This is a property of the example, not of
`prtw-pkg`: a package may contain any static executable.
