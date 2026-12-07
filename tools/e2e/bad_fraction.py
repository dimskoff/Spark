"""Print bad_fraction from the JSON-RPC response for one id: the gate's evidence that a diff ran."""

import json
import sys


def main(path, request_id):
    with open(path, encoding="utf-8") as stream:
        lines = [line for line in stream if '"id":' + request_id in line]
    if len(lines) != 1:
        raise SystemExit(f"expected one JSON-RPC response for id {request_id} in {path}, found {len(lines)}")
    body = json.loads(lines[0])
    if body.get("result", {}).get("isError"):
        raise SystemExit(f"id {request_id} is an error: {body}")
    inner = json.loads(body["result"]["content"][0]["text"])
    print(inner["bad_fraction"])


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
