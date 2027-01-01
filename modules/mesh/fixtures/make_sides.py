"""make_sides.py <out.glb>: a model of our own that shows a wrong turn, order or mirror. Six coloured sides (+X red, -X dark
red, +Y green, -Y dark green, +Z blue, -Z dark blue), a yellow arrow along +X on the front (+Z) side pointing right as glTF
sees it, a metal ball, and a rough one."""
import json, math, struct, sys
P, N, I, prims, blob, views, accs = [], [], [], [], bytearray(), [], []
def acc(data, fmt, shape, count, extra={}):
    while len(blob) % 4: blob.append(0)
    raw = struct.pack('<%d%s' % (len(data), fmt), *data); views.append({'buffer': 0, 'byteOffset': len(blob), 'byteLength': len(raw)}); blob.extend(raw)
    accs.append({'bufferView': len(views) - 1, 'componentType': {'f': 5126, 'H': 5123, 'I': 5125}[fmt], 'count': count, 'type': shape, **extra}); return len(accs) - 1
def part(points, normals, index, material):
    f = [c for p in points for c in p]
    a = {'POSITION': acc(f, 'f', 'VEC3', len(points), {'min': [min(p[i] for p in points) for i in range(3)], 'max': [max(p[i] for p in points) for i in range(3)]}),
         'NORMAL': acc([c for n in normals for c in n], 'f', 'VEC3', len(normals))}
    return {'attributes': a, 'indices': acc(index, 'H' if len(points) < 65536 else 'I', 'SCALAR', len(index)), 'material': material}
def side(axis, sign):
    n = [0, 0, 0]; n[axis] = sign; u = [0, 0, 0]; u[(axis + 1) % 3] = 1
    v = [n[1]*u[2]-n[2]*u[1], n[2]*u[0]-n[0]*u[2], n[0]*u[1]-n[1]*u[0]]
    pts = [[(n[i] + a*u[i] + b*v[i]) * 0.5 for i in range(3)] for a, b in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    return part(pts, [n] * 4, [0, 1, 2, 0, 2, 3], axis * 2 + (sign < 0))
def ball(material, a=48, b=24):
    pts = [[math.sin(math.pi*j/b)*math.cos(2*math.pi*i/a)*.35, math.cos(math.pi*j/b)*.35, math.sin(math.pi*j/b)*math.sin(2*math.pi*i/a)*.35] for j in range(b+1) for i in range(a+1)]
    idx = []
    for j in range(b):
        for i in range(a):
            p = j*(a+1)+i; idx += [p, p+1, p+a+1, p+1, p+a+2, p+a+1]
    return part(pts, [[c/.35 for c in p] for p in pts], idx, material)
z = .51
arrow = part([[-.3,-.06,z],[.05,-.06,z],[.05,.06,z],[-.3,.06,z],[.05,-.18,z],[.35,0,z],[.05,.18,z]], [[0,0,1]]*7, [0,1,2,0,2,3,4,5,6], 6)
mats = [('+X',(.8,.05,.05)),('-X',(.25,.02,.02)),('+Y',(.05,.7,.1)),('-Y',(.02,.2,.03)),('+Z',(.06,.15,.8)),('-Z',(.02,.04,.25)),('Arrow',(.95,.75,.05))]
materials = [{'name': n, 'pbrMetallicRoughness': {'baseColorFactor': [*c, 1], 'metallicFactor': 0, 'roughnessFactor': .55}} for n, c in mats]
materials += [{'name': 'Gold', 'pbrMetallicRoughness': {'baseColorFactor': [1, .77, .34, 1], 'metallicFactor': 1, 'roughnessFactor': .25}},
              {'name': 'Clay', 'pbrMetallicRoughness': {'baseColorFactor': [.8, .45, .3, 1], 'metallicFactor': 0, 'roughnessFactor': .9}}]
doc = {'asset': {'version': '2.0', 'generator': 'make_glb.py'}, 'scene': 0, 'scenes': [{'nodes': [0]}],
       'nodes': [{'name': 'Model', 'children': [1, 2, 3]}, {'name': 'Box', 'mesh': 0}, {'name': 'Gold ball', 'mesh': 1, 'translation': [1.0, -.15, 0]},
                 {'name': 'Clay ball, mirrored', 'mesh': 2, 'translation': [-1.0, -.15, 0], 'scale': [-1, 1, 1]}],
       'meshes': [{'primitives': [side(a, s) for a in range(3) for s in (1, -1)] + [arrow]}, {'primitives': [ball(7)]}, {'primitives': [ball(8)]}],
       'materials': materials, 'accessors': accs, 'bufferViews': views, 'buffers': [{'byteLength': len(blob)}]}
j = json.dumps(doc, separators=(',', ':')).encode(); j += b' ' * (-len(j) % 4); blob += b'\0' * (-len(blob) % 4)
out = struct.pack('<4sII', b'glTF', 2, 28 + len(j) + len(blob)) + struct.pack('<II', len(j), 0x4E4F534A) + j + struct.pack('<II', len(blob), 0x004E4942) + blob
open(sys.argv[1], 'wb').write(out); print(len(out))
