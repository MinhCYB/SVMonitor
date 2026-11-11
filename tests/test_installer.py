#!/usr/bin/env python3
"""Regression tests for scripts/install-gnome-extension.sh.

Exercises installer outcomes across cold/running session states, offline installs,
reinstalls, disable, global switches, and error conditions using isolated
GSettings and fake GNOME commands.
"""

import json
import os
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
INSTALLER = REPO_ROOT / 'scripts' / 'install-gnome-extension.sh'
UUID = 'svmonitor@svmonitor.local'


class InstallerRegressionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='svmonitor-installer-test-')
        self.root = Path(self.tmp.name)
        self.home = self.root / 'home'
        self.data_home = self.root / 'data'
        self.config_home = self.root / 'config'
        self.bin_dir = self.root / 'bin'

        for d in [self.home, self.data_home, self.config_home, self.bin_dir]:
            d.mkdir(parents=True, exist_ok=True)

        self.env = dict(
            os.environ,
            HOME=str(self.home),
            XDG_DATA_HOME=str(self.data_home),
            XDG_CONFIG_HOME=str(self.config_home),
            GSETTINGS_BACKEND='keyfile',
            PATH=f"{self.bin_dir}:{os.environ['PATH']}",
        )
        self.env.pop('DBUS_SESSION_BUS_ADDRESS', None)

    def tearDown(self):
        self.tmp.cleanup()

    def _create_fake_binary(self, name: str, script_content: str):
        path = self.bin_dir / name
        path.write_text(f"#!/bin/sh\n{script_content}\n")
        path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        return path

    def _get_setting_strv(self, key: str) -> list[str]:
        res = subprocess.run(
            ['gsettings', 'get', 'org.gnome.shell', key],
            env=self.env, capture_output=True, text=True, check=True
        )
        out = res.stdout.strip()
        if out.startswith('@as '):
            out = out[4:]
        import ast
        try:
            val = ast.literal_eval(out)
            return list(val) if isinstance(val, (list, tuple)) else []
        except Exception:
            return []

    def _set_setting_strv(self, key: str, values: list[str]):
        val_str = str(values) if values else '@as []'
        subprocess.run(
            ['gsettings', 'set', 'org.gnome.shell', key, val_str],
            env=self.env, capture_output=True, text=True, check=True
        )

    def test_unknown_uuid_running_session_persistence(self):
        """Newly installed UUID unknown to running Shell is persisted for next login."""
        self._set_setting_strv('enabled-extensions', ['unrelated-ext@example.com'])

        log_file = self.root / 'gnome_ext.log'
        self._create_fake_binary('gnome-extensions', f"""
echo "$@" >> "{log_file}"
if [ "$1" = "enable" ]; then
    echo "Extension '$2' doesn't exist" >&2
    exit 2
fi
exit 0
""")

        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0, f"Installer failed: {proc.stderr}")
        self.assertIn("Installed", proc.stdout)
        self.assertIn("Extension enabled in persistent settings", proc.stdout)
        self.assertIn("next login", proc.stdout)

        # Verify GSettings persistence and noninterference with unrelated extension
        enabled = self._get_setting_strv('enabled-extensions')
        self.assertIn('unrelated-ext@example.com', enabled)
        self.assertIn(UUID, enabled)
        self.assertEqual(enabled.index('unrelated-ext@example.com'), 0)

        # Verify runtime files installed, excluding test scripts
        dest = self.data_home / 'gnome-shell' / 'extensions' / UUID
        self.assertTrue((dest / 'metadata.json').is_file())
        self.assertTrue((dest / 'extension.js').is_file())
        self.assertFalse((dest / 'test_cache.js').exists())

    def test_reinstall_preservation(self):
        """Reinstalling preserves existing order and does not create duplicates."""
        initial = ['alpha@test.com', UUID, 'beta@test.com']
        self._set_setting_strv('enabled-extensions', initial)

        self._create_fake_binary('gnome-extensions', "exit 0")

        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        enabled = self._get_setting_strv('enabled-extensions')
        self.assertEqual(enabled, initial)
        self.assertEqual(enabled.count(UUID), 1)

    def test_same_session_enable_when_supported(self):
        """When running Shell already knows the UUID, enable succeeds immediately."""
        self._set_setting_strv('enabled-extensions', [])

        self._create_fake_binary('gnome-extensions', """
if [ "$1" = "enable" ]; then
    exit 0
fi
exit 0
""")

        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        self.assertIn("Enabled in running GNOME Shell session", proc.stdout)
        enabled = self._get_setting_strv('enabled-extensions')
        self.assertIn(UUID, enabled)

    def test_disable(self):
        """Disabling removes UUID from enabled-extensions and adds to disabled-extensions."""
        self._set_setting_strv('enabled-extensions', ['other@test.com', UUID])
        self._set_setting_strv('disabled-extensions', ['prior-disabled@test.com'])

        log_file = self.root / 'disable.log'
        self._create_fake_binary('gnome-extensions', f"""
echo "$@" >> "{log_file}"
exit 0
""")

        proc = subprocess.run(
            [str(INSTALLER), 'disable'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        self.assertIn(f"Disabled {UUID}", proc.stdout)

        enabled = self._get_setting_strv('enabled-extensions')
        self.assertNotIn(UUID, enabled)
        self.assertIn('other@test.com', enabled)

        disabled = self._get_setting_strv('disabled-extensions')
        self.assertIn(UUID, disabled)
        self.assertIn('prior-disabled@test.com', disabled)

        # Verify gnome-extensions disable was called
        log_content = log_file.read_text()
        self.assertIn(f"disable {UUID}", log_content)

    def test_repeat_disable(self):
        """Repeating disable is idempotent and does not corrupt settings."""
        self._set_setting_strv('enabled-extensions', ['other@test.com'])
        self._set_setting_strv('disabled-extensions', [UUID])

        self._create_fake_binary('gnome-extensions', "exit 0")

        proc = subprocess.run(
            [str(INSTALLER), 'disable'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        disabled = self._get_setting_strv('disabled-extensions')
        self.assertEqual(disabled.count(UUID), 1)

    def test_install_removes_from_disabled_extensions(self):
        """Installing removes UUID from disabled-extensions if previously disabled."""
        self._set_setting_strv('disabled-extensions', ['other@test.com', UUID])
        self._set_setting_strv('enabled-extensions', [])

        self._create_fake_binary('gnome-extensions', "exit 0")

        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        disabled = self._get_setting_strv('disabled-extensions')
        self.assertNotIn(UUID, disabled)
        self.assertIn('other@test.com', disabled)

        enabled = self._get_setting_strv('enabled-extensions')
        self.assertIn(UUID, enabled)

    def test_global_user_extensions_disabled(self):
        """When disable-user-extensions is true, warns and does not claim active session."""
        subprocess.run(
            ['gsettings', 'set', 'org.gnome.shell', 'disable-user-extensions', 'true'],
            env=self.env, check=True
        )
        self._set_setting_strv('enabled-extensions', [])

        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        self.assertIn("globally disabled", proc.stdout)
        self.assertNotIn("Enabled in running GNOME Shell session", proc.stdout)

        # Global switch must remain true (not altered)
        res = subprocess.run(
            ['gsettings', 'get', 'org.gnome.shell', 'disable-user-extensions'],
            env=self.env, capture_output=True, text=True, check=True
        )
        self.assertEqual(res.stdout.strip().lower(), 'true')

        # Setting is still registered in enabled-extensions
        enabled = self._get_setting_strv('enabled-extensions')
        self.assertIn(UUID, enabled)
        # Files must still be copied so extension is present when enabled
        dest = self.data_home / 'gnome-shell' / 'extensions' / UUID
        self.assertTrue((dest / 'metadata.json').is_file())

    def test_offline_install_without_gnome_extensions_tool(self):
        """Offline install succeeds when gnome-extensions CLI is completely absent."""
        self._set_setting_strv('enabled-extensions', [])

        # Remove gnome-extensions from PATH by creating a restricted bin dir
        restricted_bin = self.root / 'restricted_bin'
        restricted_bin.mkdir(parents=True, exist_ok=True)
        for cmd in ['gjs', 'gsettings', 'sh', 'cp', 'mkdir', 'basename', 'dirname', 'pwd']:
            orig = shutil.which(cmd)
            if orig:
                (restricted_bin / cmd).symlink_to(orig)

        offline_env = dict(self.env, PATH=str(restricted_bin))

        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=offline_env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        self.assertIn("Extension enabled in persistent settings", proc.stdout)

        enabled = self._get_setting_strv('enabled-extensions')
        self.assertIn(UUID, enabled)

    def test_failure_invalid_metadata_json(self):
        """Installer fails when metadata.json has invalid JSON syntax."""
        fake_src = self.root / 'fake_src'
        fake_src.mkdir()
        (fake_src / 'metadata.json').write_text("{ broken json: true")
        (fake_src / 'extension.js').write_text("// dummy")

        env = dict(self.env, SV_EXTENSION_SRC=str(fake_src))
        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=env, capture_output=True, text=True
        )
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("Invalid metadata.json", proc.stderr)
        dest = self.data_home / 'gnome-shell' / 'extensions' / UUID
        self.assertFalse(dest.exists())

    def test_failure_metadata_uuid_mismatch(self):
        """Installer fails when metadata.json uuid does not match target UUID."""
        fake_src = self.root / 'fake_src'
        fake_src.mkdir()
        (fake_src / 'metadata.json').write_text(json.dumps({
            'uuid': 'other-uuid@test.local',
            'shell-version': ['51']
        }))
        (fake_src / 'extension.js').write_text("// dummy")

        env = dict(self.env, SV_EXTENSION_SRC=str(fake_src))
        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=env, capture_output=True, text=True
        )
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("uuid", proc.stderr.lower())
        dest = self.data_home / 'gnome-shell' / 'extensions' / UUID
        self.assertFalse(dest.exists())

    def test_failure_missing_files(self):
        """Installer fails when extension.js is missing from source."""
        fake_src = self.root / 'fake_src'
        fake_src.mkdir()
        (fake_src / 'metadata.json').write_text(json.dumps({
            'uuid': UUID,
            'shell-version': ['51']
        }))

        env = dict(self.env, SV_EXTENSION_SRC=str(fake_src))
        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=env, capture_output=True, text=True
        )
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("Missing extension.js", proc.stderr)

    def test_failure_invalid_argument(self):
        """Installer exits with code 2 on invalid arguments."""
        proc = subprocess.run(
            [str(INSTALLER), 'invalid-cmd'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 2)
        self.assertIn("Usage:", proc.stderr)

    def test_failure_missing_gjs(self):
        """Installer fails with descriptive error when gjs is not available."""
        restricted_bin = self.root / 'no_gjs_bin'
        restricted_bin.mkdir(parents=True, exist_ok=True)
        for cmd in ['sh', 'cp', 'mkdir', 'basename', 'dirname', 'pwd']:
            orig = shutil.which(cmd)
            if orig:
                (restricted_bin / cmd).symlink_to(orig)

        env = dict(self.env, PATH=str(restricted_bin))
        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=env, capture_output=True, text=True
        )
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("gjs", proc.stderr.lower())

    def test_preserves_existing_test_modules_in_destination(self):
        """Existing test modules (e.g. test_lifecycle.js) in destination are preserved."""
        dest = self.data_home / 'gnome-shell' / 'extensions' / UUID
        dest.mkdir(parents=True, exist_ok=True)
        test_file = dest / 'test_lifecycle.js'
        test_file.write_text("// existing test runner")

        self._create_fake_binary('gnome-extensions', "exit 0")

        proc = subprocess.run(
            [str(INSTALLER), 'install'],
            env=self.env, capture_output=True, text=True
        )
        self.assertEqual(proc.returncode, 0)
        self.assertTrue(test_file.exists())
        self.assertEqual(test_file.read_text(), "// existing test runner")


if __name__ == '__main__':
    unittest.main()
