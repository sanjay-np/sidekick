"""Posing for SD Unity-chan: poses as plain data, inverse kinematics, and springy hair.

Units are centimetres, axes are the world's: x to her left, y to her back, z up, floor at z = 0.
A bone's rotation is relative to its parent, about axes that line up with the world's when she
stands in the rest pose, so the odd bone axes of the file never matter.
"""
import math
from dataclasses import dataclass, field

from mathutils import Quaternion, Vector

NONE = Quaternion()


def euler(x=0.0, y=0.0, z=0.0):
    """Degrees. x > 0 leans forward, y > 0 leans to her left, z > 0 turns to her left."""
    turn = lambda axis, angle: Quaternion(axis, math.radians(angle))
    return turn((0, 0, 1), z) @ turn((0, 1, 0), y) @ turn((1, 0, 0), x)


def smooth(t):
    t = min(max(t, 0.0), 1.0)
    return t * t * (3 - 2 * t)


EARS = Vector((0, 5.4, 33.1))  # the middle between her ears in the rest pose, from the pelvis


def bow(z):
    """How much of their spread the headphones have at a height above the cups: the band bends."""
    return min(max((30 - z) / 27, 0.0), 1.1) ** 1.4


def side(name):
    return "Left" if name == "L" else "Right"


@dataclass
class Pose:
    root: Vector
    turn: Quaternion
    bones: dict
    # Ankles that stay put while keys are blended: side -> (place, knee direction, foot rotation)
    feet: dict = field(default_factory=dict)
    face: dict = field(default_factory=dict)
    wind: tuple = (0.0, 0.0, 1.0, 0.0)  # share, direction: which way loose hair wants to hang
    sleeves: tuple = (0.0, 0.0)  # cm the left and right cuff have slid down the forearm
    pinch: float = 1.0  # width of the ribbon ears where they are held
    phones: tuple = None  # headphones, from where they sit on her head: x, y, z, degrees back, cm spread
    prop: tuple = None  # what she holds (props.py), bone, rest-pose point from the pelvis, rotation, size
    hang: float = 0.35  # share of the hair's rest direction that ignores how the head is tilted

    def copy(self):
        return Pose(self.root.copy(), self.turn.copy(), dict(self.bones), dict(self.feet),
                    dict(self.face), self.wind, self.sleeves, self.pinch, self.phones, self.prop, self.hang)


class Body:
    """The skeleton, and the included motion as a source of poses."""

    def __init__(self, rig, curves, tips):
        self.rig = rig
        self.order = [b.name for b in rig.data.bones]
        self.parent = {b.name: b.parent.name if b.parent else None for b in rig.data.bones}
        self.order.sort(key=self.depth)
        self.head = {b.name: b.head_local.copy() for b in rig.data.bones}
        self.axes = {b.name: b.matrix_local.to_quaternion() for b in rig.data.bones}
        self.tips = tips
        self.curves = curves
        for s in "LR":
            rig.data.bones[f"J_{s}_HeadRibbon_02"].inherit_scale = "NONE"

    def depth(self, name):
        parent = self.parent[name]
        return 0 if parent is None else 1 + self.depth(parent)

    # --- included motion ---

    def motion(self, frame):
        """Pose at a frame of the motion file, counted as in its .meta."""
        now = frame + 1  # Blender puts the file's frame 0 on 1
        root = Vector([self.curves["location", i].evaluate(now) for i in range(3)])
        bones = {}
        for name in self.order:
            path = f'pose.bones["{name}"].rotation_quaternion'
            local = Quaternion([self.curves[path, i].evaluate(now) for i in range(4)]).normalized()
            bones[name] = self.axes[name] @ local @ self.axes[name].inverted()
        pose = Pose(root, NONE.copy(), bones)
        self.plant(pose)
        return pose

    def plant(self, pose, sides="LR"):
        """Remember where the feet are, so blending keeps them there."""
        place, turn = self.solve(pose)
        for s in sides:
            hip, knee, ankle = (place[f"Character1_{side(s)}{n}"] for n in ("UpLeg", "Leg", "Foot"))
            pose.feet[s] = (ankle, knee - (hip + ankle) / 2, turn[f"Character1_{side(s)}Foot"])

    # --- forward ---

    def solve(self, pose, names=None):
        """World place and rotation of every bone."""
        place, turn = {}, {}
        for name in names or self.order:
            parent = self.parent[name]
            if parent is None:
                place[name] = pose.root + pose.turn @ self.head[name]
                turn[name] = pose.turn @ pose.bones[name]
            else:
                place[name] = place[parent] + turn[parent] @ (self.head[name] - self.head[parent])
                turn[name] = turn[parent] @ pose.bones[name]
        return place, turn

    def point(self, place, turn, bone, rest):
        """World place of a rest-pose point (from the pelvis) carried by a bone."""
        return place[bone] + turn[bone] @ (Vector(rest) - self.head[bone])

    def on_phones(self, place, turn, phones, spot):
        """World place of a spot on the headphones; spot is from the middle between the cups."""
        x, y, z, back, spread = phones
        spot = Vector(spot)
        spot.x += math.copysign(spread * bow(spot.z), spot.x) if spot.x else 0
        return self.point(place, turn, "Character1_Head", EARS + Vector((x, y, z)) + euler(x=-back) @ spot)

    # --- limbs ---

    def limb(self, parent_turn, start, target, pole, upper, lower, end, hinge, limit):
        """Two-bone IK with a hinge: rotations of both bones, relative to their parents."""
        a = self.head[lower] - self.head[upper]
        b = self.head[end] - self.head[lower]
        reach = target - start
        low, high = 0.0, math.radians(limit)
        for _ in range(24):
            middle = (low + high) / 2
            if (a + Quaternion(hinge, middle) @ b).length > reach.length:
                low = middle
            else:
                high = middle
        bend = Quaternion(hinge, low)
        whole = a + bend @ b
        turn = whole.rotation_difference(reach)
        axis = reach.normalized()
        flat = lambda v: v - axis * v.dot(axis)
        have, want = flat(turn @ a), flat(pole)
        if have.length > 1e-4 and want.length > 1e-4:
            angle = math.atan2(axis.dot(have.cross(want)), have.dot(want))
            turn = Quaternion(axis, angle) @ turn
        return parent_turn.inverted() @ turn, bend

    def reach(self, pose, s, target, pole, hand=None):
        """Put a wrist somewhere (world), elbow towards `pole`. hand: rotation from the forearm."""
        place, turn = self.solve(pose)
        S = f"Character1_{side(s)}"
        hinge = Vector((-.65, .02, -.76) if s == "L" else (-.65, -.03, .76)).normalized()
        arm, fore = self.limb(turn[S + "Shoulder"], place[S + "Arm"], Vector(target), Vector(pole),
                              S + "Arm", S + "ForeArm", S + "Hand", hinge, 135)
        pose.bones[S + "Arm"], pose.bones[S + "ForeArm"] = arm, fore
        if hand is not None:
            pose.bones[S + "Hand"] = hand

    def step(self, pose, s, target, pole, foot):
        """Put an ankle somewhere (world), knee towards `pole`, foot at a world rotation."""
        place, turn = self.solve(pose)
        S = f"Character1_{side(s)}"
        up, low = self.limb(turn["Character1_Hips"], place[S + "UpLeg"], Vector(target), Vector(pole),
                            S + "UpLeg", S + "Leg", S + "Foot", Vector((1, 0, 0)), 150)
        pose.bones[S + "UpLeg"], pose.bones[S + "Leg"] = up, low
        pose.bones[S + "Foot"] = (turn["Character1_Hips"] @ up @ low).inverted() @ foot

    def helpers(self, pose):
        """Drive elbow, knee, twist and skirt bones the way the included motion does."""
        bones = pose.bones
        for s in "LR":
            S = f"Character1_{side(s)}"
            bones[f"J_{s}_Elbow"] = NONE.slerp(bones[S + "ForeArm"], 0.5).inverted()
            bones[f"J_{s}_ForeArm_00_tw"] = NONE.slerp(bones[S + "Hand"], 0.5)
            axis = (self.head[S + "ForeArm"] - self.head[S + "Arm"]).normalized()
            q = bones[S + "Arm"]
            twist = 2 * math.atan2(Vector((q.x, q.y, q.z)).dot(axis), q.w)
            twist = (twist + math.pi) % (2 * math.pi) - math.pi
            bones[f"J_{s}_Arm_00_tw"] = Quaternion(axis, -0.7 * twist)
            bend = NONE.slerp(bones[S + "Leg"], 0.5 if s == "L" else 0.3)
            bones[f"J_{s}_knee"] = bend.inverted() if s == "L" else bend
            # The skirt's front flaps ride on the thighs, the back ones fall away from them.
            thigh = bones[S + "UpLeg"] @ Vector((0, 0, -1))
            lift = math.degrees(math.atan2(-thigh.y, -thigh.z if thigh.z < 0 else 1e-3))
            front = min(max(lift - 25, 0), 75)
            bones[f"J_{s}_Skirt_00"] = euler(-0.55 * front)
            bones[f"J_{s}_Skirt_01"] = euler(-0.45 * front)
            bones[f"J_{s}_SkirtBack_01"] = euler(min(max(-lift - 10, 0), 50))

    # --- blending ---

    def blend(self, a, b, t):
        out = Pose(a.root.lerp(b.root, t), a.turn.slerp(b.turn, t),
                   {n: a.bones[n].slerp(b.bones[n], t) for n in a.bones})
        for key in a.face.keys() | b.face.keys():
            out.face[key] = a.face.get(key, 0) * (1 - t) + b.face.get(key, 0) * t
        out.wind = tuple(x * (1 - t) + y * t for x, y in zip(a.wind, b.wind))
        out.sleeves = tuple(x * (1 - t) + y * t for x, y in zip(a.sleeves, b.sleeves))
        out.pinch = a.pinch * (1 - t) + b.pinch * t
        out.hang = a.hang * (1 - t) + b.hang * t
        if a.phones and b.phones:
            out.phones = tuple(x * (1 - t) + y * t for x, y in zip(a.phones, b.phones))
        for s in a.feet.keys() & b.feet.keys():
            (p, k, f), (q, l, g) = a.feet[s], b.feet[s]
            out.feet[s] = (p.lerp(q, t), k.lerp(l, t), f.slerp(g, t))
            self.step(out, s, *out.feet[s])
        return out

    def mirrored(self, pose, floor, right):
        """What a mirror shows of a pose: reflected in the upright plane through `floor` across `right`."""
        angle = -2 * math.atan2(-right.y, right.x)
        swing = euler(z=math.degrees(angle))
        flip = lambda q: Quaternion((q.w, q.x, -q.y, -q.z))
        across = lambda v: v - right * (2 * v.dot(right))
        other = lambda name: (name.replace("Left", "*").replace("Right", "Left").replace("*", "Right")
                              .replace("J_L_", "*").replace("J_R_", "J_L_").replace("*", "J_R_"))
        out = pose.copy()
        out.root = floor + across(pose.root - floor)
        out.turn = swing @ flip(pose.turn)
        out.bones = {name: flip(pose.bones.get(other(name), pose.bones[name])) for name in pose.bones}
        out.feet = {"LR"[s == "L"]: (floor + across(p - floor), across(k), swing @ flip(f)) for s, (p, k, f) in pose.feet.items()}
        out.sleeves = pose.sleeves[::-1]
        return out

    def keys(self, table, t):
        """table: [(time, pose)], eased between keys. Consecutive equal poses hold."""
        if t <= table[0][0]:
            return table[0][1].copy()
        for (t0, a), (t1, b) in zip(table, table[1:]):
            if t <= t1:
                return self.blend(a, b, smooth((t - t0) / (t1 - t0)))
        return table[-1][1].copy()

    def apply(self, pose):
        rig = self.rig
        rig.rotation_mode = "QUATERNION"
        rig.location, rig.rotation_quaternion = pose.root, pose.turn
        for name, turn in pose.bones.items():
            axes = self.axes[name]
            rig.pose.bones[name].matrix_basis = (axes.inverted() @ turn @ axes).to_matrix().to_4x4()
        for s in "LR":
            rig.pose.bones[f"J_{s}_HeadRibbon_01"].scale = [pose.pinch] * 3
        for s, slide in zip("LR", pose.sleeves):
            up = (self.head[f"Character1_{side(s)}ForeArm"] - self.head[f"Character1_{side(s)}Hand"]).normalized()
            for part in "ABCD":
                name = f"J_{s}_Sode_{part}00"
                rig.pose.bones[name].location = self.axes[name].inverted() @ up * slide


# --- loose hair ------------------------------------------------------------------------------

# bones, swings per second, damping, how thick the hair is at each end, share that hangs by gravity
CHAINS = [
    (["J_L_HairTail_00", "J_L_HairTail_01", "J_L_HairTail_02"], 1.5, 0.45, (15, 15, 10), 1.0),
    (["J_R_HairTail_00", "J_R_HairTail_01", "J_R_HairTail_02"], 1.5, 0.45, (15, 15, 10), 1.0),
    (["J_L_HeadRibbon_00", "J_L_HeadRibbon_01", "J_L_HeadRibbon_02"], 2.6, 0.35, (1.5, 1.5, 1.5), 0.0),
    (["J_R_HeadRibbon_00", "J_R_HeadRibbon_01", "J_R_HeadRibbon_02"], 2.6, 0.35, (1.5, 1.5, 1.5), 0.0),
    (["J_L_HairSide_00", "J_L_HairSide_01"], 4.0, 0.6, (1.5, 1.5), 0.1),
    (["J_R_HairSide_00", "J_R_HairSide_01"], 4.0, 0.6, (1.5, 1.5), 0.1),
]


class Hair:
    """Damped springs that pull each bone's end to where the pose wants it."""

    def __init__(self, body):
        self.body = body
        self.ends, self.speeds = {}, {}

    def step(self, pose, seconds):
        body = self.body
        place, turn = body.solve(pose)
        upright = body.solve(IDLE["pose"])[1]
        yaw = pose.turn @ Vector((0, -1, 0))
        yaw = Quaternion((0, 0, 1), math.atan2(yaw.x, -yaw.y)) if abs(yaw.z) < 0.9 else pose.turn
        skull = body.point(place, turn, "Character1_Head", (0, 4, 42))
        hips, collar = place["Character1_Hips"], place["Character1_Neck"]
        spine = collar - hips
        share, *wind = pose.wind
        wind = Vector(wind).normalized()
        for bones, rate, damping, thick, gravity in CHAINS:
            for name, following, radius in zip(bones, bones[1:] + [None], thick):
                parent = body.parent[name]
                head = place[parent] + turn[parent] @ (body.head[name] - body.head[parent])
                tip = (body.head[following] if following else body.tips[name]) - body.head[name]
                wanted = turn[parent] @ pose.bones[name]
                wanted = wanted.slerp(yaw @ upright[name], pose.hang * gravity)
                aim = wanted @ tip
                if share:
                    pull = min(share * (0.5 + gravity), 0.95)
                    aim = (aim.normalized() * (1 - pull) + wind * pull).normalized() * tip.length
                goal = head + aim
                held = pose.pinch < 1 and name.endswith("HeadRibbon_00")
                if name not in self.ends or seconds is None or held:
                    self.ends[name], self.speeds[name] = goal.copy(), Vector()
                else:
                    stiff = (2 * math.pi * rate) ** 2
                    speed = self.speeds[name]
                    speed += (stiff * (goal - self.ends[name])
                              - 2 * damping * 2 * math.pi * rate * speed) * seconds
                    end = self.ends[name] + speed * seconds
                    if gravity == 1.0:  # the big tails stay out of the head
                        away = end - skull
                        if away.length < 19:
                            end = skull + away.normalized() * 19
                        along = min(max((end - hips).dot(spine) / spine.length_squared, -0.6), 1)
                        middle = hips + spine * along
                        away = end - middle
                        if away.length < 12:  # and rest on her back, not in it
                            end = middle + away.normalized() * 12
                    end.z = max(end.z, radius)
                    end = head + (end - head).normalized() * tip.length
                    if end.z < radius - 0.01:  # lay it down: keep the length, slide outwards
                        flat = Vector((end.x - head.x, end.y - head.y, 0))
                        drop = min(max(radius - head.z, -tip.length), tip.length)
                        out = math.sqrt(max(tip.length ** 2 - drop ** 2, 0))
                        flat = flat.normalized() if flat.length > 1e-3 else Vector((0, 1, 0))
                        end = head + flat * out + Vector((0, 0, drop))
                    self.speeds[name] = (end - self.ends[name]) / seconds
                    self.ends[name] = end
                turn[name] = (wanted @ tip).rotation_difference(self.ends[name] - head) @ wanted
                place[name] = head
                pose.bones[name] = turn[parent].inverted() @ turn[name]


IDLE = {}  # "pose": the idle pose, set by clips.py


def simulate(body, clip, steps=8):
    """The clip's poses, one per frame, with hair that lags, swings and settles."""
    frames, length = clip.frames, clip.frames / clip.fps
    if not clip.hair:
        return [clip.pose(i / frames * length) for i in range(frames)]
    hair, tick = Hair(body), length / frames / steps
    hair.step(clip.pose(0.0), None)
    warm = max(2, math.ceil(4.0 / length)) if clip.loop else 0
    if not clip.loop:  # let it come to rest in the first pose
        for _ in range(int(3.0 / tick)):
            hair.step(clip.pose(0.0), tick)
    out = []
    order = range(frames)
    if clip.hold:  # go round four times: the hair needs a while to find its way
        first, end = clip.hold
        order = [*range(end), *range(first, end), *range(first, end), *range(first, end), *range(end, frames)]
    for lap in range(warm + 1):
        for i in order:
            for k in range(steps):
                pose = clip.pose(((i + k / steps) / frames) * length)
                hair.step(pose, tick)
                if k == 0 and lap == warm:
                    out.append(pose)
    if clip.hold:  # keep the last round, and let the pictures before it lead up to it
        begin = end + 2 * (end - first)
        ease = min(first, 5)
        for i in range(1, ease):
            for chain, *_ in CHAINS:
                for name in chain:
                    bones = out[first - i].bones
                    bones[name] = bones[name].slerp(out[begin - i].bones[name], smooth(1 - i / ease))
        del out[first:begin]
    for first, last in clip.rests:  # ease the last swing out in the 5 frames before, also across the loop's seam
        still = Hair(body)
        still.step(clip.pose(first / clip.fps), None)
        for _ in range(int(4.0 / tick)):
            pose = clip.pose(first / clip.fps)
            still.step(pose, tick)
        for i in range(first - 5, last + 1):
            share = smooth((i - first + 5) / 5)
            for chain, *_ in CHAINS:
                for name in chain:
                    bones = out[i % frames].bones
                    bones[name] = bones[name].slerp(pose.bones[name], share) if share < 1 else pose.bones[name].copy()
    if clip.joins:
        rest = simulate(body, clip.joins, steps)[0]
        for i, pose in enumerate(out):
            share = smooth((i - (frames - clip.settle)) / clip.settle) if clip.settle else 0.0
            share = max(share, 1 - smooth(i / clip.start) if clip.start else 0.0)
            for chain, *_ in CHAINS:
                for name in chain:
                    pose.bones[name] = pose.bones[name].slerp(rest.bones[name], share)
    elif not clip.loop:  # settle into the idle pose's own hair
        last = clip.settle
        for i, pose in enumerate(out):
            share = smooth((i - (frames - 1 - last)) / last) if last else 0.0
            for chain, *_ in CHAINS:
                for name in chain:
                    pose.bones[name] = pose.bones[name].slerp(IDLE["pose"].bones[name], share)
    return out
