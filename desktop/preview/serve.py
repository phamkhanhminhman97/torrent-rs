"""Serves desktop/ without caching, to try the interface in a browser.

    python3 desktop/preview/serve.py
    open http://127.0.0.1:4517/ui/index.html?lang=vi
"""

from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class Fresh(SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


root = Path(__file__).resolve().parent.parent
ThreadingHTTPServer(("127.0.0.1", 4517), partial(Fresh, directory=root)).serve_forever()
