"""Exercise slskd login and refusal on the isolated network. No public peers."""

import socketserver
import struct
import sys


class Login(socketserver.StreamRequestHandler):
    def handle(self):
        header = self.rfile.read(8)
        if len(header) != 8:
            return
        length, code = struct.unpack("<II", header)
        if code != 1 or not 4 <= length <= 4096:
            return
        # Inspect only the length-prefixed nickname. Never log the credentials.
        login = self.rfile.read(length - 4)
        if login.startswith(struct.pack("<I", 8) + b"occupied"):
            reason = b"INVALIDPASS"
            reply = struct.pack("<IBI", 1, 0, len(reason)) + reason
            self.wfile.write(struct.pack("<I", len(reply)) + reply)
            return
        # Login success, empty greeting, loopback IP, empty hash, no privileges.
        reply = struct.pack("<IBI4sIB", 1, 1, 0, bytes([1, 0, 0, 127]), 0, 0)
        self.wfile.write(struct.pack("<I", len(reply)) + reply)
        try:
            while self.rfile.read(4096):
                pass
        except ConnectionResetError:
            pass


if __name__ == "__main__":
    address = sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1"
    with socketserver.ThreadingTCPServer((address, 2271), Login) as server:
        server.serve_forever()
