"""A stand-in lighting desk that speaks CITP to a media server, to test one: it finds the server, connects, says who it is,
asks for libraries, elements and thumbnails, reads the layer status, subscribes to video, and writes down all it hears.

    python -I -B desk.py --interface <address> --out <new folder> [--msex 1.0|1.1|1.2] [--server <address>:<port>]
        [--formats RGB8,JPEG] [--thumb 128x96] [--stream-formats RGB8,JPEG] [--stream 160x120@10] [--stream-seconds 4]
        [--status-seconds 3] [--find-seconds 8] [--client-info auto|always|never] [--version-bytes minor-first|major-first]
        [--rude none|all|<name>,<name>] [--polite-off] [--name <its name>]

`--interface` is 127.0.0.1, this computer alone. Any other is refused before a socket is opened, and so is a server elsewhere.

`<out>/heard.json` holds, for each message heard, when, by which way, its headers and every field by name, what is wrong
with it by the text, and the name of its picture's file; each request with its answers; `noted`, what the desk found
against the specification; `rude`, what each rudeness met; and `sent`. It passes no verdict: a proof reads the file.
Pictures stand beside it as they came (.rgb, .jpg, .png), an RGB8 one also as a .png to look at. READINGS.txt says how the
unclear places of the text were read. Written from the specification alone (citp_wire.py names it). Exit status: 0 the
session ran, 1 no server was found or it could not be spoken to, 2 refused.
"""
import argparse
import hashlib
import json
import os
import queue
import socket
import struct
import sys
import threading
import time
import zlib
from collections import Counter, OrderedDict
from datetime import datetime, timezone
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import citp_wire as wire  # noqa: E402
from closed_net import Place, Refused  # noqa: E402

VERSIONS = {'1.0': (1, 0), '1.1': (1, 1), '1.2': (1, 2)}
LARGEST = 64 << 20  # a MessageSize above this ends the connection: the desk keeps its own memory
PICTURES_KEPT = 400
ELEMENT_ANSWER = {1: 'MEIn', 2: 'EEIn'}


def png(width, height, rgb):
    rows = b''.join(b'\0' + rgb[y * width * 3:(y + 1) * width * 3] for y in range(height))
    chunk = lambda kind, data: struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))  # noqa: E731
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0)) \
        + chunk(b'IDAT', zlib.compress(rows, 1)) + chunk(b'IEND', b'')


def jpeg_facts(data):
    """(width, height, what is wrong) from a JPEG's own markers."""
    wrong, at = [], 2
    if data[:2] != b'\xff\xd8':
        return None, None, ['it does not begin as a JPEG']
    if data[-2:] != b'\xff\xd9':
        wrong.append('it does not end as a JPEG')
    while at + 4 <= len(data) and data[at] == 0xFF:
        kind = data[at + 1]
        if kind == 0xFF:
            at += 1
            continue
        size = struct.unpack('>H', data[at + 2:at + 4])[0]
        if kind == 0xE1 and data[at + 4:at + 8] == b'Exif':
            wrong.append('it carries EXIF, which the text leaves out')
        if 0xC0 <= kind <= 0xCF and kind not in (0xC4, 0xC8, 0xCC) and at + 9 <= len(data):
            height, width = struct.unpack('>HH', data[at + 5:at + 9])
            return width, height, wrong
        if kind == 0xDA or size < 2:
            break
        at += 2 + size
    return None, None, [*wrong, 'it names no size']


class Log:
    """All the desk hears and sends, from every thread."""

    def __init__(self, out):
        self.out, self.lock, self.began = out, threading.RLock(), time.monotonic()
        self.heard, self.sent, self.noted, self.rude = [], [], [], []
        self.pictures = 0
        self.own = set()  # the desk's own datagrams, which its ears hear too
        self.about = OrderedDict()
        # Pictures go to the disk on a thread of their own: a slow disk may never hold up the hearing or the asking.
        self.to_disk = queue.Queue()
        threading.Thread(target=self.keep_pictures, daemon=True).start()

    def keep_pictures(self):
        while True:
            name, make = self.to_disk.get()
            try:
                (self.out / name).write_bytes(make())
            except OSError as error:
                self.note(f'the desk could not write {name}: {error}')
            finally:
                self.to_disk.task_done()

    def now(self):
        return round(time.monotonic() - self.began, 4)

    def note(self, text, at=None):
        with self.lock:
            self.noted.append(OrderedDict(t=self.now(), heard=at, note=text))

    def picture(self, number, kind, width, height, raw, bgr):
        """Keeps a picture as it came, and says what is wrong with it and in which files it is."""
        out = OrderedDict(format=kind, width=width, height=height, bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest(), files=[])
        wrong = []
        if kind == 'RGB8':
            out['order'] = 'BGR' if bgr else 'RGB'
            if len(raw) != width * height * 3:
                wrong.append(f'{len(raw)} bytes are not {width} x {height} x 3')
        elif kind == 'JPEG':
            own = jpeg_facts(raw)
            wrong += own[2]
            if own[0] and own[:2] != (width, height):
                wrong.append(f'the JPEG is {own[0]} x {own[1]}, the message says {width} x {height}')
        elif kind == 'PNG ':
            if raw[:8] != b'\x89PNG\r\n\x1a\n' or raw[12:16] != b'IHDR':
                wrong.append('it does not begin as a PNG')
            elif struct.unpack('>II', raw[16:24]) != (width, height):
                wrong.append('the PNG has another size than the message says')
        elif kind not in ('fJPG', 'fPNG'):
            wrong.append(f'{kind} is no picture format of the text')
        if self.pictures < PICTURES_KEPT:
            self.pictures += 1
            ending = {'RGB8': 'rgb', 'JPEG': 'jpg', 'PNG ': 'png', 'fJPG': 'part', 'fPNG': 'part'}.get(kind, 'bin')
            name = f'{number:05d}.{ending}'
            self.to_disk.put((name, lambda: raw))
            out['files'].append(name)
            if kind == 'RGB8' and not wrong and width and height:
                def shown():
                    rgb = bytearray(raw)
                    if bgr:
                        rgb[0::3], rgb[2::3] = raw[2::3], raw[0::3]
                    return png(width, height, bytes(rgb))
                self.to_disk.put((f'{number:05d}.rgb.png', shown))
                out['files'].append(f'{number:05d}.rgb.png')
        return out, wrong

    def hear(self, way, peer, data, cut=False):
        """`cut`: this message ended short by the desk's own closing, or by the server's on a rude connection, which is
        its right: kept in the row, not noted against the server."""
        came = self.now()
        message, buffers = wire.read_message(data)
        with self.lock:
            number = len(self.heard)
            row = OrderedDict(number=number, t=came, way=way, peer=f'{peer[0]}:{peer[1]}', bytes=len(data), **message)
            for name, raw in buffers.items():
                fields, part = row['fields'], name[:-len('Buffer')]
                bgr = (row['layer']['VersionMajor'], row['layer']['VersionMinor']) < (1, 1)
                kind = fields.get(part + 'Format')
                if kind in ('fJPG', 'fPNG'):
                    if len(raw) < 12:
                        row['problems'].append('a fragment is shorter than its preamble')
                    else:
                        fields['Fragment'] = OrderedDict(zip(('FrameIndex', 'FragmentCount', 'FragmentIndex', 'FragmentByteOffset'),
                                                             struct.unpack('<IHHI', raw[:12])))
                shown, wrong = self.picture(number, kind, fields.get(part + 'Width'), fields.get(part + 'Height'), raw, bgr)
                row['picture'] = shown
                row['problems'] += wrong
            self.heard.append(row)
            for problem in [] if cut else row['problems']:
                self.note(f"{row['name']}: {problem}", number)
        return row

    def keep_sent(self, way, name, index, size, **more):
        with self.lock:
            self.sent.append(OrderedDict(t=self.now(), way=way, name=name, RequestIndex=index, bytes=size, **more))
            return self.sent[-1]

    def write(self):
        self.to_disk.join()
        with self.lock:
            told = OrderedDict(self.about, counts=Counter(row['name'] for row in self.heard), noted=self.noted, rude=self.rude,
                               sent=self.sent, heard=self.heard)
            text = json.dumps(told, indent=1)
        after = self.out / 'heard.json.new'
        after.write_text(text, encoding='utf-8')
        os.replace(after, self.out / 'heard.json')


class Ear(threading.Thread):
    """Hears both multicast groups, and tells who the desk is once a second."""

    def __init__(self, log, place, name):
        super().__init__(daemon=True)
        self.log, self.place, self.title = log, place, name
        self.socks = {}
        for group in wire.GROUPS:
            self.socks[group] = place.multicast(group, wire.PORT)
        self.over, self.strangers = threading.Event(), 0
        self.mine = wire.pinf('PLoc', ListeningTCPPort=0, Type='LightingConsole', Name=name, State='Running')
        log.own.add(self.mine)
        self.servers = OrderedDict()

    def run(self):
        ears = [threading.Thread(target=self.hear, args=at, daemon=True) for at in self.socks.items()]
        for ear in ears:
            ear.start()
        while not self.over.is_set():
            for group, sock in self.socks.items():
                try:
                    sock.sendto(self.mine, (group, wire.PORT))
                    self.log.keep_sent(f'udp {group}', 'PINF/PLoc', 0, len(self.mine))
                except OSError as error:
                    self.log.note(f'the desk could not send to {group}: {error}')
            self.over.wait(1.0)

    def hear(self, group, sock):
        sock.settimeout(0.3)
        while not self.over.is_set():
            try:
                data, peer = sock.recvfrom(65535)
            except socket.timeout:
                continue
            except OSError:
                if self.over.is_set():
                    return
                continue
            if data in self.log.own:
                continue
            if not self.place.allows(peer[0]):
                self.strangers += 1  # not of this network: neither read nor kept
                continue
            row = self.log.hear(f'udp {group}', peer, data)
            if row['name'] == 'PINF/PLoc' and row['fields'].get('Type') == 'MediaServer' and row['fields'].get('ListeningTCPPort'):
                self.servers.setdefault((peer[0], row['fields']['ListeningTCPPort']), row['number'])

    def close(self):
        self.over.set()
        time.sleep(0.4)
        for sock in self.socks.values():
            sock.close()


class Session:
    """One TCP connection to the server, heard by a thread of its own."""

    def __init__(self, log, place, server, version, title='polite', before=None):
        self.log, self.version, self.title, self.server = log, version, title, server
        self.sock = place.connect(*server, before=before)
        self.sock.settimeout(None)
        self.index, self.rows, self.requests = 0, [], OrderedDict()
        self.news, self.ended, self.end = threading.Condition(), False, None
        self.closing = False  # set before the desk's own shutdown, which can end a message half read
        self.thread = threading.Thread(target=self.hear, daemon=True)

    def start(self):
        self.thread.start()
        return self

    def exactly(self, count, begun=False):
        """`begun`: a message's header has come, so an error here ends that message and must not lose it."""
        got = bytearray()
        while len(got) < count:
            try:
                more = self.sock.recv(min(65536, count - len(got)))
            except OSError:
                if got or begun:
                    break  # what came before a reset is still heard; the next read tells of the reset
                raise
            if not more:
                break
            got += more
        return bytes(got)

    def hear(self):
        end = 'the server closed it'
        try:
            while True:
                head = self.exactly(wire.HEADER_BYTES)
                if len(head) < wire.HEADER_BYTES:
                    if head:
                        self.take(head, True)
                        end = 'the server closed it inside a header'
                    break
                told = wire.read_header(head)
                size = told['MessageSize']
                if told['Cookie'] != 'CITP' or size < wire.HEADER_BYTES or size > LARGEST:
                    self.take(head)
                    end = 'the desk closed it: the stream is out of step or its size is no size'
                    self.log.note(f'{self.title}: {end}')
                    break
                data = head + self.exactly(size - wire.HEADER_BYTES, True)
                self.take(data, len(data) < size)
                if len(data) < size:
                    end = 'the server closed it inside a message'
                    break
        except OSError as error:
            end = f'{type(error).__name__}: {error}'
        with self.news:
            self.ended, self.end = True, end
            self.news.notify_all()

    def take(self, data, cut=False):
        row = self.log.hear(f'tcp {self.title}', self.server, data, cut and (self.closing or self.title.startswith('rude')))
        index = (row['citp'] or {}).get('RequestIndex_or_InResponseTo') or 0
        with self.news:
            self.rows.append(row)
            if index in self.requests and row['name'] not in ('MSEX/LSta',):
                self.requests[index].setdefault('answers', []).append(row['number'])
                self.requests[index].setdefault('first_answer_s', round(row['t'] - self.requests[index]['t'], 4))
            elif index and row['name'] not in ('MSEX/LSta',):
                self.log.note(f"{row['name']} answers request {index}, which this connection never sent", row['number'])
            self.news.notify_all()

    def send(self, cookie, version=None, **values):
        self.index = self.index % 65535 + 1
        data = wire.msex(cookie, version or self.version, self.index, **values)
        row = self.log.keep_sent(f'tcp {self.title}', f'MSEX/{cookie}', self.index, len(data),
                                 fields={k: [each.hex() if isinstance(each, bytes) else each for each in v] if isinstance(v, list) else v
                                         for k, v in values.items()})
        self.requests[self.index] = row
        self.sock.sendall(data)
        return self.index

    def raw(self, data, name):
        row = self.log.keep_sent(f'tcp {self.title}', name, 0, len(data), begins=data[:64].hex())
        at = 0  # every whole message in it counts as asked, by its own index
        while data[at:at + 4] == b'CITP' and len(data) - at >= wire.HEADER_BYTES:
            told = wire.read_header(data[at:])
            if told['RequestIndex_or_InResponseTo']:
                self.requests.setdefault(told['RequestIndex_or_InResponseTo'], row)
            if told['MessageSize'] < wire.HEADER_BYTES:
                break
            at += told['MessageSize']
        self.sock.sendall(data)

    def wait(self, found, seconds):
        """What `found` gives for the rows heard, once it gives something, or None at the end."""
        until = time.monotonic() + seconds
        with self.news:
            while True:
                got = found(self.rows)
                left = until - time.monotonic()
                if got or left <= 0 or self.ended:
                    return got or None
                self.news.wait(left)

    def answers(self, cookies, begin, enough, seconds, index):
        """The rows named `cookies` after row `begin`: `enough` of them, or a Nack for `index`, or what came in time."""
        def mine(rows):
            ours = [r for r in rows[begin:] if (r['citp'] or {}).get('RequestIndex_or_InResponseTo') in (0, index)]
            got = [r for r in ours if r['name'][5:] in cookies]
            nack = any(r['name'] == 'MSEX/Nack' for r in ours)
            return got, nack
        self.wait(lambda rows: len(mine(rows)[0]) >= enough or mine(rows)[1], seconds)
        with self.news:
            return mine(self.rows)

    def hello(self, name, client_info, order):
        self.raw(wire.pinf('PNam', Name=name), 'PINF/PNam')
        if client_info:
            listed = [(1, 0), (1, 1), (1, 2)] if self.version == (1, 2) else [self.version]
            pairs = [bytes((minor, major) if order == 'minor-first' else (major, minor)) for major, minor in listed]
            self.send('CInf', (1, 2), SupportedMSEXVersions=pairs)

    def close(self):
        self.closing = True
        try:
            self.sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.sock.close()
        if self.thread.is_alive():
            self.thread.join(2.0)


def named_versions(rows):
    """The versions 1.0 to 1.2 a SInf names, by whichever byte order names any."""
    for reading in ('most_significant_is_major', 'first_byte_is_major'):
        got = [row[reading] for row in rows if row[reading].startswith('1.')]
        if got:
            return got, reading
    return [], None


def polite(args, log, ear, session):
    """The whole visit of a desk that keeps to the text."""
    version, about = session.version, log.about
    told = about['session'] = OrderedDict(version=args.msex)
    wants_info = args.client_info == 'always' or (args.client_info == 'auto' and version == (1, 2))
    session.hello(args.name, wants_info, args.version_bytes)
    own = (1, 2) if version == (1, 2) else (1, 0)
    info = session.wait(lambda rows: next((r for r in rows if r['name'] == 'MSEX/SInf'
                                           and ((r['layer']['VersionMajor'], r['layer']['VersionMinor']) >= (1, 2)) == (own == (1, 2))), None), 5.0)
    if info is None:
        log.note(f'no SInf a desk of {args.msex} can read came in 5 seconds')
        told['ended'] = 'by the desk, which knows no version to speak'
        return
    fields = (info or {}).get('fields') or {}
    told['server_information'] = (info or {}).get('number')
    if not any(r['name'] == 'PINF/PNam' for r in session.rows):
        log.note('the server sent no PINF/PNam after the connection')
    types, thumbs, streams = [1, 2], ['RGB8', 'JPEG'], ['RGB8', 'JPEG']
    if version == (1, 2) and fields:
        named, reading = named_versions(fields.get('SupportedMSEXVersions') or [])
        told.update(versions=named, version_reading=reading)
        spoken = f"{info['layer']['VersionMajor']}.{info['layer']['VersionMinor']}"
        if spoken not in named:
            log.note(f'the 1.2 SInf speaks {spoken} and lists {named}', info['number'])
        types = [bit + 1 for bit in range(16) if (fields.get('SupportedLibraryTypes') or 0) >> bit & 1]
        thumbs, streams = fields.get('ThumbnailFormats') or [], fields.get('StreamFormats') or []
        for what, formats in (('ThumbnailFormats', thumbs), ('StreamFormats', streams)):
            if 'RGB8' not in formats:
                log.note(f'{what} lacks RGB8, which the text requires', info['number'])
    elif version == (1, 1):
        types = list(range(1, 10))
    told.update(library_types=types, thumbnail_formats=thumbs, stream_formats=streams)

    libraries = told['libraries'] = []
    for kind in types:
        parents = [[0, 0, 0, 0]] if version >= (1, 1) else [None]
        while parents:
            parent, begin = parents.pop(0), len(session.rows)
            index = session.send('GELI', LibraryType=kind, LibraryNumbers=[], **({} if parent is None else {'LibraryParentId': parent}))
            got, nack = session.answers(('ELIn',), begin, 1, 3.0, index)
            if not got:
                log.note(f'GELI for type {kind} under {parent}: ' + ('a Nack' if nack else 'no answer in 3 seconds'))
                continue
            if got[0]['fields'].get('LibraryType') != kind:
                log.note(f"ELIn is for type {got[0]['fields'].get('LibraryType')}, type {kind} was asked for", got[0]['number'])
            rows = got[0]['fields'].get('ElementLibraryInformation') or []
            for at, row in enumerate(rows):
                place = row.get('Id') if parent is not None else row.get('Number')
                libraries.append(OrderedDict(type=kind, id=place, name=row.get('Name'), elements=row.get('ElementCount'),
                                             sub_libraries=row.get('LibraryCount', 0)))
                if row.get('DMXRangeMin', 0) > row.get('DMXRangeMax', 0):
                    log.note(f'library {place}: its DMX range runs backwards', got[0]['number'])
                if parent is not None and place:
                    if place[0] != parent[0] + 1 or place[1:1 + parent[0]] != parent[1:1 + parent[0]]:
                        log.note(f'library {place} stands under {parent}', got[0]['number'])
                    elif version == (1, 2) and place[place[0]] != at:
                        log.note(f'library {place} is the {at}th of its level: 1.2 counts them from 0 without a gap', got[0]['number'])
                    if row.get('LibraryCount') and place[0] < 3 and len(parents) < 300:
                        parents.append(place)

    def library(entry):
        return {'LibraryNumber': entry['id']} if version == (1, 0) else {'LibraryId': entry['id']}

    for entry in [each for each in libraries if each['elements'] and each['id'] is not None][:64]:
        begin, answer = len(session.rows), ELEMENT_ANSWER.get(entry['type'], 'GLEI')
        index = session.send('GEIn', LibraryType=entry['type'], ElementNumbers=[], **library(entry))
        got, nack = session.answers((answer,), begin, 1, 3.0, index)
        if not got:
            log.note(f"GEIn for library {entry['id']} of type {entry['type']}: " + ('a Nack' if nack else f'no {answer} in 3 seconds'))
            continue
        rows = next((v for v in got[0]['fields'].values() if isinstance(v, list) and v and isinstance(v[0], dict)), [])
        entry['numbers'] = [row.get('Number', row.get('ElementNumber')) for row in rows]
        if len(rows) != entry['elements']:
            log.note(f"library {entry['id']} says {entry['elements']} elements and {len(rows)} came", got[0]['number'])
        if version == (1, 2) and entry['numbers'] != list(range(len(rows))):
            log.note(f"library {entry['id']}: its elements are numbered {entry['numbers'][:20]}, not from 0 without a gap", got[0]['number'])
        if len(set(entry['numbers'])) != len(rows):
            log.note(f"library {entry['id']}: two elements have one number", got[0]['number'])

    width, height = (int(part) for part in args.thumb.split('x'))
    for form in [each for each in args.formats.split(',') if each]:
        form = form.ljust(4)
        if form not in thumbs:
            log.note(f'{form} thumbnails are not offered: not asked for')
            continue
        size = {'ThumbnailFormat': form, 'ThumbnailWidth': width, 'ThumbnailHeight': height, 'ThumbnailFlags': 1}
        for kind in sorted({entry['type'] for entry in libraries if entry['type'] in (1, 2)}):
            # Count 0 asks for all there are, which with sub libraries is every level's.
            wanted, begin = sum(entry['type'] == kind for entry in libraries), len(session.rows)
            all_of = {'LibraryNumbers': []} if version == (1, 0) else {'LibraryIds': []}
            index = session.send('GELT', LibraryType=kind, **size, **all_of)
            got, nack = session.answers(('ELTh',), begin, wanted, 4.0, index)
            told.setdefault('library_thumbnails', []).append(OrderedDict(type=kind, format=form, libraries=wanted, came=len(got), nack=nack))
            if len(got) < wanted:
                log.note(f'{len(got)} {form} thumbnails came for the {wanted} libraries of type {kind}' + (', and a Nack' if nack else ''))
            check_pictures(log, got, form, width, height, form)
        # GETh's LibraryType is 1 or 2: no other type has thumbnails.
        for entry in [each for each in libraries if each.get('numbers') and each['type'] in (1, 2)][:64]:
            begin = len(session.rows)
            index = session.send('GETh', LibraryType=entry['type'], ElementNumbers=[], **size, **library(entry))
            got, nack = session.answers(('EThn',), begin, len(entry['numbers']), 4.0, index)
            told.setdefault('element_thumbnails', []).append(OrderedDict(type=entry['type'], library=entry['id'], format=form,
                                                                         elements=len(entry['numbers']), came=len(got), nack=nack))
            check_pictures(log, got, form, width, height, form)
            if len(got) < len(entry['numbers']):
                log.note(f"{len(got)} {form} thumbnails came for the {len(entry['numbers'])} elements of library {entry['id']}, type {entry['type']}"
                         + (', and a Nack' if nack else ''))
            place = 'LibraryNumber' if version == (1, 0) else 'LibraryId'
            for row in got:
                if row['fields'].get(place) != entry['id'] or row['fields'].get('ElementNumber') not in entry['numbers']:
                    log.note(f"a thumbnail of {row['fields'].get(place)} number {row['fields'].get('ElementNumber')} came for library "
                             f"{entry['id']}, whose elements are {entry['numbers'][:20]}", row['number'])

    begin, at = len(session.rows), time.monotonic()
    while time.monotonic() - at < args.status_seconds and not session.ended:
        time.sleep(0.05)
    states = [r for r in session.rows if r['name'] == 'MSEX/LSta']
    came = [r for r in session.rows[begin:] if r['name'] == 'MSEX/LSta']
    apart = [round(b['t'] - a['t'], 3) for a, b in zip(came, came[1:])]
    told['layer_status'] = OrderedDict(heard=len(states), while_only_listening=len(came), seconds=args.status_seconds,
                                       longest_apart_s=max(apart, default=None), shortest_apart_s=min(apart, default=None))
    if not states:
        log.note('no LSta came: the text makes it mandatory')
    layers = fields.get('LayerCount')
    if states and layers is not None and states[-1]['fields'].get('LayerCount') != layers:
        log.note(f"SInf has {layers} layers and LSta {states[-1]['fields'].get('LayerCount')}", states[-1]['number'])

    index = session.send('GVSr')
    got, nack = session.answers(('VSrc',), begin, 1, 3.0, index)
    sources = (got[0]['fields'].get('SourceInformation') or []) if got else []
    if not got:
        log.note('GVSr: ' + ('a Nack' if nack else 'no VSrc in 3 seconds'))
    told['video_sources'] = [(row.get('SourceIdentifier'), row.get('SourceName')) for row in sources]
    if sources:
        size, fps = args.stream.split('@')
        for form in [each.ljust(4) for each in args.stream_formats.split(',') if each]:
            if form not in streams:
                log.note(f'{form} streams are not offered: not asked for')
                continue
            watch(args, log, session, sources[0]['SourceIdentifier'], form, [int(p) for p in size.split('x')], int(fps), fields.get('UUID'))
    if not session.ended:
        told['ended'] = 'by the desk'
    else:
        told['ended'] = session.end
        log.note(f'the server ended the session: {session.end}')


def check_pictures(log, rows, form, width, height, asked):
    for row in rows:
        fields = row['fields']
        if fields.get('ThumbnailFormat') != form:
            log.note(f"a thumbnail came as {fields.get('ThumbnailFormat')}, {asked} was asked for", row['number'])
        if (fields.get('ThumbnailWidth') or 0) > width or (fields.get('ThumbnailHeight') or 0) > height:
            log.note(f"a thumbnail is {fields.get('ThumbnailWidth')} x {fields.get('ThumbnailHeight')}, more than the "
                     f'{width} x {height} asked for as the most (flag 0x01)', row['number'])


def watch(args, log, session, source, form, size, fps, uuid):
    """A subscription kept up for a while, then left to run out, then one single frame."""
    timeout, told = 2, OrderedDict(source=source, format=form, asked=[*size, fps], timeout_s=2)
    log.about['session'].setdefault('streams', []).append(told)

    def by_way(since):
        with log.lock:
            rows = [r for r in log.heard if r['name'] == 'MSEX/StFr' and r['t'] >= since
                    and r['fields'].get('SourceIdentifier') == source and r['fields'].get('FrameFormat') == form]
        ways = OrderedDict()
        for row in rows:
            ways.setdefault(row['way'], []).append(row)
        return ways

    def frames(since):
        """A server may send each frame to both groups, and a desk listens to one: the frames of the fuller way."""
        return max(by_way(since).values(), key=len, default=[])

    def ask(seconds):
        session.send('RqSt', SourceIdentifier=source, FrameFormat=form, FrameWidth=size[0], FrameHeight=size[1], FPS=fps, Timeout=seconds)
        return log.now()
    # Nothing of an earlier subscription may still run when this one is counted.
    began = last = ask(timeout)
    while log.now() - began < args.stream_seconds and not session.ended:
        time.sleep(0.05)
        if log.now() - last >= timeout / 2:
            last = ask(timeout)
    kept = frames(began)
    time.sleep(timeout + 1.5)
    after = [r for r in frames(began) if r['t'] > last + timeout + 0.5]
    told.update(frames=len(kept), seconds=round(log.now() - began - timeout - 1.5, 2), first_frame_s=round(kept[0]['t'] - began, 3) if kept else None,
                after_it_ran_out=len(after), sizes=sorted({f"{r['fields'].get('FrameWidth')}x{r['fields'].get('FrameHeight')}" for r in kept}),
                ways=sorted({r['way'].split()[0] for r in kept}), each_way=OrderedDict((way, len(rows)) for way, rows in by_way(began).items()))
    if not kept:
        log.note(f'no {form} frame came for the subscription')
    if after:
        log.note(f'{len(after)} {form} frames came more than half a second after the subscription ran out', after[0]['number'])
    if 'tcp' in told['ways'] and session.version >= (1, 1):
        log.note(f'{form} frames came by TCP: from 1.1 on they go by multicast only')
    if session.version == (1, 2):
        wrong = [r for r in kept if r['fields'].get('MediaServerUUID') != uuid]
        if wrong:
            log.note(f'{len(wrong)} frames carry another UUID than SInf', wrong[0]['number'])
    one = ask(0)
    time.sleep(1.5)
    told['for_timeout_0'] = len(frames(one)) if form in ('RGB8', 'JPEG', 'PNG ') else None
    if told['for_timeout_0'] not in (None, 1):
        log.note(f"RqSt with timeout 0 gave {told['for_timeout_0']} {form} frames, one was asked for")


# ---- the rude side: each on a connection of its own, and after each the server must still answer a polite desk ----

class Rude:
    def __init__(self, args, log, place, server):
        self.args, self.log, self.place, self.server, self.version = args, log, place, server, VERSIONS[args.msex]

    def session(self, title, before=None):
        return Session(self.log, self.place, self.server, self.version, f'rude {title}', before)

    def ask_all(self, index=0, count=None):
        """A whole, correct GELI for all media libraries."""
        values = {'LibraryType': 1, 'LibraryNumbers': []}
        if self.version >= (1, 1):
            values['LibraryParentId'] = [0, 0, 0, 0]
        if count is not None:
            values['LibraryCount'] = count
        return wire.msex('GELI', self.version, index, **values)

    def hello(self):
        out = wire.pinf('PNam', Name='rude desk')
        if self.version == (1, 2):
            out += wire.msex('CInf', (1, 2), 0, SupportedMSEXVersions=[0x0102])
        return out

    def well(self, seconds=5.0):
        """How long a new polite desk waits for its libraries, or None."""
        began = time.monotonic()
        try:
            desk = Session(self.log, self.place, self.server, self.version, 'health').start()
        except OSError:
            return None
        try:
            desk.raw(self.hello() + self.ask_all(7), 'a polite GELI')
            got = desk.wait(lambda rows: any(r['name'] == 'MSEX/ELIn' for r in rows), seconds)
        except OSError:
            got = None
        desk.close()
        return round(time.monotonic() - began, 3) if got else None

    def met(self, desk, seconds=1.5):
        """What the server did with a connection within some time."""
        end = time.monotonic() + seconds
        while time.monotonic() < end and not desk.ended:
            time.sleep(0.02)
        names = Counter(r['name'] for r in desk.rows)
        out = OrderedDict(kept_open=not desk.ended, end=desk.end, heard=names)
        desk.close()
        return out

    def bytes_then(self, title, *parts, hello=True, then=None, seconds=1.5, asks=()):
        desk, cut = self.session(title).start(), None
        desk.requests.update({index: OrderedDict(t=self.log.now()) for index in asks})
        try:
            if hello:
                desk.raw(self.hello(), 'its hello')
            for data in parts:
                desk.raw(data, title)
            if then:
                desk.raw(then, 'a correct GELI after it')
        except OSError as error:
            cut = f'the server closed it while the desk sent ({type(error).__name__})'
        out = self.met(desk, seconds)
        out['cut_off'] = cut
        return out

    # -- malformed headers --
    def wrong_cookie(self):
        return self.bytes_then('wrong_cookie', wire.citp(b'MSEX', b'\1\2GVSr', cookie=b'PTIC'), then=self.ask_all(9))

    def wrong_citp_version(self):
        return self.bytes_then('wrong_citp_version', wire.citp(b'MSEX', wire.msex_body('GVSr', self.version), 3, version=(9, 9)), then=self.ask_all(9))

    def size_zero(self):
        return self.bytes_then('size_zero', wire.citp(b'MSEX', b'\1\2GVSr', size=0), then=self.ask_all(9))

    def size_below_a_header(self):
        return self.bytes_then('size_below_a_header', wire.citp(b'MSEX', b'\1\2GVSr', size=19), then=self.ask_all(9))

    def size_of_a_bare_header(self):
        return self.bytes_then('size_of_a_bare_header', wire.citp(b'MSEX', b''), then=self.ask_all(9))

    def parts_beyond_their_count(self):
        body = wire.msex_body('GVSr', self.version)
        return self.bytes_then('parts_beyond_their_count', wire.citp(b'MSEX', body, 3, parts=2, part=5),
                               wire.citp(b'MSEX', body, 3, parts=0, part=0), then=self.ask_all(9))

    def parts_that_never_end(self):
        body = wire.msex_body('GVSr', self.version)
        return self.bytes_then('parts_that_never_end', *[wire.citp(b'MSEX', body + bytes(1000), 3, parts=65535, part=n) for n in range(300)])

    # -- endless lengths --
    def size_endless(self):
        head = wire.citp(b'MSEX', wire.msex_body('GVSr', self.version), size=0xFFFFFFFF)
        return self.bytes_then('size_endless', head, *[bytes(65536)] * 128, seconds=3.0)

    def size_endless_and_silent(self):
        return self.bytes_then('size_endless_and_silent', wire.citp(b'MSEX', b'\1\2', size=0x7FFFFFFF), seconds=6.0)

    def counts_that_lie(self):
        most = 0xFFFF if self.version == (1, 2) else 0xFF
        return self.bytes_then('counts_that_lie', self.ask_all(3, count=most), then=self.ask_all(9))

    def a_name_without_an_end(self):
        return self.bytes_then('a_name_without_an_end', wire.citp(b'PINF', b'PNam' + b'A' * 200000), then=self.ask_all(9))

    def a_body_cut_off(self):
        desk = self.session('a_body_cut_off').start()
        desk.raw(self.hello() + wire.citp(b'MSEX', b'\1\2GELI', size=500), 'a_body_cut_off')
        desk.sock.shutdown(socket.SHUT_WR)
        return self.met(desk, 3.0)

    # -- messages nobody knows --
    def an_unknown_message(self):
        got = self.bytes_then('an_unknown_message', wire.citp(b'MSEX', bytes(self.version) + b'Zzzz' + b'abc', 5), then=self.ask_all(9))
        got['reading'] = 'a Nack' if got['heard'].get('MSEX/Nack') else 'silence'
        return got

    def an_unknown_layer(self):
        return self.bytes_then('an_unknown_layer', wire.citp(b'QQQQ', b'whatever', 5), then=self.ask_all(9))

    def a_version_nobody_has(self):
        return self.bytes_then('a_version_nobody_has', wire.citp(b'MSEX', b'\x09\x09GELI\x01' + bytes(6), 5), then=self.ask_all(9))

    def numbers_that_are_not_there(self):
        size = {'ThumbnailFormat': 'RGB8', 'ThumbnailWidth': 0, 'ThumbnailHeight': 65535, 'ThumbnailFlags': 255, 'LibraryType': 255}
        place = {'LibraryNumber': 255} if self.version == (1, 0) else {'LibraryId': [3, 255, 255, 255]}
        return self.bytes_then('numbers_that_are_not_there',
                               wire.msex('GETh', self.version, 3, ElementNumbers=[255] * 200, **size, **place),
                               wire.msex('GEIn', self.version, 4, LibraryType=1, ElementNumbers=[255], **place),
                               wire.msex('RqSt', self.version, 5, SourceIdentifier=65535, FrameFormat='hex:00ff00ff', FrameWidth=65535,
                                         FrameHeight=65535, FPS=255, Timeout=1), then=self.ask_all(9))

    # -- correct messages, awkwardly sent: these must be answered --
    def one_byte_at_a_time(self):
        data = self.hello() + self.ask_all(9)
        return self.bytes_then('one_byte_at_a_time', *[data[n:n + 1] for n in range(len(data))], hello=False, asks=(9,))

    def forty_requests_at_once(self):
        desk = self.session('forty_requests_at_once').start()
        began = time.monotonic()
        desk.raw(self.hello() + b''.join(self.ask_all(100 + n) for n in range(40)), 'forty GELI in one send')
        lists = lambda rows: [r for r in rows if r['name'] == 'MSEX/ELIn']  # noqa: E731
        desk.wait(lambda rows: len(lists(rows)) >= 40, 10.0)
        took, got = round(time.monotonic() - began, 3), lists(desk.rows)
        out = self.met(desk, 0.3)
        out.update(answers=len(got), seconds=took,
                   answered_indexes=sorted({r['citp']['RequestIndex_or_InResponseTo'] for r in got}))
        return out

    def forty_desks_at_once(self):
        desks, refused, lock = [], [], threading.Lock()

        def one(number):
            try:
                desk = self.session(f'desk {number} of forty').start()
                desk.raw(self.hello() + self.ask_all(9), 'a correct GELI')
                with lock:
                    desks.append(desk)
            except OSError as error:
                with lock:
                    refused.append(type(error).__name__)
        many = [threading.Thread(target=one, args=(n,)) for n in range(40)]
        for each in many:
            each.start()
        for each in many:
            each.join(10)
        answered = [desk for desk in desks if desk.wait(lambda rows: any(r['name'] == 'MSEX/ELIn' for r in rows), 5.0)]
        out = OrderedDict(connected=len(desks), refused=len(refused), answered=len(answered), closed_by_server=sum(d.ended for d in desks))
        for desk in desks:
            desk.close()
        return out

    # -- connections that do nothing, or read nothing --
    def reads_nothing(self):
        """Asks and asks and never reads, while another desk is timed."""
        small = lambda sock: sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 2048)  # noqa: E731
        desk = self.session('reads_nothing', small)  # its thread is never started
        desk.sock.settimeout(0.5)
        size = {'ThumbnailFormat': 'RGB8', 'ThumbnailWidth': 128, 'ThumbnailHeight': 96, 'ThumbnailFlags': 1, 'LibraryType': 1}
        place = {'LibraryNumber': 0} if self.version == (1, 0) else {'LibraryId': [1, 0, 0, 0]}
        ask = wire.msex('GETh', self.version, 11, ElementNumbers=[], **size, **place) + self.ask_all(12)
        sent, stopped = 0, None
        try:
            desk.sock.sendall(self.hello())
            for _ in range(400):
                desk.sock.sendall(ask)
                sent += 1
        except socket.timeout:
            stopped = 'the server stopped reading'
        except OSError as error:
            stopped = f'{type(error).__name__}: the server closed it'
        beside = [self.well() for _ in range(3)]
        time.sleep(3.0)
        beside.append(self.well())
        try:
            desk.sock.sendall(ask)
            desk.sock.sendall(ask)
        except socket.timeout:
            stopped = stopped or 'the server stopped reading'
        except OSError as error:
            stopped = f'{type(error).__name__}: the server closed it'
        desk.sock.close()
        self.log.keep_sent('tcp rude reads_nothing', 'GETh and GELI', 11, sent * len(ask), times=sent)
        if None in beside:
            self.log.note('while one desk reads nothing, another got no answer in 5 seconds')
        return OrderedDict(requests_sent=sent, stopped=stopped, another_desk_waited_s=beside)

    def says_nothing(self):
        return self.bytes_then('says_nothing', hello=False, seconds=4.0)

    def gone_without_a_word(self):
        for _ in range(20):
            desk = self.session('gone_without_a_word')
            desk.sock.sendall(self.hello() + self.ask_all(9))
            desk.sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack('hh' if sys.platform == 'win32' else 'ii', 1, 0))
            desk.sock.close()  # a reset, with the answer on its way
        return OrderedDict(times=20)

    def rubbish_by_multicast(self):
        rows = [b'', b'CITP', bytes(65000), wire.citp(b'PINF', b'PLoc'), wire.citp(b'PINF', b'PLoc\xff\xffMediaServer'),
                wire.citp(b'PINF', b'PLoc' + b'\0\0' + b'x' * 60000), wire.citp(b'MSEX', b'\1\2StFr', size=0xFFFFFFFF),
                wire.pinf('PLoc', ListeningTCPPort=1, Type='MediaServer', Name='\u00e9' * 3000, State='')]
        self.log.own.update(rows)
        for group in wire.GROUPS:
            sock = self.place.multicast(group, wire.PORT)
            for data in rows * 5:
                try:
                    sock.sendto(data, (group, wire.PORT))
                except OSError as error:
                    self.log.note(f'the desk could not send {len(data)} bytes to {group}: {error}')
            sock.close()
        return OrderedDict(datagrams=len(rows) * 5 * len(wire.GROUPS))

    NAMES = ('wrong_cookie', 'wrong_citp_version', 'size_zero', 'size_below_a_header', 'size_of_a_bare_header', 'parts_beyond_their_count',
             'parts_that_never_end', 'size_endless', 'size_endless_and_silent', 'counts_that_lie', 'a_name_without_an_end',
             'a_body_cut_off', 'an_unknown_message', 'an_unknown_layer', 'a_version_nobody_has', 'numbers_that_are_not_there',
             'one_byte_at_a_time', 'forty_requests_at_once', 'forty_desks_at_once', 'reads_nothing', 'says_nothing',
             'gone_without_a_word', 'rubbish_by_multicast')
    # Correct messages, which the text wants answered, whatever comes before or beside them.
    ANSWERED = ('one_byte_at_a_time', 'an_unknown_message', 'an_unknown_layer')

    def run(self, names):
        before = self.well()
        self.log.rude.append(OrderedDict(name='before any of them', another_desk_waited_s=before))
        if before is None:
            self.log.note('a polite desk got no libraries before the rude ones began')
        for name in names:
            row = OrderedDict(name=name, t=self.log.now())
            try:
                row.update(getattr(self, name)())
            except OSError as error:
                row['error'] = f'{type(error).__name__}: {error}'
            row['a_polite_desk_after_it_waited_s'] = self.well()
            self.log.rude.append(row)
            if row['a_polite_desk_after_it_waited_s'] is None:
                self.log.note(f'after {name} a polite desk got no answer in 5 seconds')
            if name in self.ANSWERED and not (row.get('heard') or {}).get('MSEX/ELIn'):
                self.log.note(f'{name}: the correct request on that connection was not answered')
            if name == 'forty_requests_at_once' and row.get('answers') != 40:
                self.log.note(f"forty requests at once: {row.get('answers')} answers")
            print(f"rude {name}: {json.dumps(row, default=str)[:260]}", flush=True)
            self.log.write()


def main():
    parser = argparse.ArgumentParser(description='A stand-in lighting desk that speaks CITP, to test a media server.')
    parser.add_argument('--interface', required=True, help='127.0.0.1, this computer alone')
    parser.add_argument('--out', required=True, type=Path, help='a new folder')
    parser.add_argument('--msex', choices=VERSIONS, default='1.2')
    parser.add_argument('--server', help='<address>:<port>, instead of finding one')
    parser.add_argument('--find-seconds', type=float, default=8.0)
    parser.add_argument('--formats', default='RGB8,JPEG')
    parser.add_argument('--thumb', default='128x96')
    parser.add_argument('--stream-formats', default='RGB8,JPEG')
    parser.add_argument('--stream', default='160x120@10')
    parser.add_argument('--stream-seconds', type=float, default=4.0)
    parser.add_argument('--status-seconds', type=float, default=3.0)
    parser.add_argument('--client-info', choices=('auto', 'always', 'never'), default='auto')
    parser.add_argument('--version-bytes', choices=('minor-first', 'major-first'), default='minor-first')
    parser.add_argument('--rude', default='none')
    parser.add_argument('--polite-off', action='store_true')
    parser.add_argument('--name', default='Stand-in desk')
    args = parser.parse_args()
    names = list(Rude.NAMES) if args.rude == 'all' else [] if args.rude == 'none' else args.rude.split(',')
    for name in names:
        if name not in Rude.NAMES:
            parser.error(f'{name} is no rudeness; there are: {", ".join(Rude.NAMES)}')
    try:
        place = Place(args.interface)
        if args.server and not place.allows(args.server.rpartition(':')[0]):
            raise Refused(f'{args.server} is not on {place.network}')
    except Refused as why:
        print(f'refused: {why}', file=sys.stderr)
        return 2
    if args.out.exists():
        parser.error(f'{args.out} exists: --out takes a new folder')
    args.out.mkdir(parents=True)
    log = Log(args.out)
    log.about.update(desk='stand-in-citp-desk', began=datetime.now(timezone.utc).isoformat(timespec='seconds'), interface=args.interface,
                     network=str(place.network), msex=args.msex, options={k: str(v) for k, v in vars(args).items()},
                     specification='Specification.md at c1d666d5', finished=False)
    ear = Ear(log, place, args.name)
    ear.start()
    code = 1
    try:
        until = time.monotonic() + args.find_seconds
        while not ear.servers and time.monotonic() < until and not args.server:
            time.sleep(0.05)
        log.about['servers_found'] = [OrderedDict(address=f'{host}:{port}', heard=row) for (host, port), row in ear.servers.items()]
        if args.server:
            host, _, port = args.server.rpartition(':')
            server = (host, int(port))
        elif ear.servers:
            server = next(iter(ear.servers))
        else:
            log.note(f'no media server said where it is in {args.find_seconds} seconds')
            server = None
        if server:
            log.about['server'] = f'{server[0]}:{server[1]}'
            if not args.polite_off:
                session = Session(log, place, server, VERSIONS[args.msex]).start()
                try:
                    polite(args, log, ear, session)
                finally:
                    session.close()
            if names:
                Rude(args, log, place, server).run(names)
            code = 0
    except (OSError, Refused) as error:
        log.note(f'the session ended: {type(error).__name__}: {error}')
        log.about['error'] = f'{type(error).__name__}: {error}'
    finally:
        ear.close()
        log.about.update(strangers=ear.strangers, finished=code == 0, seconds=log.now(), pictures_kept=log.pictures)
        log.write()
    print(f"{args.out / 'heard.json'}: {len(log.heard)} heard, {len(log.noted)} noted, exit {code}")
    return code


if __name__ == '__main__':
    sys.exit(main())
