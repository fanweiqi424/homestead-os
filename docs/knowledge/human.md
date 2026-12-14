# Human profile dependency and integration plan

Planning only. Keep Core, Pilot, security and recovery independent of a
graphical session. Use a separate Buildroot output and signed optional
profile only after authorization. The [catalogue](upstream-catalogue.md)
identifies candidates. The two local Buildroot 2025.02.20 source trees
give the following recipe inventory on 2026-12-14 NZDT.

| Order | Local facts and decision |
| --- | --- |
| Seat and login | D-Bus 1.14.10 is enabled. Enable systemd 256.17 logind and Linux-PAM 1.6.1 in Human. Start with a real unprivileged local login. Use seatd 0.9.1's libseat logind backend. Check session ownership, VT switching and device release. No greeter or lock until an authenticated one is qualified. |
| Display | Test virtio DRM and evdev with libdrm 2.4.124, libinput 1.27.0, libxkbcommon 1.9.2, Wayland 1.23.1 and protocols 1.39. Prefer the existing Weston 14.0.1 DRM desktop shell with pixman 0.44.2 for the first VM. Its local Config.in also selects Cairo 1.18.4 with PNG, libpng 1.6.59, libdisplay-info 0.2.0 and xkeyboard-config 2.38. Keep Xwayland, other backends and network services off. Verify modesetting and software rendering before adding Mesa 24.0.9. |
| First usable client | Foot 1.16.2 with fcft 3.1.8, fontconfig 2.16.0, FreeType 2.13.3, tllist 1.1.0, utf8proc 2.9.0 and a limited DejaVu 2.37 font set. Validate keyboard layout, launch, clipboard isolation and file permissions. |
| Desktop integration | wlroots 0.18.2 exists, but Labwc, LXQt, PCManFM-Qt, libfm-qt, QTerminal, Swaylock, SDDM and greetd recipes are absent. PCManFM is a different package. Evaluate one compatible Labwc and Qt 6.8.5 Wayland closure in BR2_EXTERNAL before replacing Weston. Qt6Wayland requires Qt GL support. Check Mesa EGL, GBM, GLES, matching Qt host tools, licenses and ABI. Qualify an authenticated lock, then panel, launcher, file manager, settings and notifications. Avoid duplicate compositors, toolkit stacks and terminals. |

Inventory fingerprint for both trees is
`b9044b5dafbd422305d8b2bb092e5a36c8a33f5b5056be5e87458d4434e9180c`.
From each source root, take the 3,274 paths relative to `package` for
recursive `*.mk` files whose stem equals their parent directory name.
Sort by path, append LF after each and SHA-256 the UTF-8 list. Versions
come from those recipes, including the shared Qt version. Kernel options
DRM_VIRTIO_GPU, VIRTIO_INPUT and INPUT_EVDEV are built in. Session and
graphics support still need configuration and runtime tests.

Rechecked both trees at Core input `7130d3a8`. The Core configuration
enables systemd, systemd-provided udev and D-Bus. PAM, logind, seatd, Weston, libdrm,
Wayland, libinput, libxkbcommon, Mesa, Foot and Qt6 are off. In Human,
`package/seatd/seatd.mk` selects the systemd libseat backend with
`BR2_PACKAGE_SYSTEMD_LOGIND=y`. Avoid a competing seat daemon. Check
`package/weston/Config.in`, `package/foot/Config.in` and
`package/qt6/qt6wayland/Config.in` against the resulting dependency graph.

Before acquisition, inspect Config.in, dependency graphs, source hashes,
licenses and redistribution terms with Buildroot legal-info and manual
review. Pin any external recipe and its dependencies. Validate login,
lock, logout, launch, file operations, offline use, broker denials,
Covenant removal and rollback on disposable media. Measure size, build
storage, latency, idle CPU and RAM against the same Core revision.
Use the [measured Core reference](benchmarks.md) of 95.89 MiB installed,
191.39 MiB median idle memory and 2.235 s median to multi-user. Record
time to usable login and desktop separately. Export Human only after
passing its own checks.

## Conservative storage consolidation

The non-root builder reported 663.6 GiB free at resume. A read-only
`du -sx -B1` before final SDK packaging measured these allocated sizes
within `/workspace`. Shared hard links count once across the list.

| Store | GiB | Dependency |
| --- | ---: | --- |
| Engineering Buildroot | 26.56 | Prepared SDK inputs and optional science profile |
| Isolated Core Buildroot | 15.34 | Current compiler, kernel, root and verified boot tools |
| Inference cache | 0.28 | Reviewed archive and pinned QA CPU server |
| Shared downloads | 2.45 | Offline rebuilds of both profiles |
| Shared ccache | 1.47 | Incremental compiler reuse |

Keep both build trees, downloads, ccache, protected signing state, recovery
checkpoints, private boot exports and prior failed runs in place. Use the
[workflow](../BUILD.md) to release only the current run's disposable copies
after successful checks. Preserve sanitized evidence. For any later cleanup,
inventory allocated and apparent sizes, identify dependencies and owners,
verify an independent recovery pair and a second tested boot path, and
demonstrate rebuild and restore before asking for an itemized retirement
decision. Never deduplicate across trust boundaries or retire the builder
on the strength of a VM boot alone.
