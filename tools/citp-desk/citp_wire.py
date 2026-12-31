"""CITP's messages as the specification lays them out: CITP base, PINF, and MSEX 1.0, 1.1 and 1.2.

Written from Specification.md of bitbucket.org/lars_wernlund/citp at commit c1d666d5ea7cc69ea8d9803d702b5aac04274984.
Nothing else was read for it. Where that text can be read two ways,
READINGS.txt says which was taken. Standard library only.

A layout is a list of (kind, name, ...). Reading never goes past a message's end: what is missing or left over becomes a
line in `problems`, and what was read before it is kept.
"""
import struct
from collections import OrderedDict

HEADER = struct.Struct('<4sBBHIHH4s')  # Cookie, VersionMajor, VersionMinor, RequestIndex, MessageSize, PartCount, Part, ContentType
HEADER_BYTES = 20
GROUPS = ('224.0.0.180', '239.224.0.180')  # the older and the newer of the PINF text
PORT = 4809
INTS = {'u8': 'B', 'u16': 'H', 'u32': 'I', 'u64': 'Q'}

_LIB = ('u8', 'LibraryType')
_THUMB_ASK = [('cookie', 'ThumbnailFormat'), ('u16', 'ThumbnailWidth'), ('u16', 'ThumbnailHeight'), ('u8', 'ThumbnailFlags'), _LIB]
_THUMB = [('cookie', 'ThumbnailFormat'), ('u16', 'ThumbnailWidth'), ('u16', 'ThumbnailHeight'),
          ('buffer', 'ThumbnailBufferSize', 'u16', 'ThumbnailBuffer')]
_FRAME = [('u16', 'SourceIdentifier'), ('cookie', 'FrameFormat'), ('u16', 'FrameWidth'), ('u16', 'FrameHeight'),
          ('buffer', 'FrameBufferSize', 'u16', 'FrameBuffer')]
_DMX = [('u8', 'DMXRangeMin'), ('u8', 'DMXRangeMax')]
_SERIAL = ('u32', 'SerialNumber')
_LAYERS = ('list', 'LayerCount', 'u8', 'LayerInformation', [('ucs1', 'DMXSource')])
_STATE = [('u8', 'MediaNumber'), ('ucs2', 'MediaName'), ('u32', 'MediaPosition'), ('u32', 'MediaLength'), ('u8', 'MediaFPS'),
          ('u32', 'LayerStatusFlags')]
_MEDIA = [('ucs2', 'MediaName'), ('u64', 'MediaVersionTimestamp'), ('u16', 'MediaWidth'), ('u16', 'MediaHeight'),
          ('u32', 'MediaLength'), ('u8', 'MediaFPS')]
_EFFECT = [('ucs2', 'EffectName'), ('array', 'EffectParameterCount', 'u8', 'EffectParameterNames', 'ucs2')]
_GENERIC = [('ucs2', 'Name'), ('u64', 'VersionTimestamp')]


def _elements(count, info, number, rest):
    return ('list', 'ElementCount', count, info, [('u8', number), *([_SERIAL] if count == 'u16' else []), *_DMX, *rest])


def _numbers(count, name='ElementCount', items='ElementNumbers', kind='u8'):
    return ('array', name, count, items, kind)


# {layer: {cookie: {the version a layout begins at: layout}}}. A message of a version between two takes the older one.
PINF = {
    'PNam': [('ucs1', 'Name')],
    'PLoc': [('u16', 'ListeningTCPPort'), ('ucs1', 'Type'), ('ucs1', 'Name'), ('ucs1', 'State')],
}
MSEX = {
    'CInf': {(1, 0): [('array', 'SupportedMSEXVersionsCount', 'u8', 'SupportedMSEXVersions', 'version'), ('rest', 'FutureMessageData')]},
    'SInf': {
        (1, 0): [('ucs2', 'ProductName'), ('u8', 'ProductVersionMajor'), ('u8', 'ProductVersionMinor'), _LAYERS],
        (1, 2): [('uuid', 'UUID'), ('ucs2', 'ProductName'), ('u8', 'ProductVersionMajor'), ('u8', 'ProductVersionMinor'),
                 ('u8', 'ProductVersionBugfix'), ('array', 'SupportedMSEXVersionsCount', 'u8', 'SupportedMSEXVersions', 'version'),
                 ('u16', 'SupportedLibraryTypes'), ('array', 'ThumbnailFormatsCount', 'u8', 'ThumbnailFormats', 'cookie'),
                 ('array', 'StreamFormatsCount', 'u8', 'StreamFormats', 'cookie'), _LAYERS]},
    'Nack': {(1, 0): [('cookie', 'ReceivedContentType')]},
    'LSta': {
        (1, 0): [('list', 'LayerCount', 'u8', 'LayerStatus', [('u8', 'LayerNumber'), ('u8', 'PhysicalOutput'),
                                                               ('u8', 'MediaLibraryNumber'), *_STATE])],
        (1, 2): [('list', 'LayerCount', 'u8', 'LayerStatus', [('u8', 'LayerNumber'), ('u8', 'PhysicalOutput'),
                                                               ('u8', 'MediaLibraryType'), ('lib', 'MediaLibraryId'), *_STATE])]},
    'GELI': {
        (1, 0): [_LIB, _numbers('u8', 'LibraryCount', 'LibraryNumbers')],
        (1, 1): [_LIB, ('lib', 'LibraryParentId'), _numbers('u8', 'LibraryCount', 'LibraryNumbers')],
        (1, 2): [_LIB, ('lib', 'LibraryParentId'), _numbers('u16', 'LibraryCount', 'LibraryNumbers')]},
    'ELIn': {
        (1, 0): [_LIB, ('list', 'LibraryCount', 'u8', 'ElementLibraryInformation',
                        [('u8', 'Number'), *_DMX, ('ucs2', 'Name'), ('u8', 'ElementCount')])],
        (1, 1): [_LIB, ('list', 'LibraryCount', 'u8', 'ElementLibraryInformation',
                        [('lib', 'Id'), *_DMX, ('ucs2', 'Name'), ('u8', 'LibraryCount'), ('u8', 'ElementCount')])],
        (1, 2): [_LIB, ('list', 'LibraryCount', 'u16', 'ElementLibraryInformation',
                        [('lib', 'Id'), _SERIAL, *_DMX, ('ucs2', 'Name'), ('u16', 'LibraryCount'), ('u16', 'ElementCount')])]},
    'ELUp': {
        (1, 0): [_LIB, ('u8', 'LibraryNumber'), ('u8', 'UpdateFlags')],
        (1, 1): [_LIB, ('lib', 'LibraryId'), ('u8', 'UpdateFlags')],
        (1, 2): [_LIB, ('lib', 'LibraryId'), ('u8', 'UpdateFlags'), ('set256', 'AffectedElements'), ('set256', 'AffectedLibraries')]},
    'GEIn': {
        (1, 0): [_LIB, ('u8', 'LibraryNumber'), _numbers('u8')],
        (1, 1): [_LIB, ('lib', 'LibraryId'), _numbers('u8')],
        (1, 2): [_LIB, ('lib', 'LibraryId'), _numbers('u16')]},
    'MEIn': {
        (1, 0): [('u8', 'LibraryNumber'), _elements('u8', 'MediaInformation', 'Number', _MEDIA)],
        (1, 1): [('lib', 'LibraryId'), _elements('u8', 'MediaInformation', 'Number', _MEDIA)],
        (1, 2): [('lib', 'LibraryId'), _elements('u16', 'MediaInformation', 'Number', _MEDIA)]},
    'EEIn': {
        (1, 0): [('u8', 'LibraryNumber'), _elements('u8', 'EffectInformation', 'ElementNumber', _EFFECT)],
        (1, 1): [('lib', 'LibraryId'), _elements('u8', 'EffectInformation', 'ElementNumber', _EFFECT)],
        (1, 2): [('lib', 'LibraryId'), _elements('u16', 'EffectInformation', 'ElementNumber', _EFFECT)]},
    'GLEI': {
        (1, 1): [('lib', 'LibraryId'), _elements('u8', 'GenericInformation', 'ElementNumber', _GENERIC)],
        (1, 2): [_LIB, ('lib', 'LibraryId'), _elements('u16', 'GenericInformation', 'ElementNumber', _GENERIC)]},
    'GELT': {
        (1, 0): [*_THUMB_ASK, _numbers('u8', 'LibraryCount', 'LibraryNumbers')],
        (1, 1): [*_THUMB_ASK, _numbers('u8', 'LibraryCount', 'LibraryIds', 'lib')],
        (1, 2): [*_THUMB_ASK, _numbers('u16', 'LibraryCount', 'LibraryIds', 'lib')]},
    'ELTh': {
        (1, 0): [_LIB, ('u8', 'LibraryNumber'), *_THUMB],
        (1, 1): [_LIB, ('lib', 'LibraryId'), *_THUMB]},
    'GETh': {
        (1, 0): [*_THUMB_ASK, ('u8', 'LibraryNumber'), _numbers('u8')],
        (1, 1): [*_THUMB_ASK, ('lib', 'LibraryId'), _numbers('u8')],
        (1, 2): [*_THUMB_ASK, ('lib', 'LibraryId'), _numbers('u16')]},
    'EThn': {
        (1, 0): [_LIB, ('u8', 'LibraryNumber'), ('u8', 'ElementNumber'), *_THUMB],
        (1, 1): [_LIB, ('lib', 'LibraryId'), ('u8', 'ElementNumber'), *_THUMB]},
    'GVSr': {(1, 0): []},
    'VSrc': {(1, 0): [('list', 'SourceCount', 'u16', 'SourceInformation',
                       [('u16', 'SourceIdentifier'), ('ucs2', 'SourceName'), ('u8', 'PhysicalOutput'), ('u8', 'LayerNumber'),
                        ('u16', 'Flags'), ('u16', 'Width'), ('u16', 'Height')])]},
    'RqSt': {(1, 0): [('u16', 'SourceIdentifier'), ('cookie', 'FrameFormat'), ('u16', 'FrameWidth'), ('u16', 'FrameHeight'),
                      ('u8', 'FPS'), ('u8', 'Timeout')]},
    'StFr': {(1, 0): _FRAME, (1, 2): [('uuid', 'MediaServerUUID'), *_FRAME]},
}


def layout(cookie, version):
    """The layout an MSEX message of `version` has, or None for a message or a version the text has none for."""
    versions = MSEX.get(cookie) or {}
    begun = [v for v in versions if v <= tuple(version)]
    return versions[max(begun)] if begun else None


class Short(Exception):
    """A message ended inside a field."""


class Reader:
    def __init__(self, data):
        self.data, self.at, self.problems = data, 0, []

    def take(self, count, name):
        left = len(self.data) - self.at
        if count > left:
            raise Short(f'{name} needs {count} bytes at {self.at} and {left} are left')
        got = self.data[self.at:self.at + count]
        self.at += count
        return got

    def text(self, name, wide):
        step, start = 2 if wide else 1, self.at
        end = self.at
        while self.data[end:end + step] != b'\0' * step:
            end += step
            if end + step > len(self.data):
                raise Short(f'{name} has no null character from {start} to the end')
        raw = self.data[start:end]
        self.at = end + step
        text = raw.decode('utf-16-le' if wide else 'latin-1', 'replace')
        if wide and any(0xD800 <= unit <= 0xDFFF for unit in struct.unpack(f'<{len(raw) // 2}H', raw)):
            self.problems.append(f'{name} holds a surrogate: ucs2 has none')
        return text

    def one(self, kind, name):
        if kind in INTS:
            size = struct.calcsize('<' + INTS[kind])
            return struct.unpack('<' + INTS[kind], self.take(size, name))[0]
        if kind == 'cookie':
            return cookie_text(self.take(4, name))
        if kind == 'lib':
            level, *levels = self.take(4, name)
            if level > 3:
                self.problems.append(f'{name} says level {level}: 0 to 3 exist')
            return [level, *levels]
        if kind == 'version':
            low, high = self.take(2, name)
            return OrderedDict(value=f'0x{high:02x}{low:02x}', most_significant_is_major=f'{high}.{low}', first_byte_is_major=f'{low}.{high}')
        if kind in ('ucs1', 'ucs2'):
            return self.text(name, kind == 'ucs2')
        if kind == 'uuid':
            return self.take(36, name).decode('latin-1')
        if kind == 'set256':
            raw = self.take(32, name)
            return [index for index in range(256) if raw[index // 8] & (1 << (index % 8))]
        raise AssertionError(kind)

    def fields(self, plan, out, buffers):
        for kind, name, *more in plan:
            if kind == 'list':
                count_kind, count_name, (items, inner) = more[0], name, more[1:]
                count = out[count_name] = self.one(count_kind, count_name)
                rows = out[items] = []
                for _ in range(count):
                    row = OrderedDict()
                    rows.append(row)
                    self.fields(inner, row, buffers)
            elif kind == 'array':
                count_kind, items, item_kind = more
                count = out[name] = self.one(count_kind, name)
                rows = out[items] = []
                for _ in range(count):
                    rows.append(self.one(item_kind, items))
            elif kind == 'buffer':
                size = out[name] = self.one(more[0], name)
                left = len(self.data) - self.at
                if size > left:
                    buffers[more[1]] = self.take(left, more[1])
                    raise Short(f'{more[1]} is {size} bytes by {name} and {left} are left')
                buffers[more[1]] = self.take(size, more[1])
            elif kind == 'rest':
                out[name] = self.data[self.at:].hex()
                self.at = len(self.data)
            else:
                out[name] = self.one(kind, name)


def cookie_text(raw):
    """Four bytes as sent; any that is no printable character as its hex, so a wrong byte order shows."""
    return raw.decode('ascii') if all(32 <= b < 127 for b in raw) else 'hex:' + raw.hex()


def cookie_bytes(text):
    return bytes.fromhex(text[4:]) if text.startswith('hex:') else text.encode('ascii')


def read_header(data):
    cookie, major, minor, index, size, parts, part, content = HEADER.unpack(data[:HEADER_BYTES])
    return OrderedDict(Cookie=cookie_text(cookie), VersionMajor=major, VersionMinor=minor, RequestIndex_or_InResponseTo=index,
                       MessageSize=size, MessagePartCount=parts, MessagePart=part, ContentType=cookie_text(content))


def read_message(data):
    """A whole message: its headers, its fields by name, its buffers apart, and what is wrong with it."""
    problems, buffers = [], {}
    if len(data) < HEADER_BYTES:
        return OrderedDict(name='?', citp=None, layer=None, fields=OrderedDict(), problems=[f'{len(data)} bytes hold no CITP header'],
                           undecoded=data[:512].hex()), buffers
    head = read_header(data)
    if head['Cookie'] != 'CITP':
        problems.append(f"the header's Cookie is {head['Cookie']}, not CITP")
    if (head['VersionMajor'], head['VersionMinor']) != (1, 0):
        problems.append(f"the CITP version is {head['VersionMajor']}.{head['VersionMinor']}, not 1.0")
    if head['MessageSize'] != len(data):
        problems.append(f"MessageSize says {head['MessageSize']} and {len(data)} bytes came")
    if head['MessagePartCount'] == 0:
        problems.append('MessagePartCount is 0')
    elif head['MessagePart'] >= head['MessagePartCount']:
        problems.append(f"MessagePart {head['MessagePart']} of {head['MessagePartCount']}")
    layer, fields, name, plan = head['ContentType'], OrderedDict(), head['ContentType'], None
    second, reader = None, Reader(data[HEADER_BYTES:])
    try:
        if layer == 'PINF':
            second = OrderedDict(ContentType=reader.one('cookie', 'ContentType'))
            plan = PINF.get(second['ContentType'])
            name = f"PINF/{second['ContentType']}"
        elif layer == 'MSEX':
            second = OrderedDict(VersionMajor=reader.one('u8', 'VersionMajor'), VersionMinor=reader.one('u8', 'VersionMinor'))
            second['ContentType'] = reader.one('cookie', 'ContentType')
            plan = layout(second['ContentType'], (second['VersionMajor'], second['VersionMinor']))
            name = f"MSEX/{second['ContentType']}"
        if plan is not None:
            reader.fields(plan, fields, buffers)
    except Short as short:
        problems.append(str(short))
    out = OrderedDict(name=name, citp=head, layer=second, fields=fields, problems=problems + reader.problems)
    left = reader.data[reader.at:]
    if plan is None:
        out['undecoded'] = left[:512].hex()
        out['undecoded_bytes'] = len(left)
    elif left and not any('left' in p or 'no null' in p for p in problems):
        problems.append(f'{len(left)} bytes stand after the last field')
        out['problems'] = problems + reader.problems
        out['undecoded'] = left[:512].hex()
    return out, buffers


def _put(kind, value):
    if kind in INTS:
        return struct.pack('<' + INTS[kind], value)
    if kind == 'cookie':
        return cookie_bytes(value)
    if kind == 'lib':
        return bytes(value)
    if kind == 'version':
        return struct.pack('<H', value) if isinstance(value, int) else bytes(value)
    if kind == 'ucs1':
        return value.encode('latin-1', 'replace') + b'\0'
    if kind == 'ucs2':
        return value.encode('utf-16-le') + b'\0\0'
    if kind == 'uuid':
        raw = value.encode('ascii')
        assert len(raw) == 36
        return raw
    if kind == 'set256':
        raw = bytearray(32)
        for index in value:
            raw[index // 8] |= 1 << (index % 8)
        return bytes(raw)
    raise AssertionError(kind)


def put_fields(plan, values):
    out = b''
    for kind, name, *more in plan:
        if kind == 'list':
            rows = values[more[1]]
            out += _put(more[0], values.get(name, len(rows))) + b''.join(put_fields(more[2], row) for row in rows)
        elif kind == 'array':
            rows = values[more[1]]
            out += _put(more[0], values.get(name, len(rows))) + b''.join(_put(more[2], row) for row in rows)
        elif kind == 'buffer':
            raw = values[more[1]]
            out += _put(more[0], values.get(name, len(raw))) + raw
        elif kind == 'rest':
            out += values.get(name, b'')
        else:
            out += _put(kind, values[name])
    return out


def citp(content, body, index=0, size=None, parts=1, part=0, cookie=b'CITP', version=(1, 0)):
    size = HEADER_BYTES + len(body) if size is None else size
    return HEADER.pack(cookie, *version, index, size, parts, part, content) + body


def pinf(cookie, **values):
    return citp(b'PINF', cookie.encode() + put_fields(PINF[cookie], values))


def msex_body(cookie, version, **values):
    return bytes(version) + cookie.encode() + put_fields(layout(cookie, version), values)


def msex(cookie, version, index=0, **values):
    return citp(b'MSEX', msex_body(cookie, version, **values), index)
