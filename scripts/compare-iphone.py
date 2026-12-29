"""Summarize a local AgentMobile A/B export. No device, network or output files."""
import argparse
import csv
import json
from collections import defaultdict
from pathlib import Path
from statistics import median


def ratio(value, count):
    return round(value / count, 3) if count else None


def summarize(rows):
    meta = rows[0]
    samples = [r for r in rows if r["event"] == "sample"]
    events = {r["event"] for r in rows}
    times = {}
    for r in rows:
        if r["elapsed_ms"]:
            times.setdefault(r["event"], int(r["elapsed_ms"]))

    def delta(start, finish):
        if start in times and finish in times and times[finish] >= times[start]:
            return times[finish] - times[start]
        return None

    def total(key, source=samples):
        return sum(int(row[key]) for row in source)

    # Include zero-frame intervals with mouse motion. Exclude idle and recovery.
    motion = [r for r in samples if int(r["mouse_move"]) > 0]
    # CPU readings come from the desktop at receipt, not the worker's clock.
    # Skip startup, missing readings, and samples delivered in a single tick.
    cpu_ms = wall_ms = 0
    for before, after in zip(samples, samples[1:]):
        if not int(after["mouse_move"]) or not before["worker_cpu_ms"] or not after["worker_cpu_ms"]:
            continue
        cpu = int(after["worker_cpu_ms"]) - int(before["worker_cpu_ms"])
        wall = int(after["elapsed_ms"]) - int(before["elapsed_ms"])
        if cpu >= 0 and wall > 0:
            cpu_ms += cpu
            wall_ms += wall
    first = max((int(r["first_draw_us"]) for r in samples), default=0)
    feedback = next((r["value"] for r in reversed(rows) if r["event"] == "feedback"), None)
    route = next((r["event"] for r in rows if r["event"] in
                  {"video_independent", "video_display", "video_parent"}), None)
    # A user retry after a stopped Rust transport may succeed through Apple.
    # Attribute each ready event in order, not to the first attempted handshake.
    selected = "apple" if meta["group"] in ("A", "A_alt") else None
    connections = []
    for row in rows:
        event = row["event"]
        if event in {"apple_selected", "apple_retry"}:
            selected = "apple"
        elif event in {"rust_handshake", "mux_version"}:
            selected = "rust"
        elif event == "touch_ready":
            connections.append(selected)
    mux = connections[-1] if connections else None
    errors = sorted(e for e in events if e.endswith(("_error", "_offline", "_failed", "_timeout"))
                    or e in {"timeout", "worker_exception", "bad_sample", "parent_blocked", "independent_missing"})
    exited = any(r["event"] == "exit" and r["value"] == "0" for r in rows)
    report = {
        "run": meta["run"], "plan": meta["plan"], "observed_video": route,
        "touch_ready_mux": mux, "rust_attempt": "rust_attempt" in events,
        "touch_connections": connections, "decoded": total("frames_decoded"), "draws": total("draws"),
        "transport_events": [(r["elapsed_ms"], r["event"], r["value"]) for r in rows
                             if r["event"].startswith(("apple_", "mux_", "rust_", "touch_", "restore_"))],
        "errors": errors, "exit_zero": exited, "complete": "exit" in events,
        "same_ready": "same_ready" in events, "cycle_attempt": "cycle_attempt" in events,
        "feedback": feedback, "first_draw_worker_ms": first / 1000 if first else None,
        "touch_startup_ms": delta("begin", "touch_ready"),
        "restore_ms": delta("restore_begin", "restored"),
        "close_to_ready_ms": delta("preview_end", "same_ready"),
        "motion_intervals": len(motion), "motion_ms": total("interval_us", motion) / 1000,
        "motion_worker_cpu_cores": ratio(cpu_ms, wall_ms),
        "motion_draw_fps": ratio(total("draws", motion) * 1_000_000, total("interval_us", motion)),
        "motion_decode_ms": ratio(total("decode_total_us", motion), total("decode_calls", motion) * 1000),
        "motion_gap_gt50ms": total("gaps_gt50ms", motion),
        "motion_max_gap_ms": max((int(r["gap_max_us"]) / 1000 for r in motion), default=None),
        "worker_peak_mib": max((round(int(r["worker_rss_bytes"]) / 1048576, 1)
                                for r in samples if r["worker_rss_bytes"]), default=None),
        "hid_write_ms": ratio(total("hid_total_us"), total("hid_calls") * 1000),
        "inputs": {k: total(k) for k in ("mouse_down", "mouse_move", "mouse_up",
                                        "hid_down", "hid_move", "hid_up", "hid_fail", "queue_full")},
        "sizes": sorted({(r["source_w"], r["source_h"], r["draw_w"], r["draw_h"])
                         for r in samples if int(r["draws"]) > 0})
    }
    return report


def compare(source):
    attempts = defaultdict(list)
    for row in csv.DictReader(source):
        if None in row or None in row.values():
            raise ValueError("Incomplete row in export")
        attempts[row["run"]].append(row)
    groups = defaultdict(list)
    for rows in attempts.values():
        meta = rows[0]
        groups[meta["app"], meta["model"], meta["ios"], meta["group"]].append(summarize(rows))
    result = []
    for (app, model, ios, arm), runs in sorted(groups.items()):
        stats = {}
        for key in ("first_draw_worker_ms", "touch_startup_ms", "restore_ms", "close_to_ready_ms",
                    "motion_draw_fps", "motion_decode_ms", "hid_write_ms", "motion_worker_cpu_cores", "worker_peak_mib"):
            values = [r[key] for r in runs if r[key] is not None]
            stats[key] = {"n": len(values), "median": median(values) if values else None}
        result.append(dict(app=app, model=model, ios=ios, group=arm, attempts=len(runs),
                           with_picture=sum(r["first_draw_worker_ms"] is not None for r in runs),
                           with_touch_connection=sum(bool(r["touch_ready_mux"]) for r in runs),
                           same_ready=sum(r["same_ready"] for r in runs), stats=stats, runs=runs))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path)
    args = parser.parse_args()
    with args.csv.open(encoding="utf-8-sig", newline="") as stream:
        print(json.dumps(compare(stream), indent=2, ensure_ascii=False))
