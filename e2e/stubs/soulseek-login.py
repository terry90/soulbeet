"""Accept slskd's login on the isolated Compose network. No peers or transfers."""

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
        self.rfile.read(length - 4)  # Discard the login, including credentials.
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
