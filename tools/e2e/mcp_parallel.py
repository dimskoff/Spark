"""MCP: a slow tool does not hold back the next request, and inspection returns one run as state plus picture.

The server reads stdin one line at a time but answers tool calls that spawn a child process on worker threads. This
script writes a slow render and a fast guide request together and requires the guide answer to arrive first, then
checks that `spark_inspect` with `screenshot: true` describes the same seed, frame and viewport as the PNG it returns.
"""

import json
import os
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


def main():
    spark = sys.argv[1]
    work = Path(tempfile.mkdtemp(prefix="spark-mcp-parallel-"))
    game = work / "game"
    env = dict(os.environ)
    try:
        create = subprocess.run([spark, "new", str(game), "--template", "scene"],
                                cwd=work, env=env, capture_output=True, encoding="utf-8", errors="replace", timeout=90)
        require(create.returncode == 0, f"spark new failed:\n{create.stdout}\n{create.stderr}")

        proc = subprocess.Popen([spark, "mcp"], cwd=work, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace", bufsize=1)
        answers = queue.Queue()

        def read_stdout():
            for line in proc.stdout:
                if line.strip():
                    answers.put((time.monotonic(), json.loads(line)))

        threading.Thread(target=read_stdout, daemon=True).start()

        def send(message):
            proc.stdin.write(json.dumps(message) + "\n")
            proc.stdin.flush()

        def send_call(request_id, name, arguments):
            send({"jsonrpc": "2.0", "id": request_id, "method": "tools/call",
                  "params": {"name": name, "arguments": arguments}})

        def read_answer(wanted):
            started = time.monotonic()
            while True:
                at, answer = answers.get(timeout=120)
                if answer.get("id") == wanted:
                    return at, answer
                require(time.monotonic() - started < 120, f"no answer to request {wanted}")

        try:
            send({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                  "params": {"protocolVersion": "2025-06-18"}})
            _, handshake = read_answer(1)
            require(handshake["result"]["serverInfo"]["name"] == "spark", "initialize failed")

            meta = {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}
            send({"jsonrpc": "2.0", "id": 5, "method": "server/discover", "params": {"_meta": meta}})
            _, discovered = read_answer(5)
            discovery = discovered["result"]
            require(discovery["resultType"] == "complete" and "2026-07-28" in discovery["supportedVersions"],
                    f"modern discovery failed: {discovered}")
            require(discovery["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "spark",
                    f"the discovery result omitted server identity: {discovered}")
            send({"jsonrpc": "2.0", "id": 6, "method": "tools/call",
                  "params": {"_meta": meta, "name": "spark_map", "arguments": {"path": str(game), "frames": 0, "summary": True}}})
            _, mapped = read_answer(6)
            require(mapped["result"]["resultType"] == "complete" and mapped["result"]["structuredContent"]["ok"],
                    f"a modern worker reply failed: {mapped}")
            compact = mapped["result"]["structuredContent"]
            require(not ({"objects", "groups", "scripts", "ui"} & compact.keys())
                    and compact["state"]["mode"] == "headless" and compact["state"]["source"] == "project_files"
                    and compact["summary"]["total"] == sum(compact["summary"]["roles"].values()),
                    f"spark_map summary returned the wrong shape or counts: {compact}")
            send({"jsonrpc": "2.0", "id": 7, "method": "tools/list",
                  "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "1900-01-01"}}})
            _, unsupported = read_answer(7)
            require(unsupported["error"]["code"] == -32022
                    and "2026-07-28" in unsupported["error"]["data"]["supported"],
                    f"expected supported versions in the error: {unsupported}")

            # Both requests in one write: the render takes seconds, the guide needs no child process.
            sent_at = time.monotonic()
            send_call(2, "spark_screenshot", {"path": str(game), "frames": 3, "size": "320x180", "seed": 1})
            send_call(3, "spark_guide", {"topic": "agents"})
            first_at, first = answers.get(timeout=120)
            second_at, second = answers.get(timeout=120)
            order = [first["id"], second["id"]]
            require(order == [3, 2], f"the fast answer must come first while the render runs, got {order}")
            require(second["result"]["isError"] is False, f"the screenshot failed: {second}")

            content = second["result"]["content"]
            require(any(part["type"] == "image" and len(part["data"]) > 100 for part in content),
                    "spark_screenshot returned no PNG")
            shot = json.loads(content[0]["text"])
            require(shot["run"]["seed"] == 1, f"the run seed is not reported: {shot.get('run')}")
            require(shot["run"]["frame"] == 3, f"the run frame is not the rendered one: {shot.get('run')}")
            require(shot["run"]["viewport"] == [320, 180], f"the viewport is not reported: {shot.get('run')}")

            # One headless run gives both the state and the picture of the same frame.
            send_call(4, "spark_inspect",
                      {"path": str(game), "frames": 5, "seed": 7, "size": "320x180", "screenshot": True})
            _, inspected = read_answer(4)
            require(inspected["result"]["isError"] is False, f"spark_inspect failed: {inspected}")
            parts = inspected["result"]["content"]
            require(any(part["type"] == "image" and len(part["data"]) > 100 for part in parts),
                    "spark_inspect did not return the picture")
            state = json.loads(parts[0]["text"])
            require(state["frames"] == 5 and state["run"]["frame"] == 5, f"wrong frame: {state.get('run')}")
            require(state["run"]["seed"] == 7, f"wrong seed: {state.get('run')}")
            require(state["run"]["viewport"] == [320, 180], f"wrong viewport: {state.get('run')}")
            require(state["screenshot"]["width"] == 320 and state["screenshot"]["height"] == 180,
                    f"the picture size is not reported: {state.get('screenshot')}")
            require(Path(state["screenshot"]["path"]).suffix == ".png", "the picture path is not a PNG")

            print(f"parallel: guide answered after {first_at - sent_at:.2f} s; "
                  f"the render answered after {second_at - sent_at:.2f} s")
            print(f"inspect: seed {state['run']['seed']}, frame {state['run']['frame']}, "
                  f"viewport {state['run']['viewport']}, screenshot {state['screenshot']['width']}x"
                  f"{state['screenshot']['height']}")

            slow_game = work / "slow"
            slow_game.mkdir()
            (slow_game / "main.luau").write_text(
                "local total = 0\nfunction update()\n"
                "    for j = 1, 200000 do total += j end\nend\n", encoding="utf-8")
            # A batch cannot run project calls inline or skip per-member protocol validation. Cancelling its
            # check leaves just the unsupported-version error and the ping, in their original order.
            send([{"jsonrpc": "2.0", "id": 10, "method": "tools/call",
                   "params": {"name": "spark_check", "arguments": {"path": str(slow_game), "frames": 3600}}},
                  {"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 10}},
                  {"jsonrpc": "2.0", "id": 11, "method": "tools/list",
                   "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "1900-01-01"}}},
                  {"jsonrpc": "2.0", "id": 12, "method": "ping"}])
            _, batch = answers.get(timeout=15)
            require(isinstance(batch, list) and [item["id"] for item in batch] == [11, 12]
                    and batch[0]["error"]["code"] == -32022 and batch[1]["result"] == {},
                    f"a cancelled batch member blocked or leaked a reply: {batch}")
            requests = list(range(20, 40))
            for request_id in requests:
                send_call(request_id, "spark_check", {"path": str(slow_game), "frames": 3600})
            send({"jsonrpc": "2.0", "id": 40, "method": "ping"})
            rejected = set()
            while True:
                _, answer = answers.get(timeout=15)
                if answer.get("id") == 40:
                    break
                body = answer.get("result", {}).get("structuredContent", {})
                require(answer.get("id") in requests and body.get("status") == "busy",
                        f"expected a queue-full reply before ping, got {answer}")
                rejected.add(answer["id"])
            require(len(rejected) >= 8, f"20 calls must exceed the worker and queue budget: {len(rejected)} rejected")
            accepted = [request_id for request_id in requests if request_id not in rejected]
            require(len(accepted) > 4, "no queued calls left for the cancellation check")
            # Do not cancel a running request first. Its released worker would mask a stale queue entry.
            send({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": accepted.pop()}})
            send_call(42, "spark_check", {"path": str(slow_game), "frames": 3600})
            send({"jsonrpc": "2.0", "id": 43, "method": "ping"})
            _, ack = answers.get(timeout=15)
            require(ack.get("id") == 43, f"cancelling only a queued call did not free its slot: {ack}")
            for request_id in [*accepted, 42]:
                send({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": request_id}})

            send_call(41, "spark_check", {"path": str(slow_game), "frames": 0})
            retry_until = time.monotonic() + 15
            while True:
                _, answer = answers.get(timeout=15)
                require(answer.get("id") == 41, f"cancelled tool unexpectedly answered: {answer}")
                body = answer.get("result", {}).get("structuredContent", {})
                if body.get("status") != "busy":
                    require(body.get("ok"), f"check after cancellation failed: {answer}")
                    break
                require(time.monotonic() < retry_until, "cancelled requests did not free the queue")
                time.sleep(0.1)
                send_call(41, "spark_check", {"path": str(slow_game), "frames": 0})
            print(f"queue: rejected {len(rejected)} extra requests and cancelled the rest")
        finally:
            proc.stdin.close()
            proc.wait(timeout=30)
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # noqa: BLE001 - the gate wants one clear line, not a traceback
        print(f"mcp_parallel: {error}", file=sys.stderr)
        sys.exit(1)
