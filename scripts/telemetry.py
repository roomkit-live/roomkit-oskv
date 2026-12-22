#!/usr/bin/env python3
"""Read a local OSKV session, in milliseconds. Python standard library only."""

import argparse
from collections import defaultdict
import json
from math import ceil
import os
from pathlib import Path
from statistics import median
import sys


SCHEMAS = (1, 2)


def load(path):
    """Return the session header and its rows in time order."""
    with path.open("rb") as source:
        header = json.loads(source.readline())
        if header.get("event") != "session" or header.get("schema") not in SCHEMAS:
            raise ValueError("Expected OSKV telemetry schema 1 or 2")
        closed = None
        rows = []
        for line in source:
            if not line.endswith(b"\n"):
                break  # The writer may be flushing a row right now.
            row = json.loads(line)
            if row["event"] == "closed":
                closed = row
            else:
                rows.append(row)
    if closed is None:
        print("Open or interrupted session. Results may be incomplete.", file=sys.stderr)
    elif closed["dropped"]:
        print(f"Incomplete trace. {closed['dropped']} events dropped.", file=sys.stderr)
    return header, sorted(rows, key=lambda r: r["at_us"])


def default_folder(platform=sys.platform, environ=os.environ, home=None):
    """Where OSKV writes traces: the user's Library on macOS, XDG state on Linux,
    local application data on Windows."""
    home = Path.home() if home is None else home
    if platform.startswith("linux"):
        state = environ.get("XDG_STATE_HOME", "")
        base = Path(state) if os.path.isabs(state) else home / ".local/state"
        return base / "oskv/telemetry"
    if platform == "win32":
        local = environ.get("LOCALAPPDATA")
        base = Path(local) if local else home / "AppData/Local"
        return base / "RoomKit/OSKV/data/telemetry"
    return home / "Library/Logs/OSKV/telemetry"


def describe(header, rows):
    """Name the build, platform and review setting the trace was recorded with."""
    if header["schema"] == 1:
        return "Build, platform and settings unknown (schema 1)."
    review = header["config"]["review"]
    line = (f"Build {header['build'] or 'unknown'}  ·  {header['platform']}  ·  "
            f"review {'on' if review else 'off'} when the file opened")
    # Each command marks the review mode it actually ran with.
    marks = {r["event"] for r in rows if r["event"] in ("job.review", "job.auto")}
    if marks - {"job.review" if review else "job.auto"}:
        line += ", changed during the session"
    return line


def interval(row):
    end = row["at_us"]
    return end - row.get("duration_us", 0), end


def overlap(intervals, minimum=2):
    """Wall time covered by at least minimum intervals, even for 3+ requests."""
    edges = [(t, change) for a, b in intervals if a < b for t, change in ((a, 1), (b, -1))]
    total = last = count = 0
    for time, change in sorted(edges):
        if count >= minimum:
            total += time - last
        last = time
        count += change
    return total


def ms(us):
    return "—" if us is None else f"{us / 1000:.1f}"


def phase_times(rows, start, end):
    """Clip concurrent work to this one gap. Phase times can overlap."""
    phases = defaultdict(list)
    for row in rows:
        if row["event"] in ("provider", "context", "llm", "decision", "frame.wait", "validate",
                            "approval", "dispatch", "observe", "commit.wait", "exit.wait"):
            a, b = interval(row)
            if b > start and a < end:
                phases[row["event"]].append((max(a, start), min(b, end)))
    return {key: overlap(spans, 1) for key, spans in phases.items()}


def summarize(rows):
    times = {}
    for r in rows:
        times.setdefault(r["event"], r["at_us"])
    inputs = [r for r in rows if r["event"] in ("input.sent", "input.live")]
    calls = sum(r["first_in_call"] for r in inputs)
    calls += sum(r["event"] in ("observed", "hang_up") for r in rows)
    models = [interval(r) for r in rows if r["event"] == "llm"]
    start, end = times.get("speech.start"), times.get("speech.end")
    first = inputs[0]["at_us"] if inputs else None

    def diff(a, b):
        return None if a is None or b is None else b - a

    def during(spans, a, b):
        if a is None or b is None:
            return None
        return overlap(((max(x, a), min(y, b)) for x, y in spans), 1)

    approvals = [interval(r) for r in rows if r["event"] == "approval"]
    origin = start if start is not None else times.get("text")
    terminal = ("job.ok", "job.error", "hang_up", "stop", "incorporated",
                "continued", "merged", "discarded", "empty", "job.closed")
    status = next((key for key in terminal if key in times), "unfinished")
    visible = next((r["at_us"] for r in rows
                    if r["event"] in ("aim", "aim.live", "approval.shown", "input.begin")), None)
    return {
        "status": status,
        "mode": "voice" if "voice" in times else "text",
        "onset": diff(origin, first),
        "end": diff(end, first),
        "cue": diff(end, visible),
        "begin": diff(end, times.get("input.begin")),
        "first_partial": diff(start, times.get("stt.partial")),
        "stt_model": during(models, times.get("stt.audio_end"), times.get("stt.ready")),
        "proposals": sum(r["event"] == "llm.proposal" for r in rows),
        "previews": sum(r["event"] == "llm.preview" for r in rows),
        "silence": diff(end, times.get("speech.endpoint")),
        "final": diff(times.get("speech.endpoint"), times.get("stt.final")),
        "approval": during(approvals, origin, first),
        "early": during(models, start, end),
        "parallel": overlap(models),
        "calls": calls,
        "inputs": inputs,
        "models": len(models),
        "origin": origin,
        "speech_end": end,
        "selected": len({r["request"] for r in rows
                         if r["event"] in ("input.live", "preview.ready", "preview.won")}),
    }


def usage_summary(rows):
    """Show the known subtotal. An older trace has no usage to reconstruct."""
    samples = {r["request"]: r["usage"] for r in rows if r["event"] == "llm.usage"}
    if not samples:
        return None
    requests = {r["request"] for r in rows if r["event"] == "llm"} | samples.keys()
    entries = list(samples.values())
    previews = [u for u in entries if u["preview"]]

    def amount(group):
        priced = [u["estimated_usd"] for u in group if u["estimated_usd"] is not None]
        return f"${sum(priced):.8f}" if priced else "—"

    def tokens(key):
        return sum(u[key] for u in entries)

    priced = sum(u["estimated_usd"] is not None for u in entries)
    preview_priced = sum(u["estimated_usd"] is not None for u in previews)
    label = "API equivalent" if any(u["access"] == "chat_gpt" for u in entries) else "API estimate"
    return (f"uncached {tokens('input_tokens')}  cached {tokens('cache_read_input_tokens')}  "
            f"output {tokens('output_tokens')}  ·  {label} USD {amount(entries)} "
            f"({priced}/{len(requests)} priced)  ·  previews incl. {amount(previews)} "
            f"({preview_priced}/{len(previews)} priced)")


def report(rows, detailed=False):
    turns = defaultdict(list)
    for r in rows:
        if r["turn"]:
            turns[r["turn"]].append(r)
    if not turns:
        print("No commands recorded.")
        return
    latencies = []
    print("All times in ms. First gesture uses the driver receipt. Negative means before speech ended.")
    if detailed:
        print("Phases overlap. 'llm' includes background work. 'decision' measures the worker wait.")
    for turn, events in turns.items():
        s = summarize(events)
        print(f"\n#{turn} {s['mode']}  {s['status']}  ·  model calls {s['models']}  ·  "
              f"previews {s['previews']} ({s['selected']} used)  ·  proposals {s['proposals']}  ·  "
              f"tools executed {s['calls']}  ·  gestures {len(s['inputs'])}")
        usage = usage_summary(events)
        if usage:
            print(f"  {usage}")
        if s["mode"] == "voice":
            print(f"  start → first partial {ms(s['first_partial'])}    end → first target or input {ms(s['cue'])}")
            print(f"  speech start → first gesture {ms(s['onset'])}    "
                  f"speech end → driver start {ms(s['begin'])}    end → first gesture {ms(s['end'])}")
            print(f"  end → endpoint {ms(s['silence'])}    endpoint → final STT {ms(s['final'])}    "
                  f"model during speech {ms(s['early'])}    model during final STT {ms(s['stt_model'])}")
            if s["end"] is not None:
                latencies.append(s["end"])
        else:
            print(f"  submit → first gesture {ms(s['onset'])}")
        print(f"  approval before first gesture {ms(s['approval'])}    concurrent model calls {ms(s['parallel'])}")
        previous = None
        for r in s["inputs"]:
            gap = ms(r["at_us"] - previous) if previous is not None else "—"
            print(f"  {ms(r['at_us']):>10}  {r['tool']:<14} gap {gap:>8}"
                  + ("  live" if r["event"] == "input.live" else ""))
            if detailed:
                start = previous
                if start is None:
                    start = s["speech_end"]
                    if start is None or start > r["at_us"]:
                        start = s["origin"]
                if start is not None:
                    phases = phase_times(events, start, r["at_us"])
                    print(" " * 12 + "  ".join(f"{k} {ms(v)}" for k, v in phases.items()))
            previous = r["at_us"]
    parallel = overlap(interval(r) for r in rows if r["event"] == "llm")
    print(f"\nSession · concurrent model calls {ms(parallel)} ms")
    usage = usage_summary(rows)
    if usage:
        print(f"Session · {usage}")
    else:
        print("No token or cost counters in this trace.")
    if latencies:
        p95 = sorted(latencies)[ceil(0.95 * len(latencies)) - 1]
        print(f"Speech end → first gesture incl. approval · n={len(latencies)}  "
              f"median {ms(median(latencies))} ms  p95 {ms(p95)} ms")


def timeline(rows):
    print("\nStart ms      End ms     Duration   Turn   Request   Event")
    for r in sorted(rows, key=lambda item: interval(item)[0]):
        a, b = interval(r)
        extra = r.get("tool", r.get("value", ""))
        if r["event"] == "llm.usage":
            u = r["usage"]
            cost = u["estimated_usd"]
            price = f"${cost:.8f}" if cost is not None else "—"
            effort = f" effort {u['effort']}" if "effort" in u else ""
            extra = (f"{u['model']} {u['access']}{effort}  in {u['input_tokens']}  "
                     f"cached {u['cache_read_input_tokens']}  out {u['output_tokens']}  USD {price}")
        print(f"{ms(a):>10} {ms(b):>10} {ms(r.get('duration_us')):>10} "
              f"{r['turn']:>6} {r['request']:>9}   {r['event']} {extra}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path, nargs="?", help="JSONL file (default: newest local session)")
    parser.add_argument("--timeline", action="store_true", help="include all overlapping intervals")
    args = parser.parse_args()
    folder = default_folder()
    path = args.file or max(folder.glob("oskv-*.jsonl"), default=None)
    if not path:
        parser.error("No local sessions found. Enable Local telemetry in General first.")
    try:
        header, data = load(path)
        print(path)
        print(describe(header, data))
        report(data, args.timeline)
        if args.timeline:
            timeline(data)
    except (OSError, ValueError, KeyError) as error:
        parser.error(str(error))
