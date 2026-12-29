"""Offline fixtures for the Windows comparison CSV. Run with Python unittest."""
import csv
import io
import runpy
import unittest
from pathlib import Path

compare = runpy.run_path(str(Path(__file__).with_name("compare-iphone.py")))["compare"]


class ComparisonTest(unittest.TestCase):
    def test_motion_and_recovery(self):
        base = dict(run="1", app="test", model="test", ios="18", group="B", plan="parent_graceful",
                    event="sample", elapsed_ms=0, value="", worker_cpu_ms="", worker_rss_bytes="")
        for key in ("first_draw_us frames_decoded interval_us mouse_down mouse_move mouse_up draws decode_calls "
                    "decode_total_us gaps_gt50ms gap_max_us hid_down hid_move hid_up hid_fail "
                    "hid_calls hid_total_us queue_full source_w source_h draw_w draw_h").split():
            base[key] = 0
        stream = io.StringIO()
        writer = csv.DictWriter(stream, fieldnames=base)
        writer.writeheader()

        def emit(event, ms, **data):
            writer.writerow(dict(base, event=event, elapsed_ms=ms, **data))

        emit("begin", 0)
        emit("rust_attempt", 10)
        emit("rust_handshake", 20)
        emit("touch_ready", 30)
        emit("sample", 1000, interval_us=1000000, draws=50, mouse_move=5, worker_cpu_ms=100, first_draw_us=50000)
        emit("sample", 61000, interval_us=60000000, worker_cpu_ms=900)
        emit("sample", 62000, interval_us=1000000, mouse_move=3, worker_cpu_ms=1400)
        emit("preview_end", 62500)
        emit("exit", 63000, value="0")
        emit("same_ready", 64000)
        emit("feedback", "", value="0/0/0")
        emit("feedback", "", value="1/1/1")
        base["run"] = "2"
        emit("begin", 0)
        emit("rust_attempt", 40)
        emit("rust_failed", 80)
        emit("exit", 90, value="0")
        base["run"] = "3"
        emit("begin", 0)
        stream.seek(0)
        group, = compare(stream)
        success, failed, partial = group["runs"]
        self.assertEqual(group["attempts"], 3)
        self.assertEqual(group["with_touch_connection"], 1)
        self.assertEqual(success["feedback"], "1/1/1")
        self.assertEqual(success["close_to_ready_ms"], 1500)
        self.assertEqual(success["touch_ready_mux"], "rust")
        self.assertEqual(group["stats"]["motion_draw_fps"], {"n": 1, "median": 25})
        self.assertEqual(success["motion_worker_cpu_cores"], 0.5)
        self.assertIsNone(failed["touch_ready_mux"])
        self.assertTrue(failed["exit_zero"])
        self.assertIn("rust_failed", failed["errors"])
        self.assertFalse(partial["complete"])

    def test_manual_retry_uses_final_connected_route(self):
        stream = io.StringIO(
            "run,app,model,ios,group,plan,elapsed_ms,event,value\n"
            "1,test,test,27,B,parent,0,begin,\n"
            "1,test,test,27,B,parent,1,rust_handshake,\n"
            "1,test,test,27,B,parent,2,mux_version,2\n"
            "1,test,test,27,B,parent,3,touch_ready,\n"
            "1,test,test,27,B,parent,4,mux_read_error,-5\n"
            "1,test,test,27,B,parent,5,touch_offline,\n"
            "1,test,test,27,B,parent,6,mux_stopped,\n"
            "1,test,test,27,B,parent,7,apple_retry,\n"
            "1,test,test,27,B,parent,8,touch_ready,\n"
        )
        run = compare(stream)[0]["runs"][0]
        self.assertEqual(run["touch_ready_mux"], "apple")
        self.assertEqual(run["touch_connections"], ["rust", "apple"])
        self.assertIn(("4", "mux_read_error", "-5"), run["transport_events"])
        self.assertFalse(run["complete"])
