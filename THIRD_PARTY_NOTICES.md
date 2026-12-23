# Third-Party Notices

## libmpv

AirMedia Player plays media through **libmpv**, shipped as `libmpv-2.dll` on Windows.

- License: GNU LGPL v2.1 or later
- Project: https://mpv.io
- Source code: https://github.com/mpv-player/mpv
- Binary build: LGPL build from https://github.com/zhongfly/mpv-winbuild, release `2026-12-19-af46702b05`
  (`mpv-dev-lgpl-x86_64-20261219-git-af46702b05.7z`)

libmpv is loaded dynamically at runtime and is not statically linked into
`airmedia.exe`. You may replace `libmpv-2.dll` in the installation folder with
your own compatible build of libmpv.
