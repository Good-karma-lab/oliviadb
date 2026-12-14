#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Exercise the image's entrypoint without a container or real services."""

import json
from pathlib import Path
import subprocess
import tempfile
import unittest


class EntrypointTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.data = Path(temp.name)
        self.entrypoint = self.data / "entrypoint.sh"
        source = Path(__file__).resolve().parents[1] / "docker" / "entrypoint.sh"
        self.entrypoint.write_text(source.read_text().replace("D=/data\n", 'D="$TEST_DATA"\n', 1))
        bindir = self.data / "bin"
        bindir.mkdir()
        self.env = {"PATH": f"{bindir}:/usr/bin:/bin", "TEST_DATA": str(self.data),
                    "OLIVIADB_API_KEY": "placeholder", "OLIVIADB_SQL_PASSWORD": "placeholder",
                    "OLIVIADB_DEMO": "0"}
        self.stub("sha256sum", "echo test-digest")
        self.stub("openssl", "exit 0")
        # --health: ready when HTTP_READY is 1; with --tcp (the SQL port) also SQL_LISTENING.
        self.stub("oliviadb-server", '''if [ "$1" = --health ]; then
  test "${HTTP_READY:-1}" = 1 || exit 1
  case "$*" in *--tcp*) test "${SQL_LISTENING:-}" = 1 ;; esac
  exit
fi
exit 0''')
        self.stub("oliviadb-sql-server", '[ "$1" != --scram ] || { touch "$TEST_DATA/scram"; echo verifier; }')
        # The health check needs no curl and no bash: neither is on the PATH of the test.

    def stub(self, name, script):
        path = self.data / "bin" / name
        path.write_text(f"#!/bin/sh\n{script}\n")
        path.chmod(0o700)

    def entry(self, *args, **config):
        return subprocess.run(["sh", self.entrypoint, *args], env={**self.env, **config},
                              capture_output=True, text=True, timeout=5)

    def test_no_demo_does_not_configure_sql(self):
        result = self.entry()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.data / "sql.json").exists())
        self.assertFalse((self.data / "scram").exists())
        self.assertEqual(self.entry("--health").returncode, 0)
        self.assertNotEqual(self.entry("--health", HTTP_READY="0").returncode, 0)

    def test_explicit_sql_requires_its_own_paths_without_the_demo(self):
        result = self.entry(OLIVIADB_SQL="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("OLIVIADB_AGENT_PSB", result.stderr)
        self.assertFalse((self.data / "server.json").exists())

    def test_configured_sql_is_required_for_health(self):
        config = {"OLIVIADB_REPLICA": "app/store", "OLIVIADB_LIBRARY": "app/library",
                  "OLIVIADB_AGENT_PSB": "app/view.psb"}
        result = self.entry(**config)
        self.assertEqual(result.returncode, 0, result.stderr)
        sql = json.loads((self.data / "sql.json").read_text())
        self.assertEqual(sql["users"][0]["psb"], "app/view.psb")
        self.assertNotEqual(self.entry("--health", **config).returncode, 0)
        self.assertEqual(self.entry("--health", **config, SQL_LISTENING="1").returncode, 0)
        self.assertEqual(self.entry("--health", **config, OLIVIADB_SQL="0").returncode, 0)


if __name__ == "__main__":
    unittest.main()
