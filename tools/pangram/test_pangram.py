"""Behavioral tests for the pangram CLI."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import io
import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from typing import Any
from unittest import mock

TOOL_DIR = Path(__file__).resolve().parent
SCRIPT_PATH = TOOL_DIR / "pangram"


def load_module():
    loader = importlib.machinery.SourceFileLoader("pangram_cli_mod", str(SCRIPT_PATH))
    spec = importlib.util.spec_from_loader("pangram_cli_mod", loader)
    assert spec is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    loader.exec_module(module)
    return module


pg = load_module()


def make_words(n: int, token: str = "word") -> str:
    return " ".join(f"{token}{i}" for i in range(1, n + 1))


def sample_prediction(text: str = "echoed raw article text") -> dict[str, Any]:
    return {
        "stage": "STAGE_SUCCESS",
        "text": text,
        "version": "4.0",
        "headline": "Human Written",
        "prediction": "We believe that this entire text is human-written.",
        "prediction_short": "Human",
        "fraction_ai": 0.0,
        "fraction_ai_assisted": 0.05,
        "fraction_human": 0.95,
        "num_ai_segments": 0,
        "num_ai_assisted_segments": 1,
        "num_human_segments": 4,
        "windows": [
            {
                "text": "Sample passage excerpt.",
                "label": "Human Written",
                "ai_assistance_score": 0.02,
                "confidence": "High",
                "start_index": 0,
                "end_index": 23,
                "word_count": 3,
                "token_length": 4,
            }
        ],
    }


class FakeClient:
    def __init__(self) -> None:
        self.predict_calls: list[dict[str, Any]] = []
        self.submit_bulk_calls: list[dict[str, Any]] = []
        self.bulk_status_response: dict[str, Any] = {"bulk_id": "blk_123", "status": "succeeded"}
        self.wait_raises: Exception | None = None
        self.bulk_results_response: dict[str, Any] = {}
        self.predict_response: dict[str, Any] = sample_prediction()

    def predict(
        self,
        text: str,
        public_dashboard_link: bool = False,
        timeout: float = 300,
        poll_interval: float = 0.5,
        *,
        model: str | None = None,
    ) -> dict[str, Any]:
        self.predict_calls.append({"text": text, "model": model})
        return dict(self.predict_response)

    def submit_bulk(
        self,
        text: list[str] | None = None,
        items: list[dict[str, str]] | None = None,
        *,
        model: str | None = None,
        idempotency_key: str | None = None,
    ) -> dict[str, Any]:
        self.submit_bulk_calls.append(
            {"items": items, "model": model, "idempotency_key": idempotency_key}
        )
        return {"bulk_id": "blk_123", "status": "queued"}

    def get_bulk_status(self, bulk_id: str) -> dict[str, Any]:
        return dict(self.bulk_status_response)

    def wait_for_bulk(
        self,
        bulk_id: str,
        timeout: float = 3600,
        poll_interval: float = 0.5,
    ) -> dict[str, Any]:
        if self.wait_raises is not None:
            raise self.wait_raises
        return dict(self.bulk_status_response)

    def get_bulk_results(self, bulk_id: str, page_size: int = 1000) -> dict[str, Any]:
        return dict(self.bulk_results_response)


class ExcerptAndLimitTests(unittest.TestCase):
    def test_enforces_minimum_words(self):
        with self.assertRaises(pg.PangramCliError):
            pg.prepare_excerpt(make_words(99))

    def test_caps_at_1000_words_on_word_boundary(self):
        excerpt, extracted, scanned, byte_len = pg.prepare_excerpt(make_words(1200, "w"))
        self.assertEqual(extracted, 1200)
        self.assertEqual(scanned, 1000)
        self.assertLessEqual(byte_len, 8000)
        self.assertTrue(excerpt.endswith("w1000"))

    def test_caps_at_8000_utf8_bytes_with_multibyte_chars(self):
        # Each token is ~12 UTF-8 bytes ("caféééé " = 11 bytes), so 8000 bytes hits well before 1000 words.
        text = " ".join(["caféééé"] * 900)
        excerpt, extracted, scanned, byte_len = pg.prepare_excerpt(text)
        self.assertEqual(extracted, 900)
        self.assertLess(scanned, 900)
        self.assertGreaterEqual(scanned, 100)
        self.assertLessEqual(byte_len, 8000)
        self.assertEqual(len(excerpt.encode("utf-8")), byte_len)
        self.assertTrue(excerpt.endswith("caféééé"))

    def test_enforces_1000_unit_bulk_limit(self):
        # 101 items of 1000 words each = 1010 units (> 1000)
        raw = [pg.RawInput(source=f"https://example.com/{i}", text=make_words(1000, "w")) for i in range(101)]
        with self.assertRaises(pg.PangramCliError):
            pg.prepare_items(raw, check_bulk_limit=True)


class ApiKeyResolutionTests(unittest.TestCase):
    def test_prefers_env_var(self):
        key = pg.resolve_api_key(env={"PANGRAM_API_KEY": "env-key", "PANGRAM_API_KEY_OP_REF": "op://V/I/f"})
        self.assertEqual(key, "env-key")

    def test_reads_from_1password_when_op_ref_set(self):
        seen_cmd: list[str] = []

        def fake_run(cmd, **kwargs):
            seen_cmd.extend(cmd)
            return subprocess.CompletedProcess(cmd, 0, stdout="op-secret\n", stderr="")

        key = pg.resolve_api_key(
            env={"PANGRAM_API_KEY_OP_REF": "op://Private/Pangram API/credential"},
            which=lambda name: "/usr/local/bin/op" if name == "op" else None,
            runner=fake_run,
        )
        self.assertEqual(key, "op-secret")
        self.assertEqual(
            seen_cmd,
            ["/usr/local/bin/op", "read", "--no-newline", "op://Private/Pangram API/credential"],
        )

    def test_rejects_invalid_op_ref(self):
        with self.assertRaises(pg.PangramCliError):
            pg.resolve_api_key(env={"PANGRAM_API_KEY_OP_REF": "not-an-op-ref"})

    def test_errors_when_unconfigured(self):
        with self.assertRaises(pg.PangramCliError):
            pg.resolve_api_key(env={})


class EndToEndCliTests(unittest.TestCase):
    def _run_cli(
        self,
        argv: list[str],
        *,
        db_path: Path,
        stdin_text: str | None = None,
        client: FakeClient | None = None,
    ) -> tuple[int, str, str]:
        stdout = io.StringIO()
        stderr = io.StringIO()
        factory = (lambda: client) if client is not None else None
        fake_stdin = io.StringIO(stdin_text or "")
        fake_stdin.isatty = lambda: stdin_text is None  # type: ignore[method-assign]
        with (
            mock.patch.object(pg.sys, "stdin", fake_stdin),
            redirect_stdout(stdout),
            redirect_stderr(stderr),
        ):
            code = pg.main(["--db", str(db_path), *argv], client_factory=factory)
        return code, stdout.getvalue(), stderr.getvalue()

    def test_single_jsonl_check_persists_without_raw_text_and_reports(self):
        with tempfile.TemporaryDirectory() as td:
            db = Path(td) / "history.db"
            client = FakeClient()
            payload = json.dumps({"source": "https://example.com/a", "text": make_words(1200, "w")}) + "\n"

            code, out, err = self._run_cli(["check"], db_path=db, stdin_text=payload, client=client)
            self.assertEqual(code, 0, err)
            self.assertEqual(len(client.predict_calls), 1)
            self.assertEqual(client.predict_calls[0]["model"], "pangram-4")
            self.assertIn("## Pangram results", out)
            self.assertIn("**Article:** https://example.com/a", out)
            self.assertIn("1,000 of 1,200 extracted words scanned", out)
            self.assertNotIn("Sample passage excerpt.", out)
            self.assertNotIn("echoed raw article text", out)

            # Verify stored SQLite JSON stripped top-level echoed text, kept windows for offline --passages
            conn = sqlite3.connect(db)
            job_id, result_json = conn.execute("SELECT job_id, result_json FROM items").fetchone()
            conn.close()
            stored = json.loads(result_json)
            self.assertNotIn("text", stored)
            self.assertIn("windows", stored)

            # Offline report with --passages works without touching the API client
            code, out_passages, err = self._run_cli(["report", job_id, "--passages"], db_path=db)
            self.assertEqual(code, 0, err)
            self.assertIn("Sample passage excerpt.", out_passages)

    def test_bulk_timeout_then_status_preserves_urls_and_reports_failures(self):
        with tempfile.TemporaryDirectory() as td:
            db = Path(td) / "history.db"
            client = FakeClient()
            client.wait_raises = TimeoutError("still running")
            client.bulk_status_response = {"bulk_id": "blk_123", "status": "running"}

            lines = "\n".join(
                [
                    json.dumps({"source": "https://example.com/1", "text": make_words(150, "a")}),
                    json.dumps({"source": "https://example.com/2", "text": make_words(180, "b")}),
                ]
            )
            code, out, err = self._run_cli(["check"], db_path=db, stdin_text=lines, client=client)
            self.assertEqual(code, 0, err)
            self.assertEqual(len(client.submit_bulk_calls), 1)
            self.assertIn("`blk_123`", out)
            self.assertIn("pangram status blk_123", out)

            # Later, job finishes as partial (item 1 succeeded, item 2 failed)
            client.wait_raises = None
            client.bulk_status_response = {"bulk_id": "blk_123", "status": "partial"}
            client.bulk_results_response = {
                "bulk_id": "blk_123",
                "total_items": 2,
                "items": [
                    {
                        "index": 0,
                        "id": "row-001",
                        "task_id": "t1",
                        "stage": "STAGE_SUCCESS",
                        "error": None,
                        "result": sample_prediction(),
                    }
                ],
                "failed_items": [
                    {
                        "index": 1,
                        "id": "row-002",
                        "task_id": None,
                        "stage": "STAGE_FAILED",
                        "error": "Upstream error",
                    }
                ],
            }
            code, out2, err2 = self._run_cli(["status", "blk_123"], db_path=db, client=client)
            self.assertEqual(code, 0, err2)
            self.assertIn("**Article:** https://example.com/1", out2)
            self.assertIn("150 words scanned", out2)
            self.assertIn("### Failed items", out2)
            self.assertIn("- https://example.com/2: Upstream error", out2)

            # JSON output omits passages unless requested
            code, out_json, err3 = self._run_cli(["report", "blk_123", "--json"], db_path=db)
            self.assertEqual(code, 0, err3)
            parsed = json.loads(out_json)
            self.assertNotIn("windows", parsed["items"][0]["result"])
            self.assertNotIn("text", parsed["items"][0]["result"])

    def test_dry_run_skips_api_client_and_counts_units(self):
        with tempfile.TemporaryDirectory() as td:
            db = Path(td) / "history.db"
            lines = "\n".join(
                [
                    json.dumps({"source": "https://example.com/1", "text": make_words(105, "a")}),
                    json.dumps({"source": "https://example.com/2", "text": make_words(250, "b")}),
                ]
            )
            # Passing no client_factory ensures dry-run never touches API key or SDK
            code, out, err = self._run_cli(["check", "--dry-run", "--json"], db_path=db, stdin_text=lines)
            self.assertEqual(code, 0, err)
            data = json.loads(out)
            self.assertEqual(data["mode"], "bulk")
            self.assertEqual(data["total_units"], 5)  # ceil(105/100)=2 + ceil(250/100)=3

    def test_plain_text_file_input(self):
        with tempfile.TemporaryDirectory() as td:
            db = Path(td) / "history.db"
            txt = Path(td) / "draft.txt"
            txt.write_text(make_words(130, "draft"), encoding="utf-8")
            client = FakeClient()

            code, out, err = self._run_cli(
                ["check", "--file", str(txt), "--source", "my-draft.txt"],
                db_path=db,
                client=client,
            )
            self.assertEqual(code, 0, err)
            self.assertIn("**Source:** my-draft.txt", out)
            self.assertIn("130 words scanned", out)


if __name__ == "__main__":
    unittest.main()
