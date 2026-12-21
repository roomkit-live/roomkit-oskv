"""Regression checks for the offline session reader."""

import unittest

from telemetry import overlap, phase_times, summarize, usage_summary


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
