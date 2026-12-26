"""Use synthetic preferences. Tests never request the developer's personal data."""
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import macos_settings as prefs


class Settings(unittest.TestCase):
    def test_translation_and_allowlist(self):
        items = prefs.translate({"language":["en-NZ"], "appearance":"Dark", "accent":4,
            "natural_scrolling":False, "time_zone":"Pacific/Auckland", "keyboard_repeat":3,
            "keyboard_layouts":[{"KeyboardLayout Name":"British","private":"no"}],
            "date_format":{"1":"dd/MM/yy","private":"no"}, "wallpaper":"/Users/private/view.jpg",
            "wifi_password":"no", "apple_id":"no", "certificate":"no"})
        self.assertEqual(items, dict(language=["en-NZ"], appearance="dark", accent=4,
            natural_scrolling=False, time_zone="Pacific/Auckland", keyboard_repeat=3,
            keyboard_layouts=["British"], date_format=["1=dd/MM/yy"], wallpaper="view.jpg"))

    def test_filtered_inventories(self):
        data = {"SPBluetoothDataType":[{"device_connected":[{"Headphones":{"device_address":"secret"}}],
                                      "device_not_connected":[{"Keyboard":{"pairing":"secret"}}],
                                      "controller_properties":{"mac":"secret"}}]}
        self.assertEqual(prefs.bluetooth(data), ["Headphones","Keyboard"])
        self.assertEqual(prefs.wireless("Preferred networks on en0:\n\tHome\n\t<redacted>\n"),
                         ["Home"])
        self.assertEqual(prefs.wireless("Not authorized\n  bogus"), [])
        dns = "nameserver[0] : 192.0.2.1\n nameserver[1] : secret\nnameserver[2] : 2001:db8::1"
        self.assertEqual(prefs.dns(dns), ["192.0.2.1", "2001:db8::1"])
        proxy = "HTTPEnable : 1\nHTTPProxy : proxy.example\nHTTPPort : 8080\nHTTPSProxy : user:secret@host\nProxyAutoConfigURLString : https://secret"
        self.assertEqual(prefs.proxies(proxy), ["http=proxy.example:8080"])
        self.assertEqual(prefs.power("Battery Power:\n sleep 5\n displaysleep 1\n abc secret\nAC Power:\n sleep 0"), ["battery.sleep=5","battery.displaysleep=1","ac.sleep=0"])

    def test_export_is_private_and_never_replaces(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "profile"
            with patch.object(prefs, "read_host", return_value={"time_zone":"Etc/UTC","password":"forbidden"}):
                report = prefs.export(out, False)
                self.assertEqual(out.stat().st_mode & 0o777, 0o600)
                self.assertEqual(report["exported"], ["time_zone"])
                self.assertNotIn("forbidden", out.read_text())
                self.assertEqual(json.loads(out.read_bytes())["schema"], "homestead-settings-v1")
                with self.assertRaises(FileExistsError):
                    prefs.export(out, False)

    def test_opt_in_inventory(self):
        with patch.object(prefs.platform, "system", return_value="Darwin"), patch.object(prefs,"read", return_value="") as read:
            prefs.read_host(False)
            calls = str(read.call_args_list)
            for forbidden in ("security ", "SPBluetooth", "scutil", "networksetup", "defaults write", "pmset -a"):
                self.assertNotIn(forbidden, calls)
