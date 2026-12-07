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
