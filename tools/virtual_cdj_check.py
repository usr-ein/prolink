# SPDX-License-Identifier: GPL-3.0-only
"""Exercise a built virtual-cdj against a synthetic same-machine service.

Close rekordbox first. The test must be able to own the three loopback ports.
It never reads a library. Run with Python 3.10+ and a path to the full CLI.
"""

import argparse
import os
import select
import socket
import struct
import subprocess
import time
from contextlib import ExitStack
from pathlib import Path

LOCAL = "127.0.0.1"
SETUP = 0xFFFFFFFE
PREAMBLE = b"\x11\0\0\0\1"
LABEL = "SYNTHETIC_PRIVATE_LABEL"


def bind(stack, kind, port):
    sock = stack.enter_context(socket.socket(socket.AF_INET, kind))
    if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
    sock.bind((LOCAL, port))
    sock.settimeout(7)
    if kind == socket.SOCK_STREAM:
        sock.listen(1)
    return sock


def read(conn, size):
    result = bytearray()
    while len(result) < size:
        data = conn.recv(size - len(result))
        if not data:
            raise ConnectionError("unexpected end of message")
        result.extend(data)
    return bytes(result)


def frame(tx, kind, *fields, compact=True):
    tags = bytes(2 if isinstance(field, str) else 6 for field in fields)
    if not compact:
        tags = tags.ljust(12, b"\0")
    data = struct.pack(">BIBIBHBBBI", 17, 0x872349AE, 17, tx, 16, kind, 15,
                       len(fields), 20, len(tags)) + tags
    for field in fields:
        if isinstance(field, str):
            payload = (field + "\0").encode("utf-16-be")
            data += struct.pack(">BI", 0x26, len(payload) // 2) + payload
        else:
            data += struct.pack(">BI", 17, field)
    return data


def root_session(query, server, compact):
    with query.accept()[0] as conn:
        conn.settimeout(3)
        assert read(conn, 19) == b"\0\0\0\x0fRemoteDBServer\0"
        conn.sendall(struct.pack(">H", server.getsockname()[1]))
    with server.accept()[0] as conn:
        conn.settimeout(3)
        intro = PREAMBLE + frame(SETUP, 0, 2, compact=False)
        assert read(conn, len(intro)) == intro
        conn.sendall(PREAMBLE + frame(SETUP, 0x4000, 0, 17, compact=compact))
        root = read(conn, 47)
        tx = int.from_bytes(root[6:10], "big")
        assert root == frame(tx, 0x1000, 0x02010401, 0, 0xffffff, compact=False)
        conn.sendall(frame(tx, 0x4000, 0x1000, 8, compact=compact))
        render = read(conn, 62)
        assert render[10:13] == b"\x10\x30\x00"
        tx = int.from_bytes(render[6:10], "big")
        rows = frame(tx, 0x4001, 1, 0, compact=compact)
        for n in range(8):
            label = LABEL + str(n)
            rows += frame(tx, 0x4101, 0, n + 1, (len(label) + 1) * 2,
                          label, 2, "", 4, 0, 0, 0, 0, 0)
        rows += frame(tx, 0x4201, compact=compact)
        conn.sendall(rows[:19])
        conn.sendall(rows[19:])
        end = frame(tx, 1, compact=False) + frame(SETUP, 0x0100, compact=False)
        assert read(conn, len(end)) == end, "only close and disconnect should follow"
        assert conn.recv(1) == b""


def trial(cli, query, check, compact=True):
    with ExitStack() as stack:
        server = bind(stack, socket.SOCK_STREAM, 0)
        discovery = bind(stack, socket.SOCK_DGRAM, 50000)
        status = bind(stack, socket.SOCK_DGRAM, 50002)
        command = [cli, "-vvv", "virtual-cdj", "--seconds", "5"]
        if check:
            command.append("--root-count")
        start = time.monotonic()
        with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, env=dict(os.environ, RUST_LOG="trace")) as child:
            try:
                announce, addr = discovery.recvfrom(2048)
                state, sender = status.recvfrom(2048)
                assert addr == sender and addr[0] == LOCAL and len(announce) == 54
                assert b"Prolink Test Deck" in announce and b"Prolink Test Deck" in state
                if check:
                    root_session(query, server, compact)
                out, errors = child.communicate(timeout=7)
                assert child.returncode == 0, errors
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()
        elapsed = time.monotonic() - start
        assert 4.8 <= elapsed <= 12
        assert not select.select([query, server], [], [], 0)[0], "unexpected database call"
        assert LABEL.encode() not in out + errors, "reported menu contents"
        if check:
            assert b"Server 17 returned 8 top-level categories" in out, out
        else:
            assert b"categories" not in out, out
        for sock in (status, discovery):
            sock.setblocking(False)
            while select.select([sock], [], [], 0)[0]:
                sock.recvfrom(2048)
        assert not select.select([status, discovery], [], [], 0.45)[0], "traffic after exit"
        mode = ("compact" if compact else "padded") if check else "no database"
        print(f"PASS {mode}, {elapsed:.2f} s")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O to enable verification")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    executable = parser.parse_args().cli.resolve(strict=True)
    # One exclusive listener throughout. The port query side closes first
    # and can leave a connection in TIME_WAIT between the two root checks.
    with ExitStack() as sockets:
        listener = bind(sockets, socket.SOCK_STREAM, 12523)
        trial(executable, listener, check=False)
        trial(executable, listener, check=True)
        trial(executable, listener, check=True, compact=False)
