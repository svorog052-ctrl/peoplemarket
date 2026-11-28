"""PeopleMarket demo HTTP smoke test; requires only Python standard library."""
import http.client
import re
import sys
import time
from urllib.parse import quote

port = int(sys.argv[1]) if len(sys.argv) > 1 else 8787

def get(path, method="GET", headers=None):
    with_conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        with_conn.request(method, path, headers=headers or {})
        response = with_conn.getresponse()
        return response.status, dict(response.getheaders()), response.read()
    finally:
        with_conn.close()

for _ in range(40):
    try:
        status, headers, body = get("/")
        if status == 200:
            break
    except (OSError, http.client.HTTPException):
        pass
    time.sleep(0.25)
else:
    raise RuntimeError("Demo did not become ready")

assert "Горный велосипед".encode() in body
assert body.count(b'<article class="card">') == 6
assert headers["X-Content-Type-Options"] == "nosniff"
assert "default-src 'none'" in headers["Content-Security-Policy"]
assert get("/style.css")[0] == 200
status, _, search = get("/?q=" + quote("велосипед"))
assert status == 200 and search.count(b'<article class="card">') == 1
assert "Горный велосипед".encode() in search
url = re.search(rb'href="(/listing/[0-9a-f]{64})"', search).group(1).decode()
status, _, detail = get(url)
assert status == 200 and "реального товара".encode() in detail
image_url = re.search(rb'src="(/media/[0-9a-f]{64}/[0-9a-f]{64})"', detail).group(1).decode()
status, headers, image = get(image_url)
assert status == 200 and headers["Content-Type"] == "image/jpeg"
assert image[:2] == b"\xff\xd8"
assert get("/media/../../secret")[0] == 404
assert get("/?q=%00")[0] == 400
assert get("/", method="POST")[0] == 405
assert get("/", headers={"Host": "invalid.example"})[0] == 400
assert get("/listing/" + "0" * 64)[0] == 404
print("HTTP smoke passed: 6 cards, search, details, JPEG, headers, invalid routes, Host and method checks")
