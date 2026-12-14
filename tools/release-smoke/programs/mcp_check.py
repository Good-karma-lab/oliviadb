# SPDX-License-Identifier: Apache-2.0
"""Release smoke: oliviadb-mcp over stdio as an MCP client drives it (newline-delimited
JSON-RPC: initialize, tools/list, a remember and a recall of the text, end of input). docs/mcp.md
tells Claude Desktop and Cursor users to run this binary, so the release archive must carry
a working one.

usage: mcp_check.py OLIVIADB_MCP MEMORY_DIR
"""

import json
import subprocess
import sys

mcp, mem = sys.argv[1], sys.argv[2]
p = subprocess.Popen([mcp, "--dir", mem, "--tenant", "smoke", "--principal", "agent", "--profiles", "read,memory"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
assert p.stdin and p.stdout


def rpc(i, method, params=None):
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params or {}}) + "\n")
    p.stdin.flush()
    line = p.stdout.readline()
    if not line:
        sys.exit("FAIL mcp: the server closed its output")
    m = json.loads(line)
    assert m.get("id") == i and "error" not in m, m
    return m["result"]


init = rpc(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}})
assert init["serverInfo"]["name"] == "oliviadb-mcp", init
p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
p.stdin.flush()
tools = {t["name"] for t in rpc(2, "tools/list")["tools"]}
assert {"memory_remember", "memory_recall"} <= tools, sorted(tools)
r = rpc(3, "tools/call", {"name": "memory_remember", "arguments": {"step_id": "s1", "thread": "t1", "text": "Ann works at Acme in Lisbon.", "entities": ["Ann"]}})
assert not r.get("isError"), r
r = rpc(4, "tools/call", {"name": "memory_recall", "arguments": {"query": "Where does Ann work?"}})
assert not r.get("isError") and "Acme" in json.dumps(r), r
p.stdin.close()
assert p.wait(timeout=10) == 0
