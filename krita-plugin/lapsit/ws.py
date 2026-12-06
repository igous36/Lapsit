"""最小的 WebSocket 客户端，只用标准库（Krita 自带的 Python 里不一定有 QtWebSockets）。

只连本机的 Lapsit 录制服务：一次握手，收发文本和二进制消息，回 ping，处理关闭。
客户端发的帧按协议要加掩码；这里用全 0 的掩码，载荷原样发出去，不用在 Python 里逐字节异或几十 MB 的画面。
"""

import base64
import os
import socket
import struct
import threading

OP_CONT, OP_TEXT, OP_BIN, OP_CLOSE, OP_PING, OP_PONG = 0x0, 0x1, 0x2, 0x8, 0x9, 0xA


class WsError(Exception):
    pass


def _recv_exact(sock, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(min(n - len(buf), 1 << 20))
        if not chunk:
            raise WsError("连接已断开")
        buf += chunk
    return bytes(buf)


def _frame_header(opcode, length):
    # FIN + opcode；MASK 位 + 长度；最后 4 字节是全 0 的掩码
    head = bytearray([0x80 | opcode])
    if length < 126:
        head.append(0x80 | length)
    elif length < 1 << 16:
        head.append(0x80 | 126)
        head += struct.pack("!H", length)
    else:
        head.append(0x80 | 127)
        head += struct.pack("!Q", length)
    head += b"\0\0\0\0"
    return bytes(head)


class WsClient:
    """一条到录制服务的连接。`on_message(kind, data)` 在读线程里调用：kind 是 "text"、"binary" 或 "closed"。"""

    def __init__(self, host, port, on_message, timeout=2.0):
        self._lock = threading.Lock()
        self._closed = False
        self.on_message = on_message
        sock = socket.create_connection((host, port), timeout=timeout)
        try:
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            key = base64.b64encode(os.urandom(16)).decode()
            req = (
                "GET / HTTP/1.1\r\n"
                f"Host: {host}:{port}\r\n"
                "Upgrade: websocket\r\n"
                "Connection: Upgrade\r\n"
                f"Sec-WebSocket-Key: {key}\r\n"
                "Sec-WebSocket-Version: 13\r\n\r\n"
            )
            sock.sendall(req.encode())
            resp = b""
            while b"\r\n\r\n" not in resp:
                chunk = sock.recv(1024)
                if not chunk:
                    raise WsError("握手时连接断开")
                resp += chunk
                if len(resp) > 16384:
                    raise WsError("握手回应过长")
            status = resp.split(b"\r\n", 1)[0]
            if b" 101 " not in status + b" ":
                raise WsError("握手被拒绝：" + status.decode(errors="replace"))
            # 握手后多读到的字节（服务端紧接着发的第一条消息）
            self._pending = resp.split(b"\r\n\r\n", 1)[1]
            sock.settimeout(None)
        except Exception:
            sock.close()
            raise
        self._sock = sock
        self._reader = threading.Thread(target=self._read_loop, name="lapsit-ws", daemon=True)
        self._reader.start()

    def _recv(self, n):
        if self._pending:
            take, self._pending = self._pending[:n], self._pending[n:]
            if len(take) == n:
                return take
            return take + _recv_exact(self._sock, n - len(take))
        return _recv_exact(self._sock, n)

    def _read_loop(self):
        message = bytearray()
        message_op = None
        try:
            while True:
                b0, b1 = self._recv(2)
                fin, opcode = b0 & 0x80, b0 & 0x0F
                length = b1 & 0x7F
                if length == 126:
                    (length,) = struct.unpack("!H", self._recv(2))
                elif length == 127:
                    (length,) = struct.unpack("!Q", self._recv(8))
                mask = self._recv(4) if b1 & 0x80 else None
                payload = self._recv(length) if length else b""
                if mask:
                    payload = bytes(c ^ mask[i % 4] for i, c in enumerate(payload))
                if opcode == OP_PING:
                    self._send(OP_PONG, payload)
                    continue
                if opcode == OP_PONG:
                    continue
                if opcode == OP_CLOSE:
                    try:
                        self._send(OP_CLOSE, payload[:2])
                    except Exception:
                        pass
                    break
                if opcode in (OP_TEXT, OP_BIN):
                    message_op = opcode
                    message = bytearray(payload)
                elif opcode == OP_CONT and message_op is not None:
                    message += payload
                if fin and message_op is not None:
                    data = bytes(message)
                    kind = "text" if message_op == OP_TEXT else "binary"
                    message_op, message = None, bytearray()
                    self.on_message(kind, data.decode("utf-8", errors="replace") if kind == "text" else data)
        except Exception:
            pass
        finally:
            self.close()
            self.on_message("closed", None)

    def _send(self, opcode, payload):
        with self._lock:
            if self._closed:
                raise WsError("连接已关闭")
            self._sock.sendall(_frame_header(opcode, len(payload)))
            if payload:
                self._sock.sendall(payload)

    def send_text(self, text):
        self._send(OP_TEXT, text.encode("utf-8"))

    def send_binary(self, data):
        self._send(OP_BIN, data)

    def send_frame(self, header_text, data):
        """帧头和像素连着发，中间不会插进别的消息。"""
        with self._lock:
            if self._closed:
                raise WsError("连接已关闭")
            head = header_text.encode("utf-8")
            self._sock.sendall(_frame_header(OP_TEXT, len(head)) + head)
            self._sock.sendall(_frame_header(OP_BIN, len(data)))
            self._sock.sendall(data)

    def close(self):
        with self._lock:
            if self._closed:
                return
            self._closed = True
        try:
            self._sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self._sock.close()
