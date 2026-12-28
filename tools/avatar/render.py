"""Render SD Unity-chan clips to sprite sheets. Runs inside Blender 5.3:

    tools/avatar/blender.sh tools/avatar/render.py CLIP...|all [--out DIR] [--pick N] [--set key=value]

Writes CLIP.png (sheet) and CLIP.json (its entry for pack.json, see docs/CONTRACT.md), and the
single frames in DIR/frames/CLIP/. --pick renders only N frames spread over the clip, for a look.
What she does is in clips.py, how she is posed in posing.py.
The look follows the values of the official Unity Toon Shader materials in the package.
"""
import argparse
import json
import math
import struct
import sys
import time
import zlib
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix, Vector

sys.path.insert(0, str(Path(__file__).resolve().parent))
import clips as clip_list  # noqa: E402
import posing  # noqa: E402
import props  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / "work/model/Assets/UnityChan/SD Unity-chan 3D Model Data"
MODEL = DATA / "Models/SD_unitychan_generic.fbx"
MOTION = DATA / "Animators/SD_unitychan_motion_Generic.fbx"
TEXTURES = DATA / "Textures/UnityChan"

HEIGHT = 320     # px, soles to the top of the hair (crown), ribbon ears not counted
MARGIN = 8       # px kept free around everything
LOOK = {
    "turn": 30.0,        # degrees off front; she looks to the right of the picture
    "tilt": 3.0,         # degrees the camera looks down
    "outline": 1.4,      # px at HEIGHT, times the material's width and the official width map
    "outline_dark": 1.0,  # multiplies the outline colour
    "mouth": 1.8,        # the mouth line's width, times the outline: at 160 px it would vanish
    "eyes": 1.2,         # contrast of eyes, lashes and brows
    "shine": 0.5,        # strength of the hair highlight, 1 = official
    "samples": 32,
    "light_x": -0.35, "light_y": 0.55, "light_z": 0.75,  # towards the light, camera space
}

# px the outline sits behind its surface, so it can't poke through thin parts. On the face it must
# not: there it also draws the mouth.
OUTLINE_BACK = {"_head": 3.0, "_Fhair": 1.0, "_Fhair2": 1.0, "_body": 1.5, "_face": 0.0, "headphones": 1.0, "prop": .6}

# Official material values: shade colours (sRGB), steps and feathers, outline colour and width.
# Changed by eye to match the official picture: the hair's shade is warm instead of (.8, .8, 1), the
# clothes' shade is less blue (it turned the yellow ribbons olive), the hair line is less red.
MATERIALS = {
    "def_mat": dict(shade1=(.82, .79, .88), step1=.8, feather1=.143, shade2=(.62, .57, .74),
                    step2=.171, feather2=.135, line=(.5, .5, .5), width=1.0),
    "nol_mat": dict(shade1=(.82, .79, .88), step1=.8, feather1=.143, shade2=(.62, .57, .74),
                    step2=.171, feather2=.135, line=(.678, .310, .145), width=1.15, two_sided=True),
    "hair_mat": dict(shade1=(1, .86, .72), step1=.65, feather1=.301, shade2=(.93, .70, .54),
                     step2=.285, feather2=.164, line=(.47, .24, .15), width=2.0,
                     shine=(.887, .591, .197), shine_power=.423),
    "skin_mat": dict(shade1=(1, .859, .780), step1=.8, feather1=.334, shade2=(.925, .651, .563),
                     step2=.129, feather2=.108, line=(.679, .309, .144), width=1.27),
    "mouth_mat": dict(shade1=(1, .859, .780), step1=.8, feather1=.334, shade2=(.925, .651, .563),
                      step2=.129, feather2=.108, line=None, width=0.0),
}
# The headphones and what she holds, our own props: plain colours, shaded and outlined like her clothes.
WHITE, ORANGE, TEAL, BROWN = (.985, .975, .96), (.98, .55, .12), (.10, .70, .90), (.33, .24, .23)
RED = (.86, .24, .22)
for name, color, line in (("white", WHITE, (.42, .33, .36)), ("orange", ORANGE, (.55, .25, .15)),
                          ("teal", TEAL, (.1, .28, .4)), ("brown", BROWN, (.5, .5, .5)),
                          ("red", RED, (.42, .1, .12))):
    MATERIALS[f"phones_{name}"] = dict(color=color, shade1=(.83, .84, .93), step1=.72, feather1=.12, shade2=(.66, .67, .82),
                                       step2=.25, feather2=.12, line=line, width=1.3)
MATERIALS["brow_mat"] = MATERIALS["mouth_mat"]  # split off, so a face can darken the brows ("brows")

def linear(color):
    return [c / 12.92 if c <= .04045 else ((c + .055) / 1.055) ** 2.4 for c in color] + [1.0]


# --- scene -----------------------------------------------------------------------------------

def load():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.wm.fbx_import(filepath=str(MODEL))
    rig = next(o for o in bpy.data.objects if o.type == "ARMATURE")
    meshes = [o for o in bpy.data.objects if o.type == "MESH"]
    before = set(bpy.data.objects)
    bpy.ops.wm.fbx_import(filepath=str(MOTION))
    extra = [o for o in bpy.data.objects if o not in before]
    source = next(o for o in extra if o.type == "ARMATURE")
    data = source.animation_data
    data.action.use_fake_user = True
    bag = next(b for layer in data.action.layers for strip in layer.strips for b in strip.channelbags
               if b.slot == data.action_slot)
    curves = {(c.data_path, c.array_index): c for c in bag.fcurves}
    # A bone's own end is where the file has the next, unused joint.
    bpy.context.view_layer.update()
    inverse = rig.matrix_world.inverted()
    tips = {o.parent_bone: inverse @ o.matrix_world.translation for o in bpy.data.objects
            if o.type == "EMPTY" and o.parent == rig and o.parent_type == "BONE"}
    for o in extra:
        bpy.data.objects.remove(o)
    add_shapes(next(o for o in meshes if o.name == "_face"))
    return posing.Body(rig, curves, tips), meshes


def add_shapes(face):
    """Stronger shapes made from the official ones, for faces that must read at 160 px. Off by default."""
    mesh = face.data
    keys = mesh.shape_keys.key_blocks
    matrix = np.array(face.matrix_world)[:3, :3] * 100  # to cm: x to her left, y back, z up
    points = lambda key: np.array([v.co for v in key.data]) @ matrix.T
    rest = points(keys[0])

    def mixed(**parts):
        return rest + sum(points(keys[f"{name}Shape"]) * share - rest * share for name, share in parts.items())

    def add(name, wanted):
        key = face.shape_key_add(name=name, from_mix=False)
        key.data.foreach_set("co", (wanted @ np.linalg.inv(matrix).T).ravel())

    def bigger(shape, factor, lift, centre=(0, -8, 66.4)):
        """The mouth of a mixed shape, enlarged; the skin around it gives way."""
        away = shape - np.array(centre)
        near = 1 / (1 + (away[:, 0] / 3) ** 2 + (away[:, 2] / 2) ** 2)  # slow enough never to fold the skin
        near *= np.clip((73 - rest[:, 2]) / 4, 0, 1) * np.clip((-4 - rest[:, 1]) / 2, 0, 1)
        out = shape.copy()
        out[:, 0] += away[:, 0] * (factor - 1) * near
        out[:, 2] += (away[:, 2] * (factor - 1) + lift) * near
        return out

    add("MTH_frownShape", bigger(mixed(MTH_ang=2, MTH_e=1), 2.0, .5))
    add("MTH_poutShape", bigger(mixed(MTH_ang=2, MTH_e=.45), 2.3, .5))
    add("MTH_gaspShape", bigger(mixed(MTH_drop=1, MTH_a=.5), 1.9, .3))
    add("MTH_napShape", bigger(mixed(MTH_sml=1.3), 2.6, .4))
    puffed = rest.copy()
    for sign in (1, -1):
        away = rest - np.array([sign * 9, -4, 67.5])
        near = np.exp(-(away ** 2).sum(1) / (2 * 4.2 ** 2))[:, None]
        puffed += near * np.array([sign * 1.6, -.5, -.1])
    add("CHK_puffShape", puffed)

    spots = sum(np.exp(-((rest[:, 0] - x) / 2.2) ** 2 - ((rest[:, 2] - 72.3) / 1.5) ** 2) for x in (-7, 7))
    mesh.attributes.new("cheeks", "FLOAT", "POINT").data.foreach_set("value", (spots * (rest[:, 1] < -2)).astype(np.float32))

    shut = mixed(EYE_blk=1)  # closed eyes with a thicker, rounder lash line
    lids = {v for p in mesh.polygons if mesh.materials[p.material_index].name.startswith("mouth_mat") for v in p.vertices}
    for sign in (1, -1):
        own = [v for v in lids if 73.2 < rest[v, 2] < 79.3 and rest[v, 0] * sign > 2.3 and np.abs(shut[v] - rest[v]).max() > .01]
        x, z = shut[own, 0], shut[own, 2]
        middle, half = (x.min() + x.max()) / 2, np.ptp(x) / 2
        curve = np.polyval(np.polyfit(x, z, 2), x)
        shut[own, 2] = curve + (z - curve) * 1.7 + .9 * ((x - middle) / half) ** 2 - .5
        shut[own, 1] -= .15
    add("EYE_napShape", shut)

    brows = [p for p in mesh.polygons if mesh.materials[p.material_index].name.startswith("mouth_mat")
             and rest[list(p.vertices), 2].min() > 79.5 and rest[list(p.vertices), 1].max() < -9.2]
    bold = rest.copy()
    for sign in (1, -1):
        own = sorted({v for p in brows for v in p.vertices if rest[v, 0] * sign > 0})
        part = rest[own][:, [0, 2]]
        curve = np.polyfit(part[:, 0], part[:, 1], 2)
        bold[own, 2] += (part[:, 1] - np.polyval(curve, part[:, 0])) * .8
        bold[own, 1] -= .1  # in front of the skin
    add("BLW_boldShape", bold)
    material = next(m for m in mesh.materials if m.name.startswith("mouth_mat")).copy()
    material.name = "brow_mat"
    mesh.materials.append(material)
    for poly in brows:
        poly.material_index = len(mesh.materials) - 1


def make_headphones():
    """Chunky headphones, modelled in cm around the middle between her ears: x to her left, y back, z up.

    The band is an arch behind her ribbon ears; each cup is turned on a lathe around the x axis."""
    points, faces, kinds = [], [], []

    def grid(rows, kind, inside):
        """A surface through equally long closed rings of points. inside: a point it faces away from, per ring."""
        start, n = len(points), len(rows[0])
        points.extend(p for row in rows for p in row)
        for i in range(len(rows) - 1):
            for k in range(n):
                a, b = start + i * n, start + (i + 1) * n
                face = [a + k, a + (k + 1) % n, b + (k + 1) % n, b + k]
                p, q, r, s = (points[v] for v in face)
                if (r - p).cross(s - q).dot((p + q + r + s) / 4 - inside[i]) < 0:
                    face.reverse()
                faces.append(face)
                kinds.append(kind)

    def arch(wide, high, low, thick, deep, kind, first, last, count=48):
        """A bar with a rounded section, bent along an ellipse; angles from the top, in degrees."""
        rows, middles = [], []
        for i in range(count + 1):
            t = i / count * 2 - 1
            a = math.radians(first + (last - first) * i / count)
            out = Vector((math.sin(a) / wide, 0, math.cos(a) / high)).normalized()
            centre = Vector((wide * math.sin(a), 0, low + high * math.cos(a)))
            end = (1 - max(abs(t) - .94, 0) ** 2 / .0036 * .999) ** .5  # rounded ends
            row = []
            for k in range(20):
                b = 2 * math.pi * k / 20
                c, d = math.cos(b), math.sin(b)
                row.append(centre + out * (math.copysign(abs(c) ** .7, c) * thick / 2 * end)
                           + Vector((0, math.copysign(abs(d) ** .7, d) * deep / 2 * end, 0)))
            rows.append(row)
            middles.append(centre)
        grid(rows, kind, middles)

    arch(22.2, 20.7, 9.5, 3.1, 5.4, "white", -112, 112)
    arch(20.6, 19.3, 9.5, 1.5, 4.0, "brown", -48, 48)  # padding under the band
    for sign in (1, -1):
        for kind, profile in (
                ("brown", ((13.5, 4), (13.8, 5.8), (14.8, 7.0), (16.2, 7.4), (17.4, 7.2), (18.2, 6.4))),
                ("white", ((17.6, 6.2), (17.7, 7.4), (18.4, 8.1), (19.6, 8.3), (21.0, 8.0), (22.3, 7.1), (23.0, 5.9), (23.2, 5.0))),
                ("orange", ((22.9, 6.0), (23.6, 5.7), (23.9, 5.1), (23.8, 4.4), (23.3, 4.1))),
                ("teal", ((23.3, 4.4), (23.7, 3.4), (24.0, 2.0), (24.1, .05)))):
            grid([[Vector((sign * x, sign * r * math.cos(math.pi * k / 18), r * math.sin(math.pi * k / 18)))
                   for k in range(36)] for x, r in profile], kind, [Vector((sign * (16 if kind == "brown" else 10), 0, 0))] * 9)

    mesh = bpy.data.meshes.new("headphones")
    mesh.from_pydata([p / 100 for p in points], [], faces)
    order = list(dict.fromkeys(kinds))
    for kind in order:
        mesh.materials.append(bpy.data.materials.new(f"phones_{kind}"))
    mesh.uv_layers.new(name="flat")
    for poly, kind in zip(mesh.polygons, kinds):
        poly.material_index, poly.use_smooth = order.index(kind), True
    obj = bpy.data.objects.new("headphones", mesh)
    bpy.context.scene.collection.objects.link(obj)
    return obj


class Phones:
    """Puts the headphones where a pose wants them, or away."""

    def __init__(self, body, *objects):
        self.body = body
        self.objects = [(o, np.array([v.co for v in o.data.vertices]) * 100) for o in objects]

    def show(self, pose):
        for obj, rest in self.objects:
            obj.hide_render = pose.phones is None
            if pose.phones is None:
                continue
            place, turn = self.body.solve(pose)
            spread = pose.phones[4] * np.array([posing.bow(z) for z in rest[:, 2]])
            points = rest.copy()
            points[:, 0] += np.sign(np.round(rest[:, 0], 2)) * spread
            obj.data.vertices.foreach_set("co", (points / 100).ravel())
            obj.data.update()
            middle = self.body.on_phones(place, turn, pose.phones, (0, 0, 0)) / 100
            around = turn["Character1_Head"] @ posing.euler(x=-pose.phones[3])
            obj.matrix_world = Matrix.LocRotScale(middle, around, None)


class Held:
    """The things she holds: each is shown when a pose asks for it, and where."""

    def __init__(self, body):
        self.body, self.things = body, {}

    def make(self, name):
        shape = props.PROPS[name]()
        mesh = bpy.data.meshes.new(name)
        mesh.from_pydata([p / 100 for p in shape.points], [], shape.faces)
        order = list(dict.fromkeys(shape.kinds))
        for kind in order:
            mesh.materials.append(bpy.data.materials.new(f"phones_{kind}"))
        mesh.uv_layers.new(name="flat")
        for poly, kind, smooth in zip(mesh.polygons, shape.kinds, shape.smooth):
            poly.material_index, poly.use_smooth = order.index(kind), smooth
        obj = bpy.data.objects.new(name, mesh)
        bpy.context.scene.collection.objects.link(obj)
        return obj

    def show(self, pose):
        for name, objects in self.things.items():
            wanted = pose.prop is not None and pose.prop[0] == name
            for obj in objects:
                obj.hide_render = not wanted
                if wanted:
                    _, bone, spot, around, size = pose.prop
                    place, turn = self.body.solve(pose)
                    where = self.body.point(place, turn, bone, spot) / 100
                    obj.matrix_world = Matrix.LocRotScale(where, turn[bone] @ around, Vector((size,) * 3))


def flat_image(name, color):
    image = bpy.data.images.new(name, 4, 4)
    image.generated_color = (*color, 1)
    return image


def toon_material(name, spec, image, light, halfway, shine, contrast=1.0):
    """texture x shade colour, both steps picked by half-lambert as in Unity Toon Shader."""
    mat = bpy.data.materials.new(f"toon_{name}")
    mat.use_backface_culling = not spec.get("two_sided", False)
    tree = mat.node_tree
    nodes, link = tree.nodes, tree.links.new
    nodes.clear()
    tex = nodes.new("ShaderNodeTexImage")
    tex.image = image
    geo = nodes.new("ShaderNodeNewGeometry")
    dot = nodes.new("ShaderNodeVectorMath")
    dot.operation = "DOT_PRODUCT"
    dot.inputs[1].default_value = light
    link(geo.outputs["Normal"], dot.inputs[0])
    half = nodes.new("ShaderNodeMath")
    half.operation = "MULTIPLY_ADD"
    half.inputs[1].default_value = half.inputs[2].default_value = 0.5
    link(dot.outputs["Value"], half.inputs[0])

    def mix(fac, a, b, blend="MIX"):
        node = nodes.new("ShaderNodeMix")
        node.data_type = "RGBA"
        node.blend_type = blend
        for index, value in ((0, fac), (6, a), (7, b)):
            if hasattr(value, "links"):
                link(value, node.inputs[index])
            else:
                node.inputs[index].default_value = value
        return node.outputs[2]

    def lit(step, feather):
        node = nodes.new("ShaderNodeMapRange")
        node.inputs["From Min"].default_value = step - feather
        node.inputs["From Max"].default_value = step
        link(half.outputs[0], node.inputs["Value"])
        return node.outputs["Result"]

    shade = mix(lit(spec["step2"], spec["feather2"]), linear(spec["shade2"]), linear(spec["shade1"]))
    bright = lit(spec["step1"], spec["feather1"])
    shade = mix(bright, shade, (1, 1, 1, 1))
    base = tex.outputs["Color"]
    if contrast != 1:
        gamma = nodes.new("ShaderNodeGamma")
        gamma.inputs["Gamma"].default_value = contrast
        link(base, gamma.inputs["Color"])
        base = gamma.outputs["Color"]
    if name == "skin_mat":  # "blush": deepens her own painted cheeks, where add_shapes marked them
        deep = nodes.new("ShaderNodeGamma")
        deep.inputs["Gamma"].default_value = 3.0
        link(base, deep.inputs["Color"])
        cheeks = nodes.new("ShaderNodeAttribute")
        cheeks.attribute_name = "cheeks"
        share = nodes.new("ShaderNodeMath")
        share.name, share.operation = "Blush", "MULTIPLY"
        share.inputs[1].default_value = 0.0
        link(cheeks.outputs["Fac"], share.inputs[0])
        base = mix(share.outputs[0], base, deep.outputs["Color"])
    color = mix(1.0, base, shade, "MULTIPLY")
    if "shine" in spec:  # soft added highlight, on the lit side only
        spot = nodes.new("ShaderNodeVectorMath")
        spot.operation = "DOT_PRODUCT"
        spot.inputs[1].default_value = halfway
        link(geo.outputs["Normal"], spot.inputs[0])
        value = nodes.new("ShaderNodeMath")
        value.operation = "MULTIPLY_ADD"
        value.inputs[1].default_value = value.inputs[2].default_value = 0.5
        link(spot.outputs["Value"], value.inputs[0])
        power = nodes.new("ShaderNodeMath")
        power.operation = "POWER"
        power.inputs[1].default_value = 2 ** (11 - 10 * spec["shine_power"])
        link(value.outputs[0], power.inputs[0])
        mask = nodes.new("ShaderNodeMath")
        mask.operation = "MULTIPLY"
        link(power.outputs[0], mask.inputs[0])
        link(bright, mask.inputs[1])
        color = mix(mask.outputs[0], color, [c * shine for c in linear(spec["shine"])[:3]] + [1], "ADD")
    emit = nodes.new("ShaderNodeEmission")
    link(color, emit.inputs["Color"])
    link(emit.outputs[0], nodes.new("ShaderNodeOutputMaterial").inputs["Surface"])
    return mat


def line_material(name, spec, image, dark):
    mat = bpy.data.materials.new(f"line_{name}")
    mat.use_backface_culling = True  # the hull's faces are flipped: only its far side shows
    nodes, link = mat.node_tree.nodes, mat.node_tree.links.new
    nodes.clear()
    tex = nodes.new("ShaderNodeTexImage")
    tex.image = image
    mul = nodes.new("ShaderNodeMix")
    mul.data_type, mul.blend_type = "RGBA", "MULTIPLY"
    mul.inputs[0].default_value = 1.0
    link(tex.outputs["Color"], mul.inputs[6])
    mul.inputs[7].default_value = [c * dark for c in linear(spec["line"])[:3]] + [1]
    emit = nodes.new("ShaderNodeEmission")
    link(mul.outputs[2], emit.inputs["Color"])
    link(emit.outputs[0], nodes.new("ShaderNodeOutputMaterial").inputs["Surface"])
    return mat


def add_outline(obj, width_map, unit, lines, back, mouth=None):
    """Inverted hull: a flipped copy pushed out along smoothed normals, in the rest pose."""
    source = obj.data
    names = [m.name.split(".")[0] for m in source.materials]
    if not any(MATERIALS[n]["width"] for n in names):
        return None
    hull = obj.copy()
    hull.data = mesh = source.copy()
    hull.name = f"{obj.name}_line"
    bpy.context.scene.collection.objects.link(hull)

    count = len(mesh.vertices)
    position = np.empty(count * 3)
    mesh.vertices.foreach_get("co", position)
    position = position.reshape(-1, 3)
    # Split vertices share a place: give them one normal, weighted by face area.
    _, place = np.unique(np.round(position / np.ptp(position, axis=0).max(), 5), axis=0, return_inverse=True)
    place = place.reshape(-1)
    normal = np.zeros((place.max() + 1, 3))
    width = np.zeros(count)
    hits = np.zeros(count)
    uv = mesh.uv_layers.active.data
    size = width_map.shape[0]
    drop = []
    for poly in mesh.polygons:
        spec = MATERIALS[names[poly.material_index]]
        if not spec["width"]:
            drop.append(poly.index)
            continue
        for loop in poly.loop_indices:
            vertex = mesh.loops[loop].vertex_index
            normal[place[vertex]] += np.array(poly.normal) * poly.area
            u, v = uv[loop].uv
            width[vertex] += spec["width"] * width_map[int(v % 1 * (size - 1)), int(u % 1 * (size - 1))]
            hits[vertex] += 1
    normal /= np.maximum(np.linalg.norm(normal, axis=1, keepdims=True), 1e-9)
    width /= np.maximum(hits, 1)
    same = np.zeros(len(normal))
    np.maximum.at(same, place, width)
    if mouth:  # (height below which it lies, factor)
        lips = {vertex for poly in mesh.polygons if names[poly.material_index] == "mouth_mat"
                for vertex in poly.vertices if (obj.matrix_world @ mesh.vertices[vertex].co).z < mouth[0]}
        same[list({place[vertex] for vertex in lips})] *= mouth[1]
    scale = obj.matrix_world.to_scale().x
    offset = normal[place] * (same[place] * unit / scale)[:, None]
    mesh.vertices.foreach_set("co", (position + offset).ravel())

    import bmesh
    bm = bmesh.new()
    bm.from_mesh(mesh)
    bm.faces.ensure_lookup_table()
    bmesh.ops.delete(bm, geom=[bm.faces[i] for i in drop], context="FACES")
    bmesh.ops.reverse_faces(bm, faces=bm.faces)
    bm.to_mesh(mesh)
    bm.free()
    for index, name in enumerate(names):
        mesh.materials[index] = lines[name] if MATERIALS[name]["width"] else None
    for axis, distance in zip("XYZ", back):  # after the pose, straight away from the camera
        push = hull.modifiers.new(f"back_{axis}", "DISPLACE")
        push.direction, push.space = axis, "GLOBAL"
        push.mid_level, push.strength = 0.0, distance / scale ** 2  # Blender multiplies by it twice
    return hull


# --- measuring -------------------------------------------------------------------------------

class View:
    """Fixed orthographic camera; screen coordinates in px, x right, y up, from the anchor."""

    def __init__(self, turn, tilt):
        a, t = math.radians(turn), math.radians(tilt)
        forward = Vector((math.sin(a) * math.cos(t), math.cos(a) * math.cos(t), -math.sin(t)))
        self.right = Vector((math.cos(a), -math.sin(a), 0))
        self.up = self.right.cross(forward)
        self.forward = forward
        self.px = 1.0
        self.origin = np.zeros(2)

    def project(self, points):
        axes = np.array([self.right, self.up]).T
        return (points @ axes) * self.px - self.origin


def world_vertices(obj):
    evaluated = obj.evaluated_get(bpy.context.evaluated_depsgraph_get())
    mesh = evaluated.to_mesh()
    points = np.empty(len(mesh.vertices) * 3)
    mesh.vertices.foreach_get("co", points)
    evaluated.to_mesh_clear()
    matrix = np.array(evaluated.matrix_world)
    return points.reshape(-1, 3) @ matrix[:3, :3].T + matrix[:3, 3]


def vertices_of(obj, wanted):
    """Mask of vertices whose strongest bone passes wanted(name)."""
    names = {g.index: g.name for g in obj.vertex_groups}
    return np.array([bool(v.groups) and wanted(names[max(v.groups, key=lambda g: g.weight).group])
                     for v in obj.data.vertices])


def set_face(meshes, face):
    for obj in meshes:
        if obj.data.shape_keys:
            for key in obj.data.shape_keys.key_blocks[1:]:
                key.slider_max = 2.0
                key.value = face.get(key.name, 0.0)
    brow = bpy.data.materials.get("toon_brow_mat")
    if brow:
        brow.node_tree.nodes["Gamma"].inputs["Gamma"].default_value = LOOK["eyes"] + face.get("brows", 0.0)
    skin = bpy.data.materials.get("toon_skin_mat")
    if skin:
        skin.node_tree.nodes["Blush"].inputs[1].default_value = face.get("blush", 0.0)


def stride(view, soles):
    """Sheet px she must travel in one loop for the standing foot to stay put."""
    moves = []
    for now, then in zip(soles, soles[1:] + soles[:1]):
        down = (now[:, 2] < 0.012) & (then[:, 2] < 0.012)  # sole points on the floor in both frames
        if down.any():
            moves.append(np.median(view.project(now[down])[:, 0] - view.project(then[down])[:, 0]))
    print("planted foot, px per frame:", np.round(moves, 1))
    return float(np.median(moves)) * len(soles)


# --- output ----------------------------------------------------------------------------------

def read_png(path):
    image = bpy.data.images.load(str(path))
    image.alpha_mode = "CHANNEL_PACKED"  # the bytes as they are in the file
    width, height = image.size
    data = np.empty(width * height * 4, np.float32)
    image.pixels.foreach_get(data)
    bpy.data.images.remove(image)
    return np.round(data.reshape(height, width, 4)[::-1] * 255).astype(np.uint8)


def write_png(path, pixels):
    height, width = pixels.shape[:2]

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    raw = np.concatenate([np.zeros((height, 1), np.uint8), pixels.reshape(height, -1)], axis=1)
    path.write_bytes(b"\x89PNG\r\n\x1a\n"
                     + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
                     + chunk(b"sRGB", b"\0") + chunk(b"IDAT", zlib.compress(raw.tobytes(), 9))
                     + chunk(b"IEND", b""))


def main():
    parser = argparse.ArgumentParser(prog="render.py")
    parser.add_argument("clips", nargs="+")
    parser.add_argument("--out", type=Path, default=ROOT / "work/render")
    parser.add_argument("--pick", type=int, metavar="N")
    parser.add_argument("--set", action="append", default=[], metavar="KEY=VALUE", help=f"of {sorted(LOOK)}")
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    look = dict(LOOK)
    for item in args.set:
        key, value = item.split("=")
        look[key] = type(LOOK[key])(value)

    body, meshes = load()
    clips = clip_list.make(body)
    names = list(clips) if args.clips == ["all"] else args.clips

    phones = None
    held = Held(body)

    def show(pose):
        body.apply(pose)
        held.show(pose)
        if phones:
            phones.show(pose)
        set_face(meshes, pose.face)
        bpy.context.view_layer.update()

    scene = bpy.context.scene
    view = View(look["turn"], look["tilt"])

    # Scale and anchor from the standing pose.
    show(posing.IDLE["pose"])
    by_name = {o.name: o for o in meshes}
    head = by_name["_head"]
    crown = vertices_of(head, lambda b: not b.startswith(("J_L_HeadRibbon", "J_R_HeadRibbon")))
    skull = vertices_of(head, lambda b: b == "Character1_Head" or "HairFront" in b)
    feet = vertices_of(by_name["_body"], lambda b: b.endswith("Foot"))
    sole = view.project(world_vertices(by_name["_body"])[feet])
    top = view.project(world_vertices(head)[crown])[:, 1].max()
    view.px = HEIGHT / (top - sole[:, 1].min())
    sole = sole * view.px
    foot = view.project(np.array([clip_list.FEET / 100]))[0]
    view.origin = floor = np.array([foot[0], sole[:, 1].min()])
    print(f"scale: {view.px:.1f} px per unit")

    toward = (view.right * look["light_x"] + view.up * look["light_y"] - view.forward * look["light_z"]).normalized()
    image = bpy.data.images.load(str(TEXTURES / "utc_all2.tga"))
    mask = bpy.data.images.load(str(TEXTURES / "utc_all2_outline_width_map.png"))
    mask.colorspace_settings.name = "Non-Color"
    size = mask.size[0]
    width_map = np.empty(size * size * 4, np.float32)
    mask.pixels.foreach_get(width_map)
    width_map = width_map.reshape(size, size, 4)[..., 0]
    images = {n: flat_image(n, s["color"]) if "color" in s else image for n, s in MATERIALS.items()}
    toons = {n: toon_material(n, s, images[n], toward, (toward - view.forward).normalized(), look["shine"],
                              look["eyes"] if n in ("mouth_mat", "brow_mat") else 1.0) for n, s in MATERIALS.items()}
    lines = {n: line_material(n, s, images[n], look["outline_dark"]) for n, s in MATERIALS.items() if s["line"]}
    eyes_end = world_vertices(by_name["_eye"])[:, 2].min()
    for obj in meshes:
        add_outline(obj, width_map, look["outline"] / view.px, lines,
                    view.forward * (OUTLINE_BACK.get(obj.name, 0.0) / view.px),
                    (eyes_end, look["mouth"]) if obj.name == "_face" else None)
        for index, material in enumerate(obj.data.materials):
            obj.data.materials[index] = toons[material.name.split(".")[0]]
    prop = make_headphones()
    hull = add_outline(prop, np.ones((2, 2)), look["outline"] / view.px, lines,
                       view.forward * (OUTLINE_BACK["headphones"] / view.px))
    for index, material in enumerate(prop.data.materials):
        prop.data.materials[index] = toons[material.name.split(".")[0]]
    phones = Phones(body, prop, hull)
    for name in props.PROPS:
        thing = held.make(name)
        line = add_outline(thing, np.ones((2, 2)), look["outline"] / view.px, lines, view.forward * (OUTLINE_BACK["prop"] / view.px))
        for index, material in enumerate(thing.data.materials):
            thing.data.materials[index] = toons[material.name.split(".")[0]]
        held.things[name] = (thing, line)

    camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    camera.data.type = "ORTHO"
    camera.data.clip_end = 100
    scene.collection.objects.link(camera)
    scene.camera = camera
    render = scene.render
    render.engine = "BLENDER_EEVEE"
    render.film_transparent = True
    render.filter_size = 1.0
    render.use_persistent_data = True
    render.image_settings.file_format = "PNG"
    render.image_settings.color_mode = "RGBA"
    render.image_settings.compression = 15
    scene.eevee.taa_render_samples = look["samples"]
    scene.view_settings.view_transform = "Standard"
    scene.view_settings.look = "None"

    for name in names:
        clip = clips[name]
        poses = posing.simulate(body, clip)
        view.origin = floor
        if clip.grip:
            view.origin = np.zeros(2)
            view.origin = view.project(np.array([clip.grip() / 100]))[0]
        count = args.pick or clip.frames
        if args.pick:
            poses = [poses[int(i * clip.frames / count)] for i in range(count)]
        low, high = np.full(2, np.inf), np.full(2, -np.inf)
        depth, soles = {}, []
        for pose in poses:
            show(pose)
            for obj in meshes + ([prop] if pose.phones else []) + ([held.things[pose.prop[0]][0]] if pose.prop else []):
                points = world_vertices(obj)
                depth.setdefault(obj.name, []).append(points[:, 2].min() * 100)
                if obj.name == "_body":
                    soles.append(points[feet])
                points = view.project(points)
                low, high = np.minimum(low, points.min(0)), np.maximum(high, points.max(0))
        print(f"{name}: lowest point, cm:", {k: [round(v, 1) for v in d] for k, d in depth.items()
                                              if k in ("_body", "_head")})
        # Whole px from the anchor to each side, so the anchor falls on a px corner.
        pad = MARGIN + 3 * look["outline"]
        left, down = (int(8 * math.ceil((pad - v) / 8)) for v in low)
        right, up = (int(8 * math.ceil((pad + v) / 8)) for v in high)
        cell = (left + right, down + up)
        render.resolution_x, render.resolution_y = cell
        camera.data.ortho_scale = max(cell) / view.px
        centre = (view.origin + np.array([(right - left) / 2, (up - down) / 2])) / view.px
        camera.matrix_world = Matrix.Translation(
            view.right * centre[0] + view.up * centre[1] - view.forward * 10
        ) @ Matrix((view.right, view.up, -view.forward)).transposed().to_4x4()

        show(poses[0])
        box = view.project(np.concatenate([world_vertices(head)[skull], world_vertices(by_name["_face"])]))
        x0, y0 = left + box[:, 0].min(), up - box[:, 1].max()
        x1, y1 = left + box[:, 0].max() + clip.petting, up - box[:, 1].min()

        folder = args.out / "frames" / name
        folder.mkdir(parents=True, exist_ok=True)
        pictures, started = [], time.time()
        for index in range(count):
            show(poses[index])
            render.filepath = str(folder / f"{index:03}.png")
            bpy.ops.render.render(write_still=True)
            picture = read_png(folder / f"{index:03}.png")
            alpha = picture[..., 3]
            if alpha[0].any() or alpha[-1].any() or alpha[:, 0].any() or alpha[:, -1].any():
                sys.exit(f"{name} {index}: a pixel touches the cell edge")
            pictures.append(picture)
        print(f"{name}: {(time.time() - started) / count:.2f} s per frame, cell {cell}")

        columns = math.ceil(math.sqrt(count * cell[1] / cell[0]))
        rows = math.ceil(count / columns)
        sheet = np.zeros((rows * cell[1], columns * cell[0], 4), np.uint8)
        for index, picture in enumerate(pictures):
            y, x = index // columns * cell[1], index % columns * cell[0]
            sheet[y:y + cell[1], x:x + cell[0]] = picture
        write_png(args.out / f"{name}.png", sheet)
        entry = dict(sheet=f"{name}.png", cell=list(cell), columns=columns, frames=count, fps=clip.fps,
                     loop=clip.loop, anchor=[left, up],
                     head=[int(round(v)) for v in (x0, y0, x1 - x0, y1 - y0)])
        if clip.hold and not args.pick:
            entry["hold"] = list(clip.hold)
        if clip.stride and not args.pick:
            entry["stride"] = round(stride(view, soles), 1)
        (args.out / f"{name}.json").write_text(json.dumps(entry) + "\n")
        print(json.dumps(entry))


main()
