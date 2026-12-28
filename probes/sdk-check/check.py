"""Discover login methods on loopback without contacting a homeserver."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import subprocess
import sys
import threading


class Matrix(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.endswith('/versions'):
            data = (b'{"versions":["v1.13"], "unstable_features":'
                    b'{"org.matrix.simplified_msc3575":true}}')
        elif self.path.endswith('/login'):
            data = b'{"flows":[{"type":"m.login.password"}]}'
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)


with ThreadingHTTPServer(('127.0.0.1', 0), Matrix) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f'http://127.0.0.1:{server.server_port}'
    probe = subprocess.run(['target/debug/uvvy-sdk-check', url], timeout=20)
    sys.exit(probe.returncode)
