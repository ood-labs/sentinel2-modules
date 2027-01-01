"""make_poster.py <out.glb>: a model of our own that shows a picture upside down, mirrored, or in the wrong colours. A square
whose picture is red at its top left, green at its top right, blue at its bottom left and yellow at its bottom right as the front
(+Z) sees it, a clear pane of plain grey glass before its lower half, and in its upper half a small black pane that glows with the same
picture, so its colours on the screen are the file's own whatever the light."""
import json, struct, sys, zlib
SIDE = 64
def png():
    def chunk(name, data): return struct.pack('>I', len(data)) + name + data + struct.pack('>I', zlib.crc32(name + data))
    corner = {(0, 0): (220, 20, 20), (1, 0): (20, 200, 30), (0, 1): (20, 40, 220), (1, 1): (230, 200, 20)}
    rows = b''.join(b'\0' + b''.join(bytes(corner[x * 2 // SIDE, y * 2 // SIDE]) for x in range(SIDE)) for y in range(SIDE))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', SIDE, SIDE, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(rows, 9)) + chunk(b'IEND', b'')
blob, views, accs = bytearray(), [], []
def view(raw):
    while len(blob) % 4: blob.append(0)
    views.append({'buffer': 0, 'byteOffset': len(blob), 'byteLength': len(raw)}); blob.extend(raw); return len(views) - 1
def acc(data, fmt, shape, count, extra={}):
    accs.append({'bufferView': view(struct.pack('<%d%s' % (len(data), fmt), *data)), 'componentType': {'f': 5126, 'H': 5123}[fmt], 'count': count, 'type': shape, **extra})
    return len(accs) - 1
def pane(left, low, right, high, z, material):
    points = [[left, low, z], [right, low, z], [right, high, z], [left, high, z]]
    return {'attributes': {'POSITION': acc(sum(points, []), 'f', 'VEC3', 4, {'min': [left, low, z], 'max': [right, high, z]}),
                           'NORMAL': acc([0, 0, 1] * 4, 'f', 'VEC3', 4), 'TEXCOORD_0': acc([0, 1, 1, 1, 1, 0, 0, 0], 'f', 'VEC2', 4)},
            'indices': acc([0, 1, 2, 0, 2, 3], 'H', 'SCALAR', 6), 'material': material}
glass = pane(-.5, -.5, .5, -.1, .2, 1)
poster = pane(-.5, -.5, .5, .5, 0, 0)
glowing = pane(-.1, .2, .1, .4, .01, 2)
matte = {'metallicFactor': 0, 'roughnessFactor': 1}
doc = {'asset': {'version': '2.0', 'generator': 'make_poster.py'}, 'scene': 0, 'scenes': [{'nodes': [0]}], 'nodes': [{'name': 'Poster', 'mesh': 0}],
       'meshes': [{'primitives': [glass, poster, glowing]}],
       'materials': [{'name': 'Poster', 'pbrMetallicRoughness': {'baseColorTexture': {'index': 0}, **matte}},
                     {'name': 'Glass', 'alphaMode': 'BLEND', 'pbrMetallicRoughness': {'baseColorFactor': [.5, .5, .5, .4], **matte}},
                     {'name': 'Glowing', 'emissiveTexture': {'index': 0}, 'emissiveFactor': [1, 1, 1], 'pbrMetallicRoughness': {'baseColorFactor': [0, 0, 0, 1], **matte}}],
       'textures': [{'source': 0}], 'images': [{'name': 'Corners', 'mimeType': 'image/png', 'bufferView': view(png())}],
       'accessors': accs, 'bufferViews': views, 'buffers': [{'byteLength': len(blob)}]}
j = json.dumps(doc, separators=(',', ':')).encode(); j += b' ' * (-len(j) % 4); blob += b'\0' * (-len(blob) % 4)
out = struct.pack('<4sII', b'glTF', 2, 28 + len(j) + len(blob)) + struct.pack('<II', len(j), 0x4E4F534A) + j + struct.pack('<II', len(blob), 0x004E4942) + blob
open(sys.argv[1], 'wb').write(out); print(len(out))
