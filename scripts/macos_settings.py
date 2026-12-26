#!/usr/bin/env python3
"""Export an allowlist of portable preferences. Never opens a credential store."""
import argparse
import ipaddress
import json
import math
import os
from pathlib import Path
import platform
import re
import subprocess

SPEC = json.loads((Path(__file__).resolve().parents[1] / "schemas/settings-v1.json").read_bytes())["properties"]
FIELDS = SPEC["settings"]["properties"]
# Read individual public keys. Avoid dumping entire preference domains.
DOMAINS = {
    "": dict(language="AppleLanguages", region="AppleLocale", appearance="AppleInterfaceStyle",
             accent="AppleAccentColor", auto_appearance="AppleInterfaceStyleSwitchesAutomatically",
             date_format="AppleICUDateFormatStrings", time_format="AppleICUTimeFormatStrings",
             time_24h="AppleICUForce24HourTime",
             natural_scrolling="com.apple.swipescrolldirection", mouse_speed="com.apple.mouse.scaling",
             trackpad_speed="com.apple.trackpad.scaling"),
    "com.apple.dock": dict(dock_autohide="autohide", dock_size="tilesize", dock_position="orientation",
                           dock_magnification="magnification", dock_effect="mineffect"),
    "com.apple.finder": dict(desktop_icons="CreateDesktop", desktop_drives="ShowHardDrivesOnDesktop",
                             desktop_external="ShowExternalHardDrivesOnDesktop",
                             desktop_servers="ShowMountedServersOnDesktop"),
    "com.apple.HIToolbox": dict(keyboard_layouts="AppleEnabledInputSources"),
    "com.apple.AppleMultitouchTrackpad": dict(trackpad_tap="Clicking", trackpad_drag="Dragging"),
    "com.apple.universalaccess": dict(reduce_motion="reduceMotion", reduce_transparency="reduceTransparency",
                                      increase_contrast="increaseContrast", invert_colours="whiteOnBlack",
                                      voice_over="voiceOverOnOffKey"),
}
JXA = r"""
ObjC.import("Foundation")
const result = {}
const domains = DOMAINS
for (const [suite, keys] of Object.entries(domains)) {
    const defaults = suite ? $.NSUserDefaults.alloc.initWithSuiteName(suite) : $.NSUserDefaults.standardUserDefaults
    for (const [name, key] of Object.entries(keys)) {
        try { result[name] = ObjC.deepUnwrap(defaults.objectForKey(key)) } catch (_) {}
    }
}
try { result.time_zone = ObjC.unwrap($.NSTimeZone.localTimeZone.name) } catch (_) {}
try {
    ObjC.import("AppKit")
    const workspace = $.NSWorkspace.sharedWorkspace
    result.keyboard_repeat = Math.round(1000 * $.NSEvent.keyRepeatInterval)
    result.keyboard_delay = Math.round(1000 * $.NSEvent.keyRepeatDelay)
    result.reduce_motion = workspace.accessibilityDisplayShouldReduceMotion
    result.reduce_transparency = workspace.accessibilityDisplayShouldReduceTransparency
    result.increase_contrast = workspace.accessibilityDisplayShouldIncreaseContrast
    result.invert_colours = workspace.accessibilityDisplayShouldInvertColors
    result.display_scaling = $.NSScreen.screens.js.map(screen => {
        const size = screen.frame.size
        return size.width + "x" + size.height + " points @" + screen.backingScaleFactor + "x"
    })
    const url = workspace.desktopImageURLForScreen($.NSScreen.mainScreen)
    result.wallpaper = ObjC.unwrap(url.lastPathComponent)
} catch (_) {}
for (const kind of ["date", "time"]) {
    try {
        const key = kind + "_format"
        const formats = result[key] || {}
        for (const style of [1,2,3,4]) {
            const f = $.NSDateFormatter.alloc.init
            f[kind + "Style"] = style
            if (!formats[style]) formats[style] = ObjC.unwrap(f.dateFormat)
        }
        result[key] = formats
    } catch (_) {}
}
JSON.stringify(result)
""".replace("DOMAINS", json.dumps(DOMAINS))


def read(*command):
    try:
        out = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL, timeout=25, check=True, env={**os.environ, "LC_ALL":"C"})
        return out.stdout.decode("utf-8")
    except (OSError, subprocess.SubprocessError, UnicodeError):
        return ""


def parsed(text):
    try:
        data = json.loads(text)
        return data if isinstance(data, dict) else {}
    except ValueError:
        return {}


def clean(value):
    return (isinstance(value, str) and 0 < len(value) <= 256
            and all(c.isprintable() or c in "\u00a0\u202f" for c in value)
            and value.lower() not in ("<redacted>", "(null)", "<private>", "redacted"))


def names(values):
    return list(dict.fromkeys(v for v in values if clean(v)))[:128]


def bluetooth(data):
    return names(label for group in data.get("SPBluetoothDataType", []) if isinstance(group, dict)
                 for key in ("device_connected", "device_not_connected")
                 for device in group.get(key, []) if isinstance(device, dict) for label in device
                 if not re.fullmatch(r"(?:[\da-fA-F]{2}[:-]){5}[\da-fA-F]{2}", label))


def wireless(text):
    lines = text.splitlines()
    if not lines or not re.fullmatch(r"Preferred (?:Wi-Fi )?[Nn]etworks on en\d+:", lines[0]):
        return []
    return names(x[1:] for x in lines[1:] if x.startswith("\t"))


def dns(text):
    addresses = []
    for value in re.findall(r"^\s*nameserver\[\d+\]\s*:\s*(\S+)", text, re.M):
        try:
            addresses.append(str(ipaddress.ip_address(value.split("%")[0])))
        except ValueError:
            continue
    return names(addresses)


def proxies(text):
    # No PAC URLs, authentication strings, exception lists or nested structures.
    items = dict(re.findall(r"^[ \t]*((?:HTTP|HTTPS|SOCKS)(?:Enable|Proxy|Port))\s*:\s*(\S+)", text, re.M))
    result = []
    for kind in ("HTTP", "HTTPS", "SOCKS"):
        host, port = items.get(kind+"Proxy", ""), items.get(kind+"Port", "")
        if (items.get(kind+"Enable") == "1" and re.fullmatch(r"[a-zA-Z0-9.-]{1,240}", host)
                and re.fullmatch(r"[0-9]{1,5}", port) and 1 <= int(port) <= 65535):
            result.append(f"{kind.lower()}={host}:{port}")
    return result


def power(text):
    result, source = [], None
    for line in text.splitlines():
        if line.endswith(":"):
            source = {"Battery Power:":"battery", "AC Power:":"ac"}.get(line.strip())
        match = re.fullmatch(r"\s*(sleep|displaysleep|disksleep|lowpowermode|powernap)\s+(\d+)", line)
        if match and source:
            result.append(f"{source}.{match[1]}={match[2]}")
    return result


def read_host(inventory):
    if platform.system() != "Darwin":
        raise ValueError("A macOS host is required")
    raw = parsed(read("/usr/bin/osascript", "-l", "JavaScript", "-e", JXA))
    raw["power"] = power(read("/usr/bin/pmset", "-g", "custom"))
    def profiler(kind):
        return parsed(read("/usr/sbin/system_profiler", "-json", kind))
    if inventory:
        raw["bluetooth"] = bluetooth(profiler("SPBluetoothDataType"))
        raw["dns"] = dns(read("/usr/sbin/scutil", "--dns"))
        raw["proxy"] = proxies(read("/usr/sbin/scutil", "--proxy"))
        tool = "/usr/sbin/networksetup"
        wifi = re.search(r"Hardware Port: Wi-Fi\s+Device: (en\d+)\b", read(tool, "-listallhardwareports"))
        if wifi:
            raw["wifi_names"] = wireless(read(tool, "-listpreferredwirelessnetworks", wifi[1]))
    return raw


def translate(raw):
    values = {}
    for name, spec in FIELDS.items():
        value = raw.get(name)
        kind = spec["type"]
        if name == "wallpaper" and clean(value):
            value = Path(value).name
        elif name == "appearance" and clean(value):
            value = value.lower()
        elif name == "keyboard_layouts" and isinstance(value, list):
            value = [item.get("KeyboardLayout Name") or item.get("InputSourceID")
                     for item in value if isinstance(item, dict)]
        elif name in ("date_format", "time_format") and isinstance(value, dict):
            value = [k+"="+value[k] for k in "1234" if clean(value.get(k))]
        if kind == "array" and isinstance(value, list):
            entries = names(value)
            if entries:
                values[name] = entries
        elif kind == "boolean" and type(value) in (bool, int) and value in (0, 1):
            values[name] = bool(value)
        elif kind == "string" and clean(value):
            values[name] = value
        elif kind == "number" and type(value) in (float, int) and math.isfinite(value):
            values[name] = value
        elif kind == "integer" and type(value) is int:
            values[name] = value
    return values


def export(path, inventory):
    settings = translate(read_host(inventory))
    if not settings:
        raise ValueError("No readable settings")
    data = {"schema":SPEC["schema"]["const"], "settings":settings}
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
        file.write((json.dumps(data, sort_keys=True, ensure_ascii=False) + "\n").encode())
    excluded = set() if inventory else {"bluetooth", "dns", "proxy", "wifi_names"}
    transformed = {"keyboard_repeat","keyboard_delay","date_format","time_format","keyboard_layouts",
                   "appearance","display_scaling","wallpaper","power","proxy","bluetooth","dns","wifi_names"}
    return dict(exported=sorted(settings), translated=sorted(transformed.intersection(settings)),
                unsupported=sorted(FIELDS.keys() - settings.keys() - excluded),
                excluded=sorted(excluded), deferred=sorted(settings), applied=[])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--inventory", action="store_true", help="include network and Bluetooth names, DNS and proxy endpoints")
    args = parser.parse_args()
    print(json.dumps(export(args.path, args.inventory)))
