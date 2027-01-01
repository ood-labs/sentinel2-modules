"""make_relief.py <out.glb>: a model of our own that shows a normal map read the wrong way. Three panes face the front (+Z), all with
one picture of a slope that leans up it: the left one has it plainly, the middle one mirrored left to right, the right one upside down,
so that one leans to the floor. The file has no tangents: whoever draws it makes them."""
import json, struct, sys, zlib
SIDE = 4
def png():
    def chunk(name, data): return struct.pack('>I', len(data)) + name + data + struct.pack('>I', zlib.crc32(name + data))
    rows = b''.join(b'\0' + bytes((128, 204, 230)) * SIDE for y in range(SIDE))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', SIDE, SIDE, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(rows, 9)) + chunk(b'IEND', b'')
blob, views, accs = bytearray(), [], []
def view(raw):
    while len(blob) % 4: blob.append(0)
    views.append({'buffer': 0, 'byteOffset': len(blob), 'byteLength': len(raw)}); blob.extend(raw); return len(views) - 1
def acc(data, fmt, shape, count, extra={}):
    accs.append({'bufferView': view(struct.pack('<%d%s' % (len(data), fmt), *data)), 'componentType': {'f': 5126, 'H': 5123}[fmt], 'count': count, 'type': shape, **extra})
    return len(accs) - 1
def pane(left, low, right, high, picture):
    z, material = 0, 0
    points = [[left, low, z], [right, low, z], [right, high, z], [left, high, z]]
    return {'attributes': {'POSITION': acc(sum(points, []), 'f', 'VEC3', 4, {'min': [left, low, z], 'max': [right, high, z]}),
                           'NORMAL': acc([0, 0, 1] * 4, 'f', 'VEC3', 4), 'TEXCOORD_0': acc(picture, 'f', 'VEC2', 4)},
            'indices': acc([0, 1, 2, 0, 2, 3], 'H', 'SCALAR', 6), 'material': material}
panes = [pane(-.5, -.15, -.2, .15, [0, 1, 1, 1, 1, 0, 0, 0]), pane(-.15, -.15, .15, .15, [1, 1, 0, 1, 0, 0, 1, 0]),
         pane(.2, -.15, .5, .15, [0, 0, 1, 0, 1, 1, 0, 1])]
matte = {'metallicFactor': 0, 'roughnessFactor': 1}
doc = {'asset': {'version': '2.0', 'generator': 'make_relief.py'}, 'scene': 0, 'scenes': [{'nodes': [0]}], 'nodes': [{'name': 'Relief', 'mesh': 0}],
       'meshes': [{'primitives': panes}],
       'materials': [{'name': 'Relief', 'normalTexture': {'index': 0}, 'pbrMetallicRoughness': matte}],
       'textures': [{'source': 0}], 'images': [{'name': 'Slope', 'mimeType': 'image/png', 'bufferView': view(png())}],
       'accessors': accs, 'bufferViews': views, 'buffers': [{'byteLength': len(blob)}]}
j = json.dumps(doc, separators=(',', ':')).encode(); j += b' ' * (-len(j) % 4); blob += b'\0' * (-len(blob) % 4)
out = struct.pack('<4sII', b'glTF', 2, 28 + len(j) + len(blob)) + struct.pack('<II', len(j), 0x4E4F534A) + j + struct.pack('<II', len(blob), 0x004E4942) + blob
open(sys.argv[1], 'wb').write(out); print(len(out))
