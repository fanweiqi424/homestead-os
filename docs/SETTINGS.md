# Portable preferences

The [macOS exporter](../scripts/macos_settings.py) reads individual
[UserDefaults](https://developer.apple.com/documentation/foundation/userdefaults)
keys, Foundation date formats and time zone, AppKit screen geometry,
accessibility flags, keyboard timings and the wallpaper basename. It uses
`pmset -g custom` for the available power schedules. It never changes
preferences. The [version 1 schema](../schemas/settings-v1.json) is shared
by the exporter and [Linux importer](../efi/settings.rs).

## Export on macOS

Choose a new private path. Keep the profile out of Git and public media.

```sh
python3 -B scripts/macos_settings.py "$HOME/homestead-prefs.json"
```

`--inventory` additionally requests preferred Wi-Fi names via
`networksetup`, DNS server addresses and enabled HTTP, HTTPS and SOCKS
endpoints via `scutil`, and Bluetooth device names via `system_profiler`.
Names and endpoints can identify private networks and people. The default
omits all four fields. Blocked, absent and redacted values are skipped.
The exporter has no credential or Keychain reader. It discards pairing
records, addresses, proxy credentials, PAC URLs and Apple account data.
No wallpaper asset or absolute path is copied. Select an authorized
local image separately when a desktop exists.

The JSON summary contains field names only. Exported means a value was
read. Translated means its representation was adapted, such as a keyboard
layout name, date pattern, power schedule or logical display dimensions.
Unsupported means no usable value was returned. Excluded means the
inventory option was off. The exporter applies nothing.

## Inspect and import on Homestead

Pass a profile file using separately authorized storage. Use a private,
owner-only directory. The example works in the volatile login session.
The preview prints selected values and should be kept private.

```sh
umask 077
mkdir -m 700 "$HOME/preferences"
store="$HOME/preferences"
homestead-settings preview "$PROFILE"
homestead-settings import "$store" "$PROFILE" time_zone appearance
homestead-settings status "$store"
```

Use names from the preview. Omit names to merge all supported fields.
An unavailable selection rejects the request. Input is bounded, regular
and non-symlinked. A directory lock and atomic rename protect the current
and previous versions in one mode-0600 file. There is one rollback step.

Only a time zone present in the guest's zoneinfo database can take
effect today. The following commands change this shell and its children.
They leave the host and the system clock alone.

```sh
new_tz=$(homestead-settings timezone "$store") && export TZ="$new_tz"
homestead-settings status "$store"
homestead-settings rollback "$store"
unset TZ
```

If the previous profile had a time zone, repeat the first command after
rollback. A time zone is reported applied only when the current environment
matches it. An unknown zone stays stored and is reported unsupported.
Other settings remain deferred. Power, networking, Bluetooth, input,
display and appearance are never changed by an import. EFI session data
disappears on shutdown. Retain the original profile separately.

## Conventions

- Language and layout lists preserve preference order. Region is the Apple
  locale identifier. Date and time entries use Foundation style numbers
  1 through 4 with their actual formatting patterns.
- Keyboard delay and repeat interval use milliseconds. Pointer speeds,
  Dock size and accent retain macOS units. Display entries give logical
  point dimensions and backing scale. The wall image reference is a name.
- Power strings use `source.property=value` from the battery and AC
  sections. Sleep timers are in minutes. Proxy entries are
  `protocol=host:port`. Inventory entries are descriptive only.
- Unknown keys and nested objects are rejected. The schema contains no
  secret fields. Treat incoming profiles as private, untrusted data.

Run `python3 -B -m unittest discover -s tests -p test_settings.py`
for synthetic host coverage. The [guest fixtures](../efi/check-settings)
exercise selection, rollback, invalid fields and symlinks with the same
binary on every edition. The build reuses the Core Rust toolchain and
locked crate outputs. The target requires no Python runtime or daemon.
