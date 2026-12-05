# Contributing to PRTW

PRTW is a small project with a deliberately narrow scope: a Linux kernel plus a
Rust userspace, packaged as an initramfs. Contributions that keep it small and
readable are welcome.

## Before you start

- Every OS-facing string must be in English, including boot messages, shell
  help, warnings, and documentation.
- Do not add external crates without discussing it first. The userspace is built
  with `std` only so the image stays self-contained and easy to audit.
- Keep the kernel provided by Alpine; PRTW is not a kernel fork.

## Build and test

Requirements are listed in [README.md](README.md). The short version:

```bash
make run    # build and boot in QEMU
make check  # the same checks CI runs
```

`make check` runs:

```text
cargo fmt --check
cargo clippy --release -- -D warnings
cargo test --release
bash -n scripts/*.sh
```

For changes to packages or storage, also boot with a fresh disk and test the
flow manually:

```bash
make reset-disk
make run
```

Then, inside PRTW:

```text
prtw-pkg install /usr/share/prtw-pkg/hello-1.0.0.prtwpkg
hello
prtw-pkg remove hello
```

For ISO changes, run `make iso && make run-iso`.

## What not to commit

`target/`, `build/`, `kernel/`, and `disk/` are generated. They are already in
`.gitignore`; do not force-add them. The downloaded kernel package is large and
is fetched from Alpine on demand.

## Pull requests

- Keep commits focused and use an imperative subject line.
- Describe what changed and how it was tested.
- Mention any user-visible change to `/etc`, the shell, networking, storage, or
  the package format.
- Package-format changes must update the README and keep old archives readable,
  or clearly document the break.

## License

By contributing, you agree that your changes are licensed under the MIT license
in [LICENSE](LICENSE).
