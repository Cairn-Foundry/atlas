# Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Runs the script of a habit, whose only way out is the `atlas` module.

The daemon writes on the standard input what the run needs: the address and the secret of the run,
the memory of the habit, the events that woke it and the script itself.
"""

import http.client
import json
import os
import sys
import traceback
import types
import urllib.parse

# Loaded before the guard, which would refuse what they open the first time.
import collections, datetime, functools, itertools, math, re, statistics, time, zoneinfo  # noqa: E401, F401

sys.dont_write_bytecode = True
sys.stdin.reconfigure(encoding="utf-8")
sys.stdout.reconfigure(encoding="utf-8")
sys.stderr.reconfigure(encoding="utf-8")

run = json.load(sys.stdin)
address = urllib.parse.urlsplit(run["url"])


def call(name, **arguments):
    connection = http.client.HTTPConnection(address.hostname, address.port, timeout=45)
    try:
        body = json.dumps({"call": name, **arguments}).encode("utf-8")
        headers = {"Authorization": "Bearer " + run["token"], "Content-Type": "application/json"}
        connection.request("POST", address.path, body=body, headers=headers)
        response = connection.getresponse()
        answer = json.loads(response.read().decode("utf-8") or "null")
    finally:
        connection.close()
    if response.status >= 400:
        message = answer.get("error") if isinstance(answer, dict) else None
        raise RuntimeError(message or "Atlas answered %d" % response.status)
    return answer


atlas = types.ModuleType("atlas", "What a habit may ask Atlas.")
atlas.merge_requests = lambda: call("merge-requests")
atlas.deliveries = lambda: call("deliveries")
atlas.tasks = lambda: call("tasks")
atlas.channels = lambda: call("channels")
atlas.tell = lambda text: call("tell", text=str(text))
atlas.memory = run["memory"]
atlas.events = run["events"]
sys.modules["atlas"] = atlas

REFUSED = (
    "ctypes.",
    "os.chmod",
    "os.chown",
    "os.exec",
    "os.fork",
    "os.kill",
    "os.link",
    "os.mkdir",
    "os.posix_spawn",
    "os.remove",
    "os.rename",
    "os.rmdir",
    "os.spawn",
    "os.startfile",
    "os.symlink",
    "os.system",
    "os.truncate",
    "os.utime",
    "pty.",
    "shutil.",
    "socket.bind",
    "socket.sendmsg",
    "socket.sendto",
    "subprocess.",
    "winreg.",
    "_winapi.",
)
REFUSED_MODULES = {"_ctypes", "_posixsubprocess", "ctypes", "multiprocessing", "subprocess"}
WRITES = os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC | os.O_APPEND


def guard(event, arguments):
    """Keeps a script to reading and to Atlas. It stops mistakes, it is no sandbox."""
    is_refused = event.startswith(REFUSED)
    if event == "open":
        mode, flags = arguments[1], arguments[2]
        is_refused = bool(flags & WRITES) if isinstance(flags, int) else any(sign in (mode or "") for sign in "wax+")
    elif event == "import":
        is_refused = arguments[0] in REFUSED_MODULES
    elif event == "socket.connect":
        is_refused = tuple(arguments[1][:2]) != (address.hostname, address.port)
    elif event == "socket.getaddrinfo":
        is_refused = arguments[0] != address.hostname
    if is_refused:
        raise PermissionError("a habit script may only read and call atlas: %s is refused" % event)


before = json.dumps(run["memory"], sort_keys=True)
sys.addaudithook(guard)
try:
    exec(compile(run["script"], "habit.py", "exec"), {"__name__": "__main__"})
except SystemExit as stop:
    if stop.code not in (None, 0):
        sys.exit("the script stopped itself: %s" % stop.code)
except BaseException as error:
    # Only the lines of the script: those of this file say nothing to who wrote it.
    frames = [frame for frame in traceback.extract_tb(error.__traceback__) if frame.filename == "habit.py"]
    line = ", line %d" % frames[-1].lineno if frames else ""
    if isinstance(error, SyntaxError):
        line = ", line %s" % error.lineno
    sys.exit("%s: %s%s" % (type(error).__name__, error, line))
if json.dumps(atlas.memory, sort_keys=True) != before:
    call("remember", memory=atlas.memory)
