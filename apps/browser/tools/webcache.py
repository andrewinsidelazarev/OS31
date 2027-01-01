"""Сайт в коробке: посредник между пробной страницей и сетью.

Пробная страница просит `http://127.0.0.1:порт/https/сайт/путь`. Первый раз ответ берётся из сети и сохраняется в папку, дальше —
из папки: проверки повторяются одинаково и сайт не нагружают. `--offline` — в сеть не ходить совсем.

Настоящему браузеру тот же сайт показывается по адресу `http://zxart.ee.localhost:порт/`: так сравнивают, что где стоит. Страница
может сохранить свои измерения: `POST /~keep/имя` кладёт текст в папку `kept`. Счётчики посещений проверкам не нужны: им — отказ.

Программа на стенде ОС ходит сюда по-настоящему: сервер она называет в заголовке `Host`, а стенд ведёт все имена к этому посреднику:
защищённые соединения — на `порт`, обычные — на следующий за ним. Здесь соединение, как у живых серверов, остаётся открытым.
"""
import argparse, hashlib, http.client, http.server, json, os, re, socketserver, ssl, threading, urllib.parse

SKIP = {'connection', 'transfer-encoding', 'content-encoding', 'content-length', 'keep-alive', 'alt-svc', 'strict-transport-security'}
lock = threading.Lock()
PAGES = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'tests', 'pages')


def name_of(method, url, body):
    short = re.sub(r'[^\w.-]+', '_', url.split('://', 1)[1])[:90]
    return f"{short}.{hashlib.sha1((method + ' ' + url).encode() + body).hexdigest()[:10]}"


def fetch(method, url, headers, body):
    import gzip, zlib
    parts = urllib.parse.urlsplit(url)
    kind = http.client.HTTPSConnection if parts.scheme == 'https' else http.client.HTTPConnection
    more = {'context': ssl.create_default_context()} if parts.scheme == 'https' else {}
    connection = kind(parts.netloc, timeout=30, **more)
    path = parts.path + ('?' + parts.query if parts.query else '')
    headers = {name: value for name, value in headers.items() if name.lower() not in ('host', 'connection', 'accept-encoding', 'content-length')}
    connection.request(method, path or '/', body or None, {**headers, 'Accept-Encoding': 'gzip'})
    answer = connection.getresponse()
    data = answer.read()
    coding = (answer.getheader('content-encoding') or '').lower()
    if coding == 'gzip':
        data = gzip.decompress(data)
    elif coding == 'deflate':
        data = zlib.decompress(data)
    connection.close()
    return answer.status, answer.reason, [[name, value] for name, value in answer.getheaders() if name.lower() not in SKIP], data


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(self, *_):
        pass

    def serve(self):
        size = int(self.headers.get('content-length') or 0)
        body = self.rfile.read(size) if size else b''
        host = (self.headers.get('host') or '').split(':')[0]
        if self.path.startswith('/~keep/'):
            return self.keep(self.path[7:], body)
        if host.endswith('.localhost'):
            url = f'https://{host[:-10]}{self.path}'
            rest = url[8:]
        elif host not in ('127.0.0.1', 'localhost', ''):
            self.stays = True
            url = f"{'https' if self.server.server_port == options.port else 'http'}://{host}{self.path}"
            rest = url.split('://', 1)[1]
        else:
            scheme, rest = self.path.lstrip('/').split('/', 1)
            url = f'{scheme}://{rest}'
        if rest.startswith('mc.yandex.'):
            return self.say(403, 'text/plain', b'no counters here')
        if rest.startswith('pixels/'):
            return self.pixels(rest[7:], body)
        if rest.startswith('test/'):
            return self.page(rest[5:].split('?')[0])
        base = os.path.join(options.folder, name_of(self.command, url, body))
        try:
            with open(base + '.json', encoding='utf-8') as file:
                about = json.load(file)
            with open(base + '.body', 'rb') as file:
                data = file.read()
            status, reason, headers = about['status'], about['reason'], about['headers']
        except OSError:
            if options.offline:
                status, reason, headers, data = 504, 'Not in the box', [], b''
                print('not in the box:', self.command, url, flush=True)
            else:
                try:
                    status, reason, headers, data = fetch(self.command, url, dict(self.headers), body)
                except Exception as error:
                    print('no answer:', url, error, flush=True)
                    status, reason, headers, data = 502, 'No answer', [], b''
                else:
                    if status < 500:
                        with lock:
                            with open(base + '.body', 'wb') as file:
                                file.write(data)
                            with open(base + '.json', 'w', encoding='utf-8') as file:
                                json.dump({'url': url, 'method': self.command, 'status': status, 'reason': reason, 'headers': headers}, file, ensure_ascii=False, indent=1)
        self.send_response(status, reason)
        for name, value in headers:
            self.send_header(name, value)
        self.finish_with(data)

    def page(self, name):
        """Сайт `http://test/` — это папка tests/pages проекта."""
        path = os.path.join(PAGES, os.path.normpath(name or 'index.html').lstrip('./\\'))
        kind = {'.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.json': 'application/json'}.get(os.path.splitext(path)[1], 'application/octet-stream')
        try:
            with open(path, 'rb') as file:
                status, data = 200, file.read()
        except OSError:
            status, data = 404, b'no such page'
        self.say(status, kind, data)

    def pixels(self, size, body):
        """Распаковать картинку: в ОС это делает служба `picture`, на ПК — библиотека Pillow. Ответ — точки RGBA."""
        import io
        from PIL import Image
        try:
            image = Image.open(io.BytesIO(body))
            image = image.convert('RGBA')
            wide, high = map(int, size.split('x'))
            if image.size != (wide, high):
                image = image.convert('RGBa').resize((wide, high), Image.BOX if wide <= image.width else Image.BILINEAR).convert('RGBA')
            self.say(200, 'application/octet-stream', image.tobytes())
        except Exception as error:
            print('bad picture:', error, flush=True)
            self.say(415, 'text/plain', b'bad picture')

    def keep(self, name, body):
        folder = os.path.join(options.folder, 'kept')
        os.makedirs(folder, exist_ok=True)
        with open(os.path.join(folder, re.sub(r'[^\w.-]+', '_', name)), 'wb') as file:
            file.write(body)
        self.say(200, 'text/plain', b'kept')

    def say(self, status, kind, data):
        self.send_response(status)
        self.send_header('Content-Type', kind)
        self.finish_with(data)

    stays = False

    def finish_with(self, data):
        self.send_header('Content-Length', str(len(data)))
        if not self.stays:
            self.send_header('Connection', 'close')
        self.end_headers()
        if self.command != 'HEAD':
            self.wfile.write(data)
        self.close_connection = not self.stays

    do_GET = do_POST = do_HEAD = do_OPTIONS = do_PUT = do_DELETE = do_PATCH = serve


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    request_queue_size = 64


parser = argparse.ArgumentParser()
parser.add_argument('folder')
parser.add_argument('--port', type=int, default=8737)
parser.add_argument('--offline', action='store_true')
options = parser.parse_args()
os.makedirs(options.folder, exist_ok=True)
print('ready', options.port, flush=True)
threading.Thread(target=Server(('127.0.0.1', options.port + 1), Handler).serve_forever, daemon=True).start()
Server(('127.0.0.1', options.port), Handler).serve_forever()
