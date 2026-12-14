# Native development tools

The optional `sdk` command creates read-only ext4 development media after a
successful build. It uses the prepared x86-64 engineering toolchain and the
selected profile's matching source tree and release trust. Rebuild the image
after changing trust and before signing new SDK media.
The installer reads local media. It never fetches dependencies. The SDK does
not run at boot. Only source files and scripts belong in Git.

## Packages

| Package | Contents |
| --- | --- |
| `native-development@1.0.0` | GCC and G++ 13.4.0, binutils 2.43.1, glibc 2.41 headers and link inputs, Make 4.4.1, Ninja, Rust 1.82.0, Cargo and the x86-64 GNU Rust standard library |
| `native-cmake@3.28.3001` | CMake 3.28.3, CTest, CMake modules and private runtime libraries. Requires the exact development component above |

The build reuses the existing x86-64 compiler executables with a relocatable
Homestead sysroot and a narrow allowlist of compiler support files. This
requires a matching x86-64 GNU/Linux build machine. Cross-host portability to
other architectures is untested. No Docker filesystem, package registry, host
home, signing key, user build cache or network service is mounted in the guest.

The original `native-cmake@3.28.3` lacked a compatible OpenSSL library in
the guest. The corrected component uses the upstream patch number times 1,000
plus packaging revision 1. This preserves the original package identity and
orders the fix as an update. It keeps both compatible OpenSSL libraries
under CMake's private search path. The compiler package pins the SHA-256
of its earlier signed manifest, including every file, mode and size.

The existing Ubuntu 24.04 builder provides CMake 3.28.3-1build7. Its installed
archive metadata was checked with `gpgv` against the Ubuntu archive keyring.
`cmake_local.py` checks selected files against installed dpkg records and
pins the ordered file paths and contents with a single SHA-256. The archive
signature applies to repository metadata. This is not a second download or
independent attestation of the installed packages. The copied executables
use a relative search path for their private dependencies. Core sees none
of those library paths. Builder package changes require review before
updating the pin. Upstream license and copyright files accompany the SDK.
The local development build is not a redistribution clearance.

## Installation and use

With the matching SDK media mounted read-only at `/mnt/sdk`, the local
administrator can use `homestead-core import /mnt/sdk` followed by
`homestead-core install native-cmake`. For just the compilers and Make/Ninja,
install `native-development` instead. New login shells append the active
`tree/sdk/bin` to PATH. Existing shells can execute a tool directly under
`/var/lib/homestead/current/tree/sdk/bin/`. Compile as an ordinary user.
The narrow sysroot contains standard C/C++ and link inputs for this runtime.
It does not promise every third-party development header. `rollback` and
`remove` act on the same signed generations as other components.

## Validation

```sh
python3 scripts/homestead.py sdk-test --docker-context desktop-linux
python3 scripts/homestead.py sdk --docker-context desktop-linux
python3 scripts/homestead.py smoke --sdk --timeout 900 --docker-context desktop-linux
python3 scripts/homestead.py cycle --docker-context desktop-linux
```

The relocation test works from a fresh temporary tree. The guest test
attaches a read-only second virtio disk, verifies signed imports and invokes
the compilers as `nobody`. It builds and runs a C program, the C++ SMBIOS
parser and native hardware binary, and the Rust component manager with
locked offline Cargo dependencies. It queries the rebuilt binaries and rolls
back the development generation. Rebuilding these commands does not establish
that the entire OS can build itself. Keep the existing Docker builder.

The separate recovery test shares one disposable qcow2 overlay between three
cleanly powered-down boots. The first corrupts a synthetic payload after an
update. The second verifies automatic recovery, configuration and service
persistence. The third requests an empty safe selection with
`homestead.recovery=safe`, then verifies explicit restoration. The recovery
parameter grants no authentication and starts no rescue shell.

For Core, this cycle also persists the encrypted workspace, interrupts
a restore and recovers a damaged checkpoint. See the [owner controls](SECURITY.md)
and [integrated results](STATUS.md). The separate verified boot suite
uses a volatile filesystem layer.
