# Forge

## Source selection

The [upstream catalogue](knowledge/upstream-catalogue.json) supplies 253
search candidates. Core carries a 26,148-byte projection of names, URLs,
purposes and priorities. Its SHA-256 is in the [reviewed recipe](../native/package/homestead-core/src/src/forge/recipe.json).
A project link supplies no authority to fetch, build or install anything.

The first use case is an exact binomial coefficient. [GMP](https://gmplib.org/)
6.3.0 includes the self-contained mini-gmp C implementation of
`mpz_bin_uiui`. The [adapter](../native/package/homestead-core/binomial.c)
only checks bounded integers, repeats the upstream call for timing and
formats its decimal result. OpenBLAS and Reference LAPACK address a different
numerical problem. The full GMP build would require a larger tool environment,
including m4. The subset uses the existing signed GCC component and libc.
No speed advantage over full GMP or other implementations is assumed.

The reviewed source is [GNU's release archive](https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz)
in the existing builder cache. Its SHA-256 and two license file checksums
match `package/gmp/gmp.hash` in the verified Buildroot 2025.02.20 tree.
Buildroot records checking the upstream signature. This workflow did not
independently verify a GNU signature. The recipe pins the archive, the
individual source, header, README, license texts, local adapter, compiler
component manifest, flags and expected executable. The upstream notices
offer LGPL-3.0-or-later OR GPL-2.0-or-later. Keep the license texts, recipe
and corresponding sources alongside the executable. Distribution terms
for Homestead and any combined work still require review.

`python3 scripts/homestead.py forge-test --docker-context desktop-linux`
checks the detached source package and the independent binary pin twice in
temporary builder storage. It executes no output. The reference uses the
existing GCC 13.4.0 cross compiler. A differing result fails closed. Inspect
differences before reviewing a new version. No automated pin update exists.

Use `sdk --with-forge` after a Core build to include the signed source
bundle on read-only SDK media. Ordinary SDK generation remains independent.
The [packager](../native/package/homestead-core/forge_media.py) hashes the
archive before parsing it, reads only unique regular members by exact path
and copies only pinned data to generated paths. It runs no install script.
Core has a signed expected manifest outside the normal catalogue.
Neither the upstream payload nor the SDK is in the pristine Core image.
