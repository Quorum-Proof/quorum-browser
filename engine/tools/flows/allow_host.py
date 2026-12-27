"""One private staging host opens by name, and nothing beside it does.

This uses real TLS on this machine's own private address, so the program under test makes the
same decisions it would make on a company network. It needs these names in /etc/hosts and the
test certificate in the system store, which is why CI runs it and a laptop normally does not:

    <private address>  erp-staging.test neighbor.test
    127.0.0.1          turned.test
    169.254.169.254    cloud.test

    python3 allow_host.py certificate DIR PRIVATE_ADDRESS
    python3 allow_host.py check BINARY DIR PRIVATE_ADDRESS
"""
import http.server, json, pathlib, ssl, subprocess, sys, threading

NAMES = ["erp-staging.test", "neighbor.test", "turned.test", "cloud.test"]


def certificate(folder, address):
    folder.mkdir(parents=True, exist_ok=True)
    run = lambda *a: subprocess.run(["openssl", *a], cwd=folder, check=True, capture_output=True)
    run("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.crt", "-days", "2", "-subj", "/CN=Anvil test authority",
        "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign")
    run("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "site.key", "-out", "site.csr", "-subj", "/CN=erp-staging.test")
    names = ",".join([*(f"DNS:{n}" for n in NAMES), f"IP:{address}", "IP:127.0.0.1"])
    (folder / "site.ext").write_text(f"subjectAltName={names}\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n")
    run("x509", "-req", "-in", "site.csr", "-CA", "ca.crt", "-CAkey", "ca.key", "-CAcreateserial", "-out", "site.crt", "-days", "2", "-extfile", "site.ext")


def check(binary, folder, address):
    hits = []

    class Site(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            hits.append((self.headers["Host"].split(":")[0], self.path))
            if self.path == "/away":
                self.send_response(302)
                self.send_header("Location", f"https://neighbor.test:{port}/secret")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            body = "<h1>Open receivables</h1><p id='total'>$37,726.50</p>"
            if self.path == "/probe":
                body += f"<img src='https://neighbor.test:{port}/secret.png'><script>fetch('https://neighbor.test:{port}/secret').catch(()=>0)</script>"
            data = body.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *_):
            pass

    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(folder / "site.crt", folder / "site.key")
    port = 0
    for where in (address, "127.0.0.1"):
        server = http.server.ThreadingHTTPServer((where, port), Site)
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        port = server.server_address[1]
        threading.Thread(target=server.serve_forever, daemon=True).start()

    def run(url, *options, web=True):
        plan = {"name": "Staging", "steps": [{"op": "open", "url": url}, {"op": "expect", "target": "#total", "text": "$37,726.50"}]}
        hits.clear()
        r = subprocess.run([binary, "run", *(["--web"] if web else []), *options, "-"], input=json.dumps(plan).encode(), capture_output=True, timeout=40)
        return r.returncode, (json.loads(r.stdout) if r.stdout else {}), r.stderr.decode()

    site, passed = f"https://erp-staging.test:{port}", 0

    def expect(what, ok, detail=""):
        nonlocal passed
        assert ok, f"{what}: {detail} hits={hits}"
        passed += 1
        print("ok   " + what)

    code, receipt, err = run(site + "/")
    expect("a private host is closed by default", code == 1 and not hits, receipt or err)
    code, receipt, err = run(site + "/", "--allow-host", f"erp-staging.test:{port}")
    expect("the named host opens and the values are read", code == 0 and receipt["ok"] and receipt["checks"] == 1 and hits == [("erp-staging.test", "/")], receipt or err)
    expect("the receipt lists what was opened", receipt["allowed_hosts"] == [f"erp-staging.test:{port}"], receipt)
    code, receipt, err = run(f"https://{address}:{port}/", f"--allow-host={address}")
    expect("an address can be named too", code == 0 and receipt["allowed_hosts"] == [address], receipt or err)
    for what, url, allow in [
        ("another port on the named host stays closed", site + "/", f"erp-staging.test:{port + 1}"),
        ("a neighbor on the same address stays closed", f"https://neighbor.test:{port}/", f"erp-staging.test:{port}"),
        ("naming the host does not open its bare address", f"https://{address}:{port}/", f"erp-staging.test:{port}"),
        ("a name that resolves to this computer stays closed", f"https://turned.test:{port}/", f"turned.test:{port}"),
        ("a name that resolves to cloud metadata stays closed", "https://cloud.test/", "cloud.test"),
        ("a redirect to a neighbor is not followed", site + "/away", f"erp-staging.test:{port}"),
    ]:
        code, receipt, err = run(url, "--allow-host", allow)
        expect(what, code == 1 and all(h == ("erp-staging.test", "/away") for h in hits), receipt or err)
    run(site + "/probe", "--allow-host", f"erp-staging.test:{port}")
    expect("a page on the named host cannot reach a neighbor", hits and all(h[0] == "erp-staging.test" for h in hits))
    code, receipt, err = run(f"https://127.0.0.1:{port}/", "--allow-host", f"127.0.0.1:{port}")
    expect("a local test server opens by address and port", code == 0, receipt or err)
    for bad in ["169.254.169.254", "metadata.google.internal", "10.0.0.0/8", "*.test", "127.0.0.1", "127.0.0.1:9222", "[fe80::1]", site]:
        code, _, err = run(site + "/", "--allow-host", bad)
        expect(f"{bad} is refused before anything starts", code == 2 and err and not hits, err)
    code, _, err = run(site + "/", "--allow-host", f"erp-staging.test:{port}", web=False)
    expect("an offline workflow takes no host", code == 2 and "--web" in err, err)
    print(f"{passed} of {passed} checks passed")


if __name__ == "__main__":
    if sys.argv[1:2] == ["certificate"]:
        certificate(pathlib.Path(sys.argv[2]), sys.argv[3])
    else:
        check(str(pathlib.Path(sys.argv[2]).resolve()), pathlib.Path(sys.argv[3]), sys.argv[4])
