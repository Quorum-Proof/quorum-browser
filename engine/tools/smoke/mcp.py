"""Run a synthetic document through the actual stdio server. No network."""
import json
from pathlib import Path
import re
import selectors
import subprocess
import sys
from urllib.parse import quote

html = """<!doctype html><title>Workshop</title><body>
<style>.hidden{display:none}</style><p class=hidden>not-visible</p>
<button id=run>Start</button><p id=result>ready</p>
<a href="https://example.test/guide">Guide</a>
<table><tr><td>sample-row</td></tr></table>
<script>document.querySelector('button').addEventListener('click', () => {
  document.getElementById('result').textContent = 'working';
  setTimeout(() => document.getElementById('result').textContent = 'action-finished', 90);
});</script></body>"""

with subprocess.Popen([Path(sys.argv[1]).resolve(), "mcp"], stdin=subprocess.PIPE,
                      stdout=subprocess.PIPE, text=True) as proc:
    seq = 0
    poll = selectors.DefaultSelector()
    poll.register(proc.stdout, selectors.EVENT_READ)

    def send(method, params, notify=False):
        global seq
        seq += 1
        request = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notify:
            request["id"] = seq
        print(json.dumps(request), file=proc.stdin, flush=True)
        if notify:
            return
        if not poll.select(12):
            raise TimeoutError(method)
        line = proc.stdout.readline()
        if not line:
            raise RuntimeError("MCP process stopped early")
        reply = json.loads(line)
        assert reply["id"] == seq and "error" not in reply, str(reply)[:300]
        return reply["result"]

    def tool(name, **args):
        data = send("tools/call", {"name": name, "arguments": args})
        assert not data.get("isError"), str(data)[:300]
        return data["content"][0]["text"]

    try:
        hello = send("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                    "clientInfo": {"name": "local-check", "version": "1"}})
        assert hello["serverInfo"]["name"] == "anvil-mcp"
        send("notifications/initialized", {}, True)
        tools = send("tools/list", {})["tools"]
        reads = next(t for t in tools if t["name"] == "read")
        assert set(reads["inputSchema"]["properties"]["format"]["enum"]) == {
            "text", "html", "markdown", "snapshot", "links", "tables"}
        opened = tool("open", url="data:text/html;charset=utf-8," + quote(html), wait="settled")
        tab = re.search(r"tab: (t\d+)", opened).group(1)
        snapshot = tool("read", tab=tab, format="snapshot")
        line = next(x for x in snapshot.splitlines() if "button" in x and "[ref=n" in x)
        target = re.search(r"\[ref=(n\d+)\]", line).group(1)
        tool("click", tab=tab, target=target)
        tool("wait_for", tab=tab, selector="#result", settled=True, timeout_ms=3000)
        for fmt, marker in [("text", "action-finished"), ("markdown", "Guide"),
                            ("links", "https://example.test/guide"), ("tables", "sample-row"),
                            ("html", "not-visible")]:
            data = tool("read", tab=tab, format=fmt)
            # A data URL contains the original source. Assert on the body alone.
            body = "\n".join(s for s in data.splitlines() if "data:text/html" not in s)
            assert marker in body, (fmt, body[:260])
            if fmt == "text":
                assert "not-visible" not in body and "working" not in body
        tool("close", tab=tab)
        print("PASS stdio initialize, 6 read formats, snapshot ref click, selector plus settle, close")
    finally:
        poll.close()
        proc.stdin.close()
        try:
            proc.wait(3)
        except subprocess.TimeoutExpired:
            proc.terminate()
