"""Behavioral tests for extract-article."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import io
import json
import os
import stat
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

TOOL_DIR = Path(__file__).resolve().parent
SCRIPT_PATH = TOOL_DIR / "extract-article"


def load_module():
    loader = importlib.machinery.SourceFileLoader("extract_article_mod", str(SCRIPT_PATH))
    spec = importlib.util.spec_from_loader("extract_article_mod", loader)
    assert spec is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    loader.exec_module(module)
    return module


ea = load_module()


class ValidateUrlTests(unittest.TestCase):
    def test_accepts_public_http_and_https(self):
        self.assertEqual(ea.validate_public_url("https://example.com/post"), "https://example.com/post")
        self.assertEqual(ea.validate_public_url(" http://example.org/a?b=1 "), "http://example.org/a?b=1")

    def test_rejects_non_http_schemes_and_credentials(self):
        for bad in [
            "",
            "file:///etc/passwd",
            "ftp://example.com/a",
            "https://user:pass@example.com/a",
            "https://user@example.com/a",
            "https://example.com/a b",
            "https:///missing-host",
        ]:
            with self.assertRaises(ea.ExtractionError, msg=bad):
                ea.validate_public_url(bad)


class ScrubbedEnvTests(unittest.TestCase):
    def test_strips_api_keys_and_proxy_vars(self):
        env = {
            "PATH": "/usr/bin",
            "PANGRAM_API_KEY": "secret",
            "PANGRAM_API_KEY_OP_REF": "op://Vault/Item/key",
            "HTTP_PROXY": "http://127.0.0.1:8080",
            "https_proxy": "http://127.0.0.1:8080",
            "ALL_PROXY": "socks5://127.0.0.1:1080",
            "no_proxy": "*",
            "KEEP_ME": "yes",
        }
        cleaned = ea.scrubbed_env(env)
        self.assertEqual(cleaned, {"PATH": "/usr/bin", "KEEP_ME": "yes"})


class ExtractSubprocessTests(unittest.TestCase):
    def _write_fake_trafilatura(self, tmp: Path, body: str) -> Path:
        exe = tmp / "trafilatura"
        exe.write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
        exe.chmod(exe.stat().st_mode | stat.S_IXUSR)
        return exe

    def test_invokes_trafilatura_with_scrubbed_env_and_emits_record(self):
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            args_file = tmp / "args.txt"
            env_file = tmp / "env.txt"
            fake = self._write_fake_trafilatura(
                tmp,
                f'printf "%s\\n" "$@" > "{args_file}"\n'
                f'env > "{env_file}"\n'
                'printf \'%s\\n\' \'{"source":"https://example.com/canonical","title":"Demo","text":"Article body text."}\'',
            )
            cfg = TOOL_DIR / "trafilatura.cfg"
            record = ea.extract_url(
                "https://example.com/article",
                config_path=cfg,
                trafilatura_bin=str(fake),
                env={
                    "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
                    "PANGRAM_API_KEY": "super-secret",
                    "HTTPS_PROXY": "http://proxy.local",
                },
            )
            self.assertEqual(
                record,
                {
                    "source": "https://example.com/article",
                    "canonical_url": "https://example.com/canonical",
                    "title": "Demo",
                    "text": "Article body text.",
                },
            )
            recorded_args = args_file.read_text(encoding="utf-8").splitlines()
            self.assertIn("--precision", recorded_args)
            self.assertIn("--with-metadata", recorded_args)
            self.assertIn("--json", recorded_args)
            self.assertIn(str(cfg), recorded_args)
            self.assertEqual(recorded_args[-2:], ["-u", "https://example.com/article"])

            recorded_env = env_file.read_text(encoding="utf-8")
            self.assertNotIn("PANGRAM_API_KEY", recorded_env)
            self.assertNotIn("HTTPS_PROXY", recorded_env)

    def test_empty_output_fails_without_fallback(self):
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            fake = self._write_fake_trafilatura(tmp, "exit 0")
            with self.assertRaises(ea.ExtractionError):
                ea.extract_url(
                    "https://example.com/empty",
                    config_path=TOOL_DIR / "trafilatura.cfg",
                    trafilatura_bin=str(fake),
                )

    def test_main_emits_jsonl_and_reports_partial_failure(self):
        def fake_extract(url: str, *, config_path: Path):
            if "bad" in url:
                raise ea.ExtractionError("fetch failed")
            return {"source": url, "text": f"Body for {url}"}

        stdout = io.StringIO()
        stderr = io.StringIO()
        with (
            mock.patch.object(ea, "extract_url", side_effect=fake_extract),
            redirect_stdout(stdout),
            redirect_stderr(stderr),
        ):
            code = ea.main(["https://example.com/good", "https://example.com/bad"])

        self.assertEqual(code, 1)
        lines = stdout.getvalue().strip().splitlines()
        self.assertEqual(len(lines), 1)
        self.assertEqual(json.loads(lines[0]), {"source": "https://example.com/good", "text": "Body for https://example.com/good"})
        self.assertIn("https://example.com/bad", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
