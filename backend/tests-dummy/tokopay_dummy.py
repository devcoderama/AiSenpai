#!/usr/bin/env python3
"""Tokopay DUMMY lokal — HANYA untuk tes Modul 7 AiSenpai.

Meniru kontrak Tokopay yang diverifikasi dari SubSenpai (live):
- Buat order: GET /v1/order?merchant&secret&ref_id&nominal&metode
  -> {"status":"Success","data":{"trx_id","pay_url","nomor_va",
     "qr_string","qr_link","checkout_url","panduan_pembayaran",
     "total_bayar","total_diterima"}}
- Cek status: GET /v1/check-order?merchant_id&secret&trx_id|ref_id
  -> {"status":1,"data":{"status":"Unpaid"|"Success"|...}}
- Merchant/secret salah -> {"status":"Failed","error_msg":...} (order)
  atau {"status":0,"error_msg":...} (check-order).

Endpoint kendali TES (bukan bagian Tokopay — hanya dummy ini):
- POST /__test__/set-status {"ref_id"|"trx_id": "...", "status": "Success"}
  -> ubah status order yang tersimpan (untuk simulasi "user sudah bayar").
- POST /__test__/reset -> hapus semua order tersimpan.
- GET  /__test__/orders -> daftar order tersimpan (debug).

Jalankan:  python3 tokopay_dummy.py [port]   (default 8902)
Merchant/secret dummy via env: DUMMY_MERCHANT (default "dummy-merchant"),
DUMMY_SECRET (default "dummy-secret"). SAMAKAN dengan env server
(TOKOPAY_MERCHANT_ID / TOKOPAY_SECRET_KEY).
"""

import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

MERCHANT = os.environ.get("DUMMY_MERCHANT", "dummy-merchant")
SECRET = os.environ.get("DUMMY_SECRET", "dummy-secret")

# ref_id -> {"trx_id", "nominal", "metode", "status"}
ORDERS = {}
# trx_id -> ref_id
BY_TRX = {}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):  # log ringkas ke stdout
        sys.stdout.write("[dummy] " + fmt % args + "\n")
        sys.stdout.flush()

    def _json(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _body_json(self):
        n = int(self.headers.get("Content-Length") or 0)
        if not n:
            return {}
        try:
            return json.loads(self.rfile.read(n))
        except Exception:
            return {}

    def do_GET(self):
        u = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        if u.path == "/v1/order":
            if q.get("merchant") != MERCHANT or q.get("secret") != SECRET:
                return self._json(200, {"status": "Failed",
                                        "error_msg": "merchant atau secret salah"})
            ref_id = q.get("ref_id", "")
            nominal = int(q.get("nominal", "0") or 0)
            metode = q.get("metode", "")
            if not ref_id or nominal <= 0 or not metode:
                return self._json(200, {"status": "Failed",
                                        "error_msg": "parameter tidak lengkap"})
            trx_id = "DUMMY-" + ref_id[:8].upper()
            ORDERS[ref_id] = {"trx_id": trx_id, "nominal": nominal,
                              "metode": metode, "status": "Unpaid"}
            BY_TRX[trx_id] = ref_id
            data = {"trx_id": trx_id,
                    "pay_url": f"http://127.0.0.1:{self.server.server_port}/pay/{trx_id}",
                    "nomor_va": "8808123456789012" if metode.endswith("VA") or metode in
                                ("BRIVA", "BCAVA", "BNIVA", "MANDIRIVA") else "",
                    "qr_string": "DUMMY-QR-" + ref_id[:8].upper() if metode.startswith("QRIS") else "",
                    "qr_link": f"http://127.0.0.1:{self.server.server_port}/qr/{trx_id}" if metode.startswith("QRIS") else "",
                    "checkout_url": f"http://127.0.0.1:{self.server.server_port}/checkout/{trx_id}",
                    "panduan_pembayaran": "Dummy: bayar via endpoint /__test__/set-status.",
                    "total_bayar": nominal,
                    "total_diterima": nominal}
            return self._json(200, {"status": "Success", "data": data})
        if u.path == "/v1/check-order":
            if q.get("merchant_id") != MERCHANT or q.get("secret") != SECRET:
                return self._json(200, {"status": 0, "error_msg": "merchant atau secret salah"})
            ref_id = q.get("ref_id") or BY_TRX.get(q.get("trx_id", ""), "")
            order = ORDERS.get(ref_id)
            if not order:
                return self._json(200, {"status": 0, "error_msg": "order tidak ditemukan"})
            return self._json(200, {"status": 1, "data": {"status": order["status"]}})
        if u.path == "/__test__/orders":
            return self._json(200, {"orders": ORDERS})
        return self._json(404, {"error": "tidak dikenal"})

    def do_POST(self):
        u = urlparse(self.path)
        if u.path == "/__test__/set-status":
            body = self._body_json()
            ref_id = body.get("ref_id") or BY_TRX.get(body.get("trx_id", ""), "")
            order = ORDERS.get(ref_id)
            if not order:
                return self._json(404, {"error": "order tidak ditemukan"})
            order["status"] = body.get("status", "Unpaid")
            return self._json(200, {"ok": True, "ref_id": ref_id,
                                    "status": order["status"]})
        if u.path == "/__test__/reset":
            ORDERS.clear()
            BY_TRX.clear()
            return self._json(200, {"ok": True})
        return self._json(404, {"error": "tidak dikenal"})


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8902
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print(f"[dummy] Tokopay dummy jalan di http://127.0.0.1:{port} "
          f"(merchant={MERCHANT})", flush=True)
    srv.serve_forever()
