#!/usr/bin/env python3
"""Unit tests for the pure-logic helpers in the pkgstream tool.

Run: python3 tools/test_pkgstream.py
These touch no network, console, or large files.
"""
import importlib.util
import struct
import tempfile
import unittest
from importlib.machinery import SourceFileLoader
from pathlib import Path

HERE = Path(__file__).resolve().parent
# The tool has no .py extension, so load it by path with an explicit loader.
# (This pattern works across Python versions; load_module() was removed in 3.12.)
_spec = importlib.util.spec_from_file_location(
    "pks", HERE / "pkgstream", loader=SourceFileLoader("pks", str(HERE / "pkgstream")))
pks = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(pks)


class TitleId(unittest.TestCase):
    def _pkg(self, content_id, magic=b"\x7fFIH"):
        cnt_at = 0x100
        buf = bytearray(cnt_at + 64 + 64)
        buf[0:4] = magic
        struct.pack_into("<Q", buf, 88, cnt_at)
        cid = content_id.encode("ascii")
        buf[cnt_at + 64:cnt_at + 64 + len(cid)] = cid
        f = tempfile.NamedTemporaryFile(suffix=".pkg", delete=False)
        f.write(buf)
        f.close()
        return f.name

    def test_reads_title_from_content_id(self):
        pkg = self._pkg("EP1805-PPSA12544_00-HKSILKSONGPS5000")
        self.assertEqual(pks.title_id(pkg), "PPSA12544")

    def test_rejects_non_package(self):
        f = tempfile.NamedTemporaryFile(suffix=".pkg", delete=False)
        f.write(b"not a ps5 package" + b"\0" * 0x100)
        f.close()
        with self.assertRaises(SystemExit):
            pks.title_id(f.name)


class UpdateVersion(unittest.TestCase):
    def test_dotted_version(self):
        self.assertEqual(pks._update_version("foo-v1.000.011.pkg"), (1, 0, 11))

    def test_v_number(self):
        self.assertEqual(pks._update_version("Game_UB2134-PPSA34579_00-A01304-V01304.pkg"), (1304,))

    def test_no_version(self):
        self.assertIsNone(pks._update_version("random.pkg"))

    def test_latest_is_highest(self):
        ups = ["a-v1.000.009.pkg", "a-v1.000.011.pkg", "a-v1.000.010.pkg"]
        self.assertEqual(pks._latest_update("T", ups), "a-v1.000.011.pkg")


class KnownCompat(unittest.TestCase):
    def test_lists_working_and_broken(self):
        self.assertEqual(pks.known_compat("PPSA34579")[0], "works")
        self.assertEqual(pks.known_compat("PPSA12544")[0], "broken")

    def test_unlisted_is_none(self):
        self.assertIsNone(pks.known_compat("PPSA00000"))


if __name__ == "__main__":
    unittest.main()
