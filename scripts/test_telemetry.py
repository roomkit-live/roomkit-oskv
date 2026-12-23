"""Regression checks for the offline session reader."""

import json
from pathlib import Path
import tempfile
import unittest

from telemetry import (bench_runs, bench_table, default_folder, describe, load, overlap,
                       phase_times, summarize, usage_summary)


def row(event, at, **fields):
    return {"event": event, "at_us": at, "request": 1, **fields}


class SessionTests(unittest.TestCase):
    def test_early_click_and_sequence_are_counted_once(self):
        events = [
            row("speech.start", 10),
            row("voice", 15),
            row("llm", 80, duration_us=40),
            row("llm.proposal", 80),
            row("input.live", 90, first_in_call=True),
            row("speech.end", 110),
            row("input.live", 130, first_in_call=False),
            row("speech.endpoint", 145),
            row("stt.final", 150),
            row("llm.proposal", 157),  # unused speculation
            row("observed", 200),
        ]
        result = summarize(events)
        self.assertEqual(result["onset"], 80)
        self.assertEqual(result["end"], -20)
        self.assertEqual(result["early"], 40)
        self.assertEqual(result["silence"], 35)
        self.assertEqual(result["final"], 5)
        self.assertEqual(result["proposals"], 2)
        self.assertEqual(result["calls"], 2)  # click_sequence + observe

    def test_late_speculation_only_counts_inside_the_current_gap(self):
        rows = [
            row("llm", 160, duration_us=130),
            row("llm", 105, duration_us=30, request=2),
            row("dispatch", 110, duration_us=15),
            row("dispatch", 120, duration_us=8),
        ]
        self.assertEqual(phase_times(rows, 50, 110), {"llm": 60, "dispatch": 15})

    def test_concurrent_time_is_wall_time(self):
        self.assertEqual(overlap([(10, 100), (12, 40), (15, 95), (105, 120)]), 83)
        self.assertEqual(overlap([(20, 30), (10, 20)]), 0)

    def test_a_cancelled_proposal_is_not_a_gesture(self):
        s = summarize([row("voice", 12), row("llm.proposal", 20), row("job.closed", 30)])
        self.assertIsNone(s["end"])
        self.assertEqual(s["calls"], 0)

    def test_refused_replies_are_listed_with_their_reason_and_tool(self):
        s = summarize([row("text", 5), row("llm.refused.effect", 20, tool="click"),
                       row("llm.refused.tool", 30), row("llm.proposal", 40), row("job.ok", 50)])
        self.assertEqual(s["refused"], [("effect", "click"), ("tool", "unknown")])
        self.assertEqual(s["status"], "job.ok")

    def test_approval_after_first_action_cannot_inflate_startup(self):
        s = summarize([
            row("text", 10),
            row("approval", 28, duration_us=12),
            row("input.sent", 30, first_in_call=True),
            row("approval", 78, duration_us=22),
        ])
        self.assertEqual(s["onset"], 20)
        self.assertEqual(s["approval"], 12)
        self.assertIsNone(s["end"])

    def test_cost_uses_request_ids_and_keeps_missing_usage_visible(self):
        usage = dict(input_tokens=100, cache_read_input_tokens=900, output_tokens=10,
                     estimated_usd=0.000195, preview=True, access="chat_gpt")
        rows = [row("llm", 20), row("llm", 21, request=2)]
        self.assertIsNone(usage_summary(rows))
        rows.extend([row("llm.usage", 20, usage=usage), row("llm.usage", 20, usage=usage),
                     row("llm.usage", 21, request=2, usage=dict(usage, estimated_usd=None,
                         input_tokens=0, cache_read_input_tokens=0, output_tokens=0, preview=False))])
        line = usage_summary(rows)
        self.assertIn("uncached 100  cached 900  output 10", line)
        self.assertIn("API equivalent USD $0.00019500 (1/2 priced)", line)
        self.assertIn("previews incl. $0.00019500 (1/1 priced)", line)


def header(schema=2, **fields):
    base = {"event": "session", "schema": schema, "version": "0.2.0", "unix_us": 1}
    if schema == 2:
        base |= {"build": "850efa9c1d2e", "platform": "linux-gnome", "config": {"review": False}}
    return base | fields


class HeaderTests(unittest.TestCase):
    def read(self, first):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "oskv-1.jsonl"
            lines = [first, row("job.auto", 5, turn=1), {"event": "closed", "dropped": 0}]
            path.write_text("".join(json.dumps(line) + "\n" for line in lines))
            return load(path)

    def test_both_schemas_load_and_a_newer_one_is_refused(self):
        for schema in (1, 2):
            first, rows = self.read(header(schema))
            self.assertEqual(first["schema"], schema)
            self.assertEqual([r["event"] for r in rows], ["job.auto"])
        with self.assertRaises(ValueError):
            self.read(header(3))

    def test_schema_1_has_no_build_or_settings(self):
        self.assertEqual(describe(header(1), []), "Build, platform and settings unknown (schema 1).")

    def test_schema_2_names_build_platform_and_review(self):
        line = describe(header(), [row("job.auto", 5)])
        self.assertEqual(line, "Build 850efa9c1d2e  ·  linux-gnome  ·  review off when the file opened")
        self.assertIn("Build unknown", describe(header(build=None), []))

    def test_a_review_change_after_opening_is_reported(self):
        rows = [row("job.auto", 5), row("job.review", 9, turn=2)]
        self.assertTrue(describe(header(), rows).endswith(", changed during the session"))
        on = header(config={"review": True})
        self.assertNotIn("changed", describe(on, [row("job.review", 5)]))

    def test_traces_are_read_where_each_platform_writes_them(self):
        home = Path("/home/ada")
        self.assertEqual(default_folder("linux", {}, home), home / ".local/state/oskv/telemetry")
        self.assertEqual(default_folder("linux", {"XDG_STATE_HOME": "/srv/state"}, home),
                         Path("/srv/state/oskv/telemetry"))
        # XDG ignores a relative path, as the app does.
        self.assertEqual(default_folder("linux", {"XDG_STATE_HOME": "state"}, home),
                         home / ".local/state/oskv/telemetry")
        self.assertEqual(default_folder("darwin", {"XDG_STATE_HOME": "/srv/state"}, Path("/Users/ada")),
                         Path("/Users/ada/Library/Logs/OSKV/telemetry"))
        self.assertEqual(default_folder("win32", {"LOCALAPPDATA": "C:/Users/ada/AppData/Local"}, home),
                         Path("C:/Users/ada/AppData/Local/RoomKit/OSKV/data/telemetry"))
        self.assertEqual(default_folder("win32", {}, home),
                         home / "AppData/Local/RoomKit/OSKV/data/telemetry")


def usage(cost, model="gpt-6.1-terra", effort="low"):
    return {"model": model, "access": "api", "effort": effort, "preview": False,
            "input_tokens": 1000, "cache_read_input_tokens": 0, "output_tokens": 20,
            "estimated_usd": cost}


class BenchTests(unittest.TestCase):
    def write(self, folder, stamp, task, verdict, effort="low", build="850efa9c1d2e"):
        trace = f"oskv-{stamp}.jsonl"
        lines = [header(build=build), row("text", 100, turn=1), row("job.auto", 110, turn=1),
                 row("llm", 300, duration_us=150), row("llm.usage", 300, usage=usage(0.002, effort=effort)),
                 row("input.sent", 700, first_in_call=True),
                 row("llm", 900, duration_us=100), row("llm.usage", 900, usage=usage(0.001, effort=effort)),
                 row("job.ok", 1000), {"event": "closed", "dropped": 0}]
        (Path(folder) / trace).write_text("".join(json.dumps(line) + "\n" for line in lines))
        result = {"schema": 1, "task": task, "variant": "base", "planner": "scripted", "run": 1,
                  "warm": False, "seed": 1, "verdict": verdict,
                  "reason": None if verdict == "pass" else "wrong_state", "approvals": 0,
                  "telemetry": trace}
        (Path(folder) / f"oskv-{stamp}.result.json").write_text(json.dumps(result))

    def test_a_run_counts_from_the_command_and_after_the_last_gesture(self):
        with tempfile.TemporaryDirectory() as folder:
            self.write(folder, 1, "click-one", "pass")
            self.write(folder, 2, "click-one", "fail")
            table = bench_table(bench_runs(Path(folder)))
        line = next(line for line in table.splitlines() if "click-one" in line)
        # First gesture 0.6 ms after the command, end at 0.9, one call after the gesture.
        self.assertEqual(line.split()[:9], ["base", "click-one", "1/2", "0.6", "/", "0.6",
                                            "0.9", "/", "0.9"])
        self.assertIn("fail wrong_state ×1", table)
        self.assertIn("direction, not a measurement", table)
        self.assertIn("$0.003000", line)

    def test_runs_of_another_setup_are_not_mixed(self):
        with tempfile.TemporaryDirectory() as folder:
            self.write(folder, 1, "click-one", "pass")
            self.write(folder, 2, "click-one", "pass", effort="high", build="other")
            runs = bench_runs(Path(folder))
            with self.assertRaisesRegex(ValueError, "build, effort"):
                bench_table(runs)
            self.assertIn("effort high, low", bench_table(runs, mix=True))
